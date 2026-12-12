import { browser, expect } from '@wdio/globals';
// webdriverio の型拡張（browser.keys 等のコマンド）を読み込む。
import type {} from 'webdriverio';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

/**
 * Stage 2 のラウンドトリップ E2E（ADR-0368）。
 *
 * FileTree → 文書を開く → 編集 → 保存 を通しで検証する。
 *
 * 前提の扱い: FileTree の一覧は `AppConfig.storage.local_roots` に依存し、
 * 既定値は空。パスは ConfigPatch の DTO に露出していないため IPC からは
 * 設定できない。したがって `e2e/wdio.conf.ts` の `onPrepare` がアプリ起動前に
 * config.toml を退避したうえで一時 root を書き込み、`onComplete` が元へ戻す。
 * この spec 単体では前提を書き換えない。
 *
 * 編集ステップの制約: 一部の WebDriver（Tauri の embedded driver）は
 * `keys` を送っても入力が反映されない。その場合は「開く→保存」までを
 * 検証し、追記の往復は能力を検出できたときだけ実行する（黙って偽陽性に
 * しないよう、スキップ理由をログへ残す）。
 */

/** `e2e/wdio.conf.ts` の `onPrepare` が作る一時 root（同じ決定的パス）。 */
const SEED_ROOT = path.join(os.tmpdir(), 'orb-wdio-roundtrip');
const SAMPLE_NAME = 'wdio-roundtrip.md';
/** onPrepare が書く初期内容（ディスク上の値と一致させる）。 */
const SEED_CONTENT = '# wdio seed\n\n初期内容。\n';
/** 実キー入力で末尾へ追記する文字列。 */
const EDIT_SUFFIX = 'WDIO-EDIT';
const SUCCESS_MESSAGE = '文書を保存しました';

const samplePath = path.join(SEED_ROOT, SAMPLE_NAME);

/** 現在のエディタ status を返す（失敗時の診断にも使う）。 */
async function editorStatus(): Promise<string> {
  return browser.execute(
    () => document.querySelector('.editor-status')?.textContent || ''
  );
}

/** textarea の現在値を返す。 */
async function editorValue(): Promise<string> {
  return browser.execute(
    () =>
      (document.querySelector('#editor-input') as HTMLTextAreaElement | null)
        ?.value ?? ''
  );
}

describe('wdio: Stage 2 file tree → editor → save round trip', () => {
  it('opens a document from the file tree and saves it back to disk', async () => {
    expect(fs.existsSync(samplePath)).toBe(true);
    expect(fs.readFileSync(samplePath, 'utf8')).toBe(SEED_CONTENT);

    // 一覧の再描画とクリックが競合することがあるため、開く操作は数回まで
    // 再試行する（失敗したら "/" を読み直してからやり直す）。
    let opened = false;
    for (let attempt = 0; attempt < 3 && !opened; attempt += 1) {
      await browser.url('http://localhost:1420/');
      try {
        // FileTree は IPC の結果で再描画されるため、対象行が見つかった時点で
        // その場でクリックする。行のクリック実装は段階的に変わるので、内側の
        // button があればそれを、無ければ li 自体をクリックする。
        await browser.waitUntil(
          () =>
            browser.execute((name: string) => {
              const rows = Array.from(
                document.querySelectorAll('li.file-tree-entry[data-is-dir="false"]')
              ) as HTMLElement[];
              const row = rows.find((candidate) =>
                (candidate.textContent || '').includes(name)
              );
              if (!row) return false;
              const target =
                (row.querySelector('button') as HTMLButtonElement | null) ?? row;
              target.click();
              return true;
            }, SAMPLE_NAME),
          { timeout: 15000 }
        );
        await browser.waitUntil(
          async () => /\/editor\/[0-9a-f-]{36}$/i.test(await browser.getUrl()),
          { timeout: 10000 }
        );
        opened = true;
      } catch {
        opened = false;
      }
    }
    expect(opened).toBe(true);

    // open_document → get_document_content の往復で本文が textarea へ入る。
    await browser.waitUntil(
      () => browser.execute(() => !!document.querySelector('#editor-input')),
      { timeout: 10000 }
    );
    await browser.waitUntil(async () => (await editorValue()) === SEED_CONTENT, {
      timeout: 15000,
    });

    // 「ディスクに保存」は desktop ランタイムでのみ有効。
    const enabled = await browser.execute(() => {
      const button = document.querySelector('#save-to-disk') as HTMLButtonElement | null;
      return button !== null && !button.disabled;
    });
    expect(enabled).toBe(true);

    /** 保存ボタンを押し、成功文言が出るまで待つ。 */
    const saveAndWait = async () => {
      await browser.execute(() => {
        (document.querySelector('#save-to-disk') as HTMLButtonElement | null)?.click();
      });
      try {
        await browser.waitUntil(
          async () => (await editorStatus()).includes(SUCCESS_MESSAGE),
          { timeout: 20000 }
        );
      } catch {
        throw new Error(
          `保存の成功文言が出ませんでした (status=${await editorStatus()})`
        );
      }
    };

    // 1 回目の保存: 本文が変わっていなくても save_document の IPC 往復を通す。
    await saveAndWait();
    expect(fs.readFileSync(samplePath, 'utf8')).toBe(SEED_CONTENT);

    // 2 回目: 実キー入力で追記できた場合だけ、編集内容がディスクへ反映される
    // ことまで検証する（入力できないドライバではスキップ理由を残す）。
    await browser.execute(() => {
      const input = document.querySelector('#editor-input') as HTMLTextAreaElement;
      input.focus();
      input.setSelectionRange(input.value.length, input.value.length);
    });
    await browser.keys(EDIT_SUFFIX.split(''));
    const valueAfterKeys = await editorValue();
    if (valueAfterKeys === SEED_CONTENT + EDIT_SUFFIX) {
      await browser.waitUntil(
        () =>
          browser.execute(
            (suffix: string) =>
              (
                document.querySelector('.preview-pane .preview')?.textContent || ''
              ).includes(suffix),
            EDIT_SUFFIX
          ),
        { timeout: 15000 }
      );
      await saveAndWait();
      await browser.waitUntil(
        async () => fs.readFileSync(samplePath, 'utf8') === SEED_CONTENT + EDIT_SUFFIX,
        { timeout: 20000 }
      );
      expect(fs.readFileSync(samplePath, 'utf8')).toBe(SEED_CONTENT + EDIT_SUFFIX);
    } else {
      // ドライバがキー入力を合成できない場合の記録（偽陽性にしない）。
      console.warn(
        `wdio: keys が反映されないため編集の往復は未検証 (value=${JSON.stringify(
          valueAfterKeys
        )})`
      );
    }
  });
});
