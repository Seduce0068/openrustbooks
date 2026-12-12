import path from 'node:path';
import fs from 'node:fs';
import os from 'node:os';

const appBinaryPath = path.resolve(
  process.cwd(),
  'target/debug/openrustbooks-desktop'
);

/**
 * Stage 2 ラウンドトリップ spec の前提（ADR-0368）。
 *
 * `FileTree` は `AppConfig.storage.local_roots` を読むが、パスは ConfigPatch の
 * DTO に露出していないため IPC からは設定できない。アプリは起動時にのみ
 * config.toml を読むので、セッション生成＝アプリ起動より前に一時 root を
 * 書き込み、セッション終了時に元の内容へ戻す。
 *
 * 退避先と一時ディレクトリはモジュール変数に保持し、afterSession で必ず片付ける。
 */
const CONFIG_HOME =
  process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config');
const CONFIG_DIR = path.join(CONFIG_HOME, 'openrustbooks');
const CONFIG_FILE = path.join(CONFIG_DIR, 'config.toml');
/** 一時 root は launcher と worker で同じ値になるよう決定的なパスにする
 * （環境変数は worker へ伝播しない）。 */
const SEED_ROOT = path.join(os.tmpdir(), 'orb-wdio-roundtrip');

let seededRootDir: string | null = null;
let backupConfigPath: string | null = null;
let configExisted = false;

function seedRoundtripPrerequisites(): void {
  if (seededRootDir) return;
  const root = SEED_ROOT;
  fs.rmSync(root, { recursive: true, force: true });
  fs.mkdirSync(root, { recursive: true });
  fs.writeFileSync(
    path.join(root, 'wdio-roundtrip.md'),
    '# wdio seed\n\n初期内容。\n',
    'utf8'
  );
  fs.mkdirSync(CONFIG_DIR, { recursive: true });

  configExisted = fs.existsSync(CONFIG_FILE);
  if (configExisted) {
    backupConfigPath = path.join(CONFIG_DIR, 'config.wdio-backup.toml');
    fs.copyFileSync(CONFIG_FILE, backupConfigPath);
  }

  // 既存内容を壊さないよう、`[storage]` セクションの `local_roots` 行だけを
  // 差し替える。`[[storage.local_roots]]` を追記すると、既存の
  // `local_roots = []`（キーとして定義済み）と衝突して TOML が不正になる。
  const inline = `local_roots = [{ id = "wdio-roundtrip", name = "wdio-roundtrip", path = ${JSON.stringify(
    root
  )}, read_only = false, watch = false }]`;
  const base = configExisted ? fs.readFileSync(CONFIG_FILE, 'utf8') : '';
  const lines = base.split(/\r?\n/);
  let inStorage = false;
  let replaced = false;
  for (let i = 0; i < lines.length; i += 1) {
    const trimmed = lines[i].trim();
    if (/^\[[^\]]+\]$/.test(trimmed)) {
      inStorage = trimmed === '[storage]';
      continue;
    }
    if (inStorage && /^local_roots\s*=/.test(trimmed)) {
      lines[i] = inline;
      replaced = true;
      break;
    }
  }
  const next = replaced
    ? lines.join('\n')
    : `${base.replace(/\s*$/, '')}\n\n[storage]\n${inline}\n`;
  fs.writeFileSync(CONFIG_FILE, next, 'utf8');
  seededRootDir = root;
}

function restoreRoundtripPrerequisites(): void {
  if (!seededRootDir) return;
  try {
    if (configExisted && backupConfigPath && fs.existsSync(backupConfigPath)) {
      fs.copyFileSync(backupConfigPath, CONFIG_FILE);
      fs.rmSync(backupConfigPath, { force: true });
    } else {
      fs.rmSync(CONFIG_FILE, { force: true });
    }
  } finally {
    fs.rmSync(seededRootDir, { recursive: true, force: true });
    seededRootDir = null;
    backupConfigPath = null;
  }
}

/**
 * WDIO 9 の `WebdriverIO.Config` 型は hook を含まないため、この設定だけで
 * 使う hook を明示して交差型にする（実行時は runner が hook を直接呼ぶ）。
 */
type RoundtripLauncherHooks = {
  onPrepare?: (config: WebdriverIO.Config, capabilities: unknown) => void;
  onComplete?: (exitCode: number) => void;
};

export const config: WebdriverIO.Config & RoundtripLauncherHooks = {
  runner: 'local',
  specs: ['./specs/**/*.e2e.js'],
  maxInstances: 1,
  capabilities: [
    {
      browserName: 'tauri',
      'tauri:options': {
        application: appBinaryPath,
      },
    },
  ],
  services: [
    [
      '@wdio/tauri-service',
      {
        appBinaryPath,
        driverProvider: 'embedded',
      },
    ],
  ],
  logLevel: 'warn',
  bail: 1,
  waitforTimeout: 10000,
  connectionRetryTimeout: 60000,
  connectionRetryCount: 1,
  framework: 'mocha',
  reporters: ['spec'],
  mochaOpts: {
    ui: 'bdd',
    timeout: 60000,
  },
  onPrepare: () => {
    // launcher で 1 回だけ実行する。worker の beforeSession では Tauri サービスが
    // 先にアプリを起動し得るため、config.toml の注入がアプリ起動に間に合わない。
    // `config.specs` は glob（`./specs/**/*.e2e.js`）なので spec 名では判定できない。
    // 注入内容は既存 config.toml の末尾への追記に限定し、`onComplete` で必ず戻す。
    seedRoundtripPrerequisites();
  },
  onComplete: () => {
    restoreRoundtripPrerequisites();
  },
};
