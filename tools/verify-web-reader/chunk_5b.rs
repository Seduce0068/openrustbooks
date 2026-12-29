fn checks_5b(ctx: &mut Ctx) -> Res<()> {
    // エディタ画面 (ADR-0127): textarea の入力が content シグナルを経由して
    // Preview に反映されることと、ブラウザ版で使えない操作が disabled かつ
    // 理由（desktop only / not implemented）付きであることを確認する。
    // About チェックが /about へ遷移するため、元の画面へ戻す必要はない。
    let editor_url = format!("http://127.0.0.1:{}/editor/e2e", ctx.port);
    ctx.send(
        "Page.navigate",
        Json::obj(vec![("url", Json::owned(editor_url))]),
    )?;
    let editor_mounted =
        ctx.wait_until_default("document.querySelector('#editor-input') !== null")?;
    let preview_heading = if editor_mounted {
        ctx.evaluate(
            "(() => { const input = document.querySelector('#editor-input'); input.value = '# E2E Preview Heading'; input.dispatchEvent(new Event('input', {bubbles: true})); })()",
        )?;
        // Leptos のシグナル→DOM 反映は同期的だが、描画ズレを避けて少し待つ。
        sleep_secs(0.4);
        ctx.evaluate(
            "document.querySelector('.preview-pane .preview h1')?.textContent ?? ''",
        )?
    } else {
        Json::str("")
    };
    ctx.check(
        "エディタの textarea 入力が Preview に反映される",
        editor_mounted && preview_heading.as_str() == Some("E2E Preview Heading"),
        &format!(
            "(mounted={}, heading={})",
            Json::from_bool(editor_mounted).py_repr(),
            preview_heading.py_repr()
        ),
    );

    // Markdown レンダリング: `# Heading` が h1 として描画され、入力中の
    // <script> は comrak の既定（raw HTML 不使用）で除去され、さらに
    // sanitize_epub_html を通るため実行可能な要素が残らないことを確認する。
    let markdown_preview = if editor_mounted {
        ctx.evaluate(
            r#"(() => { const input = document.querySelector('#editor-input'); input.value = '# Heading\n\n<script>alert(1)</script>'; input.dispatchEvent(new Event('input', {bubbles: true})); })()"#,
        )?;
        // Leptos のシグナル→DOM 反映は同期的だが、描画ズレを避けて少し待つ。
        sleep_secs(0.4);
        let value = ctx.evaluate(
            "(() => { const preview = document.querySelector('.preview-pane .preview'); return { heading: preview?.querySelector('h1')?.textContent ?? '', scripts: preview?.querySelectorAll('script').length ?? -1, html: preview?.innerHTML ?? '' }; })()",
        )?;
        if value.truthy() {
            value
        } else {
            Json::obj(vec![])
        }
    } else {
        Json::obj(vec![])
    };
    let preview_html = markdown_preview
        .get("html")
        .map(|v| v.py_str())
        .unwrap_or_default();
    let markdown_heading_ok =
        markdown_preview.get("heading").and_then(Json::as_str) == Some("Heading");
    let markdown_scripts_ok =
        markdown_preview.get("scripts").and_then(Json::as_i64) == Some(0);
    ctx.check(
        "Markdown の見出しが Preview に描画され script が除去される",
        editor_mounted
            && markdown_heading_ok
            && markdown_scripts_ok
            && !preview_html.to_lowercase().contains("<script")
            && !preview_html.contains("alert(1)"),
        &format!(
            "(mounted={}, preview={})",
            Json::from_bool(editor_mounted).py_repr(),
            markdown_preview.py_repr()
        ),
    );

    // Save と静的検査は browser local で有効。AI 生成 / 推敲の 2 操作は
    // desktop only で disabled（title / aria の文言は維持）。書式選択は
    // 常時 disabled の select を廃止し、静的読み取り専用表示へ変更済み。
    let toolbar_controls = ctx.evaluate(
        "Array.from(document.querySelectorAll('.editor-toolbar button, .editor-toolbar select')).map((el) => ({ tag: el.tagName.toLowerCase(), label: el.textContent.trim(), disabled: el.disabled, reason: ((el.getAttribute('title') || '') + ' ' + (el.getAttribute('aria-label') || '')).toLowerCase() }))",
    )?;
    let format_readonly = {
        let value = ctx.evaluate(
            r#"(() => {
        const el = document.querySelector('.editor-toolbar .format-select-readonly');
        if (!el) return null;
        return {
            tag: el.tagName.toLowerCase(),
            text: (el.textContent || '').trim(),
            aria: el.getAttribute('aria-label') || '',
            selectCount: document.querySelectorAll('.editor-toolbar select').length,
            disabledSelectCount: document.querySelectorAll('.editor-toolbar select[disabled]').length,
        };
    })()"#,
        )?;
        if value.truthy() {
            value
        } else {
            Json::obj(vec![])
        }
    };
    // 静的検査ボタンの実クリック（Wasm lint の呼び出しと件数表示を確認）。
    ctx.evaluate(
        "Array.from(document.querySelectorAll('.editor-toolbar button')).filter((el) => el.getAttribute('aria-label') === '静的検査').forEach((el) => el.click())",
    )?;
    sleep_secs(0.4);
    let lint_status = ctx.evaluate(
        "document.querySelector('.editor-status')?.textContent || ''",
    )?;
    let toolbar_is_list = toolbar_controls.as_array().is_some();
    let controls: Vec<&Json> = toolbar_controls
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_default();
    let mut save_controls: Vec<&Json> = Vec::new();
    let mut lint_controls: Vec<&Json> = Vec::new();
    let mut desktop_controls: Vec<&Json> = Vec::new();
    for &item in &controls {
        let reason = item.get_str("reason").unwrap_or("");
        let label = item.get_str("label").unwrap_or("");
        let is_save = reason.contains("save draft");
        let is_lint = label.contains("静的検査");
        if is_save {
            save_controls.push(item);
        }
        if is_lint {
            lint_controls.push(item);
        }
        if !is_save && !is_lint {
            desktop_controls.push(item);
        }
    }
    let save_first_ok = save_controls.len() == 1
        && save_controls[0]
            .get("disabled")
            .and_then(Json::as_bool)
            == Some(false)
        && save_controls[0]
            .get_str("reason")
            .unwrap_or("")
            .contains("browser local");
    let lint_first_ok = lint_controls.len() == 1
        && lint_controls[0]
            .get("disabled")
            .and_then(Json::as_bool)
            == Some(false)
        && lint_controls[0]
            .get_str("reason")
            .unwrap_or("")
            .contains("ブラウザー内");
    let desktop_disabled_ok = desktop_controls
        .iter()
        .all(|item| item.get("disabled").and_then(Json::as_bool) == Some(true));
    let desktop_reason_ok = desktop_controls.iter().all(|item| {
        let reason = item.get_str("reason").unwrap_or("");
        reason.contains("desktop only") && reason.contains("not implemented")
    });
    let readonly_text = format_readonly
        .get("text")
        .map(|v| v.py_str())
        .unwrap_or_default();
    let readonly_aria = format_readonly
        .get("aria")
        .map(|v| v.py_str())
        .unwrap_or_default();
    ctx.check(
        "エディタの Save が有効でデスクトップ専用操作が disabled で理由付き",
        toolbar_is_list
            && controls.len() == 4
            && save_controls.len() == 1
            && save_first_ok
            && desktop_controls.len() == 2
            && desktop_disabled_ok
            && lint_controls.len() == 1
            && lint_first_ok
            && format_readonly.get_str("tag") == Some("span")
            && readonly_text.contains("Markdown")
            && readonly_aria.contains("書式")
            && format_readonly
                .get("selectCount")
                .and_then(Json::as_i64)
                == Some(0)
            && format_readonly
                .get("disabledSelectCount")
                .and_then(Json::as_i64)
                == Some(0)
            && lint_status.py_str().contains("静的検査: ")
            && desktop_reason_ok,
        &format!(
            "(controls={}, format={})",
            toolbar_controls.py_repr(),
            format_readonly.py_repr()
        ),
    );

    // 下書きの保存→リロード復元 (ADR-0161): textarea 入力を Save で localStorage
    // に書き、Page.reload で /editor/e2e を再オープンして textarea へ本文が戻る
    // ことを確認する。後始末は自キーの removeItem のみ（localStorage.clear はしない）。
    let draft_text = "E2E draft body for restore";
    let draft_key = "openrustbooks:editor:e2e";
    let mut draft_saved = false;
    let mut draft_restored = false;
    let mut draft_status = String::new();
    if editor_mounted {
        let input_js = r#"(() => { const input = document.querySelector('#editor-input'); input.value = __TEXT__; input.dispatchEvent(new Event('input', {bubbles: true})); })()"#
            .replace("__TEXT__", &js_string(draft_text));
        ctx.evaluate(&input_js)?;
        sleep_secs(0.4);
        ctx.evaluate(
            "(() => { const save = Array.from(document.querySelectorAll('.editor-toolbar button')).find((b) => (b.getAttribute('aria-label') || '').includes('Save draft')); if (save) save.click(); })()",
        )?;
        sleep_secs(0.4);
        let saved_raw_expr = format!("localStorage.getItem({})", js_string(draft_key));
        let saved_raw = ctx.evaluate(&saved_raw_expr)?;
        draft_status = ctx
            .evaluate("document.querySelector('.editor-status')?.textContent ?? ''")?
            .py_str();
        draft_saved = saved_raw.as_str() == Some(draft_text)
            && draft_status.contains("下書きを保存しました");

        ctx.reload_editor()?;
        let restored_wait = format!(
            "document.querySelector('#editor-input')?.value === {}",
            js_string(draft_text)
        );
        ctx.wait_until(&restored_wait, 5.0)?;
        let restored_value = ctx.evaluate(
            "document.querySelector('#editor-input')?.value ?? ''",
        )?;
        draft_restored = restored_value.as_str() == Some(draft_text);
        let remove_expr = format!("localStorage.removeItem({})", js_string(draft_key));
        ctx.evaluate(&remove_expr)?;
    }
    ctx.check(
        "エディタの下書きが保存されリロード後に textarea へ復元される",
        draft_saved && draft_restored,
        &format!(
            "(saved={}, restored={}, status={})",
            Json::from_bool(draft_saved).py_repr(),
            Json::from_bool(draft_restored).py_repr(),
            py_repr_str(&draft_status)
        ),
    );

    // R6 TD-H05: Save クリックなしのデバウンス自動保存。入力直後に未保存表示が
    // 出て、800ms のデバウンス後に localStorage へ書き込まれ、Page.reload で
    // /editor/e2e を再オープンすると本文が復元されることを確認する。
    // 後始末は自キーの removeItem のみ（localStorage.clear はしない）。
    let autosave_text = "E2E autosave body without Save click";
    let mut autosave_unsaved_shown = false;
    let mut autosave_saved = false;
    let mut autosave_status = String::new();
    let mut autosave_restored = String::new();
    let autosave_result: Res<()> = (|| {
        if editor_mounted {
            let input_js = r#"(() => { const input = document.querySelector('#editor-input'); input.value = __TEXT__; input.dispatchEvent(new Event('input', {bubbles: true})); })()"#
                .replace("__TEXT__", &js_string(autosave_text));
            ctx.evaluate(&input_js)?;
            autosave_unsaved_shown = ctx.wait_until(
                "document.querySelector('.editor-status')?.textContent.includes('未保存の変更があります')",
                5.0,
            )?;
            let autosave_wait = format!(
                "localStorage.getItem({}) === {} && (document.querySelector('.editor-status')?.textContent ?? '') === '下書きを自動保存しました'",
                js_string(draft_key),
                js_string(autosave_text)
            );
            ctx.wait_until(&autosave_wait, 5.0)?;
            autosave_status = ctx
                .evaluate("document.querySelector('.editor-status')?.textContent ?? ''")?
                .py_str();
            let get_expr = format!("localStorage.getItem({})", js_string(draft_key));
            autosave_saved = ctx.evaluate(&get_expr)?.as_str() == Some(autosave_text);
            ctx.reload_editor()?;
            let restored_wait = format!(
                "document.querySelector('#editor-input')?.value === {}",
                js_string(autosave_text)
            );
            ctx.wait_until(&restored_wait, 5.0)?;
            autosave_restored = ctx
                .evaluate("document.querySelector('#editor-input')?.value ?? ''")?
                .py_str();
        }
        ctx.check(
            "Save クリックなしの自動保存でリロード後に本文が復元される",
            autosave_unsaved_shown
                && autosave_saved
                && autosave_status == "下書きを自動保存しました"
                && autosave_restored == autosave_text,
            &format!(
                "(saved={}, restored={}, status={}, unsaved={})",
                Json::from_bool(autosave_saved).py_repr(),
                py_repr_str(&autosave_restored),
                py_repr_str(&autosave_status),
                Json::from_bool(autosave_unsaved_shown).py_repr()
            ),
        );
        Ok(())
    })();
    let autosave_cleanup_expr = format!("localStorage.removeItem({})", js_string(draft_key));
    let autosave_cleanup = ctx.evaluate(&autosave_cleanup_expr);
    autosave_cleanup?;
    autosave_result?;

    // ADR-0170: 上限超の下書きが保存済みだった場合、本文はそのまま textarea へ
    // 復元され、固定文言の警告だけが status に出ることを確認する。自キーへ直接
    // 1 MiB 超を書き、Page.navigate で /editor/e2e を再オープンして復元を発火させる。
    // 復元で localStorage の自キーが消えていないことも確認する（データ損失の回帰検知）。
    // 本文・サイズ値は status / console へ出さない。後始末は自キーの removeItem のみ。
    let mut oversize_restore_length: i64 = -1;
    let mut oversize_restore_stored_length: i64 = -1;
    let mut oversize_restore_status = String::new();
    let oversize_restore_result: Res<()> = (|| {
        ctx.evaluate(
            "(() => { localStorage.setItem('openrustbooks:editor:e2e', 'x'.repeat(1048577)); return true; })()",
        )?;
        let editor_url = format!("http://127.0.0.1:{}/editor/e2e", ctx.port);
        ctx.send(
            "Page.navigate",
            Json::obj(vec![("url", Json::owned(editor_url))]),
        )?;
        let restore_mounted =
            ctx.wait_until_default("document.querySelector('#editor-input') !== null")?;
        // 保存→復元テストと同じく、リロード前の古い DOM を読まないよう描画待ちを入れる。
        sleep_secs(0.5);
        let oversize_restored = ctx.wait_until(
            "document.querySelector('.editor-status')?.textContent.includes('保存済みの下書きが大きすぎます。編集して保存してください。')",
            5.0,
        )?;
        oversize_restore_length = ctx
            .evaluate("document.querySelector('#editor-input')?.value.length ?? -1")?
            .as_i64()
            .unwrap_or(-1);
        oversize_restore_status = ctx
            .evaluate("document.querySelector('.editor-status')?.textContent ?? ''")?
            .py_str();
        oversize_restore_stored_length = ctx
            .evaluate("localStorage.getItem('openrustbooks:editor:e2e')?.length ?? -1")?
            .as_i64()
            .unwrap_or(-1);
        ctx.check(
            "1 MiB 超の保存済み下書きが本文ごと復元され固定文言の警告が出る",
            restore_mounted
                && oversize_restored
                && oversize_restore_length > 1048576
                && oversize_restore_status
                    == "保存済みの下書きが大きすぎます。編集して保存してください。"
                && oversize_restore_stored_length > 1048576,
            &format!(
                "(mounted={}, length={}, stored_length={}, status={})",
                Json::from_bool(restore_mounted).py_repr(),
                oversize_restore_length,
                oversize_restore_stored_length,
                py_repr_str(&oversize_restore_status)
            ),
        );
        Ok(())
    })();
    // textarea も空に戻し、後続テストが前の本文に依存しないようにする。
    let oversize_restore_cleanup = ctx.evaluate(
        "(() => { const input = document.querySelector('#editor-input'); if (input) { input.value = ''; input.dispatchEvent(new Event('input', {bubbles: true})); } localStorage.removeItem('openrustbooks:editor:e2e'); return true; })()",
    );
    oversize_restore_cleanup?;
    oversize_restore_result?;

    // 下書きのサイズ上限 (1 MiB): 上限超の本文を Save しても setItem が呼ばれず、
    // 自キーの既存値がそのまま残ることと固定文言の status が出ることを確認する。
    // 本文・サイズ値は status / console へ出さない。後始末は自キーの removeItem のみ。
    let oversize_save_result: Res<()> = (|| {
        // 更新されないことを判定できるよう、先に自キーへ番兵を入れておく。
        ctx.evaluate(
            "(() => { localStorage.setItem('openrustbooks:editor:e2e', 'E2E oversize baseline'); return true; })()",
        )?;
        let oversize_value_before =
            ctx.evaluate("localStorage.getItem('openrustbooks:editor:e2e')")?;
        ctx.evaluate(
            "(() => { const input = document.querySelector('#editor-input'); input.value = 'x'.repeat(1048577); input.dispatchEvent(new Event('input', {bubbles: true})); return true; })()",
        )?;
        // 1 MiB の本文をシグナルと Preview へ反映する時間を待つ。
        sleep_secs(0.5);
        ctx.evaluate(
            "(() => { const save = Array.from(document.querySelectorAll('.editor-toolbar button')).find((b) => (b.getAttribute('aria-label') || '').includes('Save draft')); if (save) save.click(); return true; })()",
        )?;
        let oversize_shown = ctx.wait_until(
            "document.querySelector('.editor-status')?.textContent.includes('下書きが大きすぎて保存できません')",
            5.0,
        )?;
        let oversize_status = ctx
            .evaluate("document.querySelector('.editor-status')?.textContent ?? ''")?
            .py_str();
        let oversize_value_after =
            ctx.evaluate("localStorage.getItem('openrustbooks:editor:e2e')")?;
        ctx.check(
            "1 MiB 超の下書きは保存されず固定文言の status が出る",
            oversize_shown
                && oversize_value_before.as_str() == Some("E2E oversize baseline")
                && oversize_value_after.as_str() == Some("E2E oversize baseline")
                && oversize_status == "下書きが大きすぎて保存できません",
            &format!(
                "(before={}, after={}, status={})",
                oversize_value_before.py_repr(),
                oversize_value_after.py_repr(),
                py_repr_str(&oversize_status)
            ),
        );
        Ok(())
    })();
    let oversize_save_cleanup = ctx.evaluate(
        "(() => { localStorage.removeItem('openrustbooks:editor:e2e'); return true; })()",
    );
    oversize_save_cleanup?;
    oversize_save_result?;

    // 保存失敗 (ADR-0154): setItem を一時的に失敗させ、status と console.error
    // へ利用者向け文言が出ることを確認する。オーバーライドは finally で復元し、
    // 下書きキーも自キーのみ削除して後続チェックを汚さない。
    let mut editor_error_status = String::new();
    let mut editor_error_console = Json::arr(vec![]);
    let editor_error_result: Res<()> = (|| {
        ctx.evaluate(
            r#"(() => {
          window.__orbEditorSetItem = Storage.prototype.setItem;
          window.__orbEditorConsoleError = console.error;
          window.__orbEditorErrors = [];
          Storage.prototype.setItem = function () {
            throw new Error('QuotaExceededError (E2E editor)');
          };
          console.error = function (...args) {
            window.__orbEditorErrors.push(args.map(String).join(' '));
            return window.__orbEditorConsoleError.apply(console, args);
          };
          return true;
        })()"#,
        )?;
        ctx.evaluate(
            "(() => { const input = document.querySelector('#editor-input'); input.value = 'E2E draft body for save failure'; input.dispatchEvent(new Event('input', {bubbles: true})); })()",
        )?;
        sleep_secs(0.3);
        ctx.evaluate(
            "(() => { const save = Array.from(document.querySelectorAll('.editor-toolbar button')).find((b) => (b.getAttribute('aria-label') || '').includes('Save draft')); if (save) save.click(); })()",
        )?;
        let editor_error_shown = ctx.wait_until(
            "document.querySelector('.editor-status')?.textContent.includes('保存に失敗しました')",
            5.0,
        )?;
        editor_error_status = ctx
            .evaluate("document.querySelector('.editor-status')?.textContent ?? ''")?
            .py_str();
        let error_logs = ctx.evaluate("JSON.stringify(window.__orbEditorErrors ?? [])")?;
        editor_error_console = if error_logs.truthy() {
            Json::parse(&error_logs.py_str())
                .map_err(|e| format!("エディタ保存エラーログの JSON を解析できません: {}", e))?
        } else {
            Json::arr(vec![])
        };
        let console_has = editor_error_console
            .as_array()
            .map(|lines| lines.iter().any(|line| line.py_str().contains("保存に失敗")))
            .unwrap_or(false);
        ctx.check(
            "下書き保存失敗時に status と console へ通知する",
            editor_error_shown
                && editor_error_status.contains("ブラウザの設定または空き容量")
                && console_has,
            &format!(
                "(status={}, console={})",
                py_repr_str(&editor_error_status),
                editor_error_console.py_repr()
            ),
        );
        Ok(())
    })();
    let editor_error_cleanup = ctx.evaluate(
        r#"(() => {
          if (window.__orbEditorSetItem) {
            Storage.prototype.setItem = window.__orbEditorSetItem;
            delete window.__orbEditorSetItem;
          }
          if (window.__orbEditorConsoleError) {
            console.error = window.__orbEditorConsoleError;
            delete window.__orbEditorConsoleError;
          }
          delete window.__orbEditorErrors;
          localStorage.removeItem('openrustbooks:editor:e2e');
          return true;
        })()"#,
    );
    editor_error_cleanup?;
    editor_error_result?;

    // ADR-0164: 保存失敗イベントを Reader / Editor で分けたため、旧共通名の
    // イベントはどちらのリスナーも購読せず、Editor の status は変化しない。
    // 旧方式では両リスナーが共通名を購読し status が競合し得た。
    let old_event_result: Res<()> = (|| {
        ctx.evaluate(
            "(() => { const save = Array.from(document.querySelectorAll('.editor-toolbar button')).find((b) => (b.getAttribute('aria-label') || '').includes('Save draft')); if (save) save.click(); return true; })()",
        )?;
        let draft_ok = ctx.wait_until(
            "document.querySelector('.editor-status')?.textContent.includes('下書きを保存しました')",
            5.0,
        )?;
        ctx.evaluate("window.dispatchEvent(new Event('openrustbooks:save-error'))")?;
        sleep_secs(0.2);
        let isolated_status = ctx.evaluate(
            "document.querySelector('.editor-status')?.textContent ?? ''",
        )?;
        ctx.check(
            "旧共通の保存失敗イベントは status を更新しない",
            draft_ok && isolated_status.py_str().contains("下書きを保存しました"),
            &format!("(status={})", isolated_status.py_repr()),
        );
        Ok(())
    })();
    let old_event_cleanup = ctx.evaluate(
        "(() => { localStorage.removeItem('openrustbooks:editor:e2e'); return true; })()",
    );
    old_event_cleanup?;
    old_event_result?;

    Ok(())
}
