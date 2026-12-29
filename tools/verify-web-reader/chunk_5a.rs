fn checks_5a(ctx: &mut Ctx) -> Res<()> {
    // Content-Security-Policy が設定されている。
    let csp = ctx.evaluate(
        "document.querySelector('meta[http-equiv=\"Content-Security-Policy\"]')?.getAttribute('content') || ''",
    )?;
    let csp_text = csp.py_str();
    ctx.check(
        "Content-Security-Policy が設定される",
        csp_text.contains("default-src 'self'") && csp_text.contains("wasm-unsafe-eval"),
        &format!("(csp={})", csp.py_repr()),
    );

    // IME 変換中（isComposing=true）はショートカットが効かない。
    ctx.evaluate("document.body.focus()")?;
    let dark_before_ime = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark')",
    )?;
    ctx.evaluate(
        "document.dispatchEvent(new KeyboardEvent('keydown', { key: 'd', bubbles: true, cancelable: true, isComposing: true}))",
    )?;
    sleep_secs(0.3);
    let dark_after_ime = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark')",
    )?;
    ctx.check(
        "IME 変換中はショートカットが発火しない",
        json_equal(&dark_before_ime, &dark_after_ime),
        &format!(
            "(before={}, after={})",
            dark_before_ime.py_repr(),
            dark_after_ime.py_repr()
        ),
    );

    // モーダル表示中は背景のショートカットが止まる。
    ctx.evaluate("document.querySelector('#reader-help').click()")?;
    sleep_secs(0.3);
    let dark_before_modal = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark')",
    )?;
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyDown")),
            ("key", Json::str("d")),
            ("code", Json::str("KeyD")),
            ("windowsVirtualKeyCode", Json::from_i64(68)),
        ]),
    )?;
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyUp")),
            ("key", Json::str("d")),
            ("code", Json::str("KeyD")),
            ("windowsVirtualKeyCode", Json::from_i64(68)),
        ]),
    )?;
    sleep_secs(0.3);
    let dark_after_modal = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark')",
    )?;
    ctx.check(
        "モーダル中はダーク切替ショートカットが発火しない",
        json_equal(&dark_before_modal, &dark_after_modal),
        &format!(
            "(before={}, after={})",
            dark_before_modal.py_repr(),
            dark_after_modal.py_repr()
        ),
    );
    ctx.evaluate("document.querySelector('#reader-help-dialog button').click()")?;

    // 保存データ 0 件のエクスポート経路。
    // 一時ダウンロード先を指定し、ファイルが生成されないことを確認する。
    let empty_download_dir = ctx.temp_dir().join("empty-downloads");
    fs::create_dir_all(&empty_download_dir).map_err(|e| {
        format!(
            "empty-downloads ディレクトリを作成できません: {}: {}",
            empty_download_dir.display(),
            e
        )
    })?;
    let download_path = empty_download_dir.to_string_lossy().to_string();
    ctx.send(
        "Browser.setDownloadBehavior",
        Json::obj(vec![
            ("behavior", Json::str("allow")),
            ("downloadPath", Json::owned(download_path)),
            ("eventsEnabled", Json::from_bool(true)),
        ]),
    )?;
    ctx.evaluate("localStorage.clear()")?;
    sleep_secs(0.3);
    // スクロール保存のデバウンスで位置が再登録される可能性があるため直前に再クリアする。
    ctx.evaluate("localStorage.clear()")?;
    ctx.evaluate("document.querySelector('#reader-export').click()")?;
    let no_data_status = ctx.wait_until(
        "document.querySelector('.reader-status')?.textContent?.includes('エクスポートする読書位置がありません') === true",
        5.0,
    )?;
    ctx.check_simple(
        "保存データ 0 件のエクスポートで状態メッセージが出る",
        no_data_status,
    );
    // ダウンロードが始まる場合に備えて待ってからディレクトリを確認する。
    sleep_secs(1.0);
    let mut empty_files: Vec<String> = Vec::new();
    if let Ok(entries) = fs::read_dir(&empty_download_dir) {
        for entry in entries.flatten() {
            empty_files.push(entry.file_name().to_string_lossy().to_string());
        }
    }
    ctx.check(
        "保存データ 0 件ではエクスポートファイルが生成されない",
        empty_files.is_empty(),
        &format!("(files={})", python_list_repr(&empty_files)),
    );
    let _ = fs::remove_dir_all(&empty_download_dir);

    // 文字縮小: A+ で大きくした後に A- で元のサイズへ戻ることと、
    // 最小値で A- が disabled になることを確認する。
    // 後続テストへ影響しないよう、クリアしてからサンプルを開き直す。
    ctx.evaluate("localStorage.clear()")?;
    ctx.reload_reader()?;
    ctx.open_sample()?;
    ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        10.0,
    )?;
    let base_font = ctx.evaluate(
        "getComputedStyle(document.querySelector('.reader-html')).fontSize",
    )?;
    ctx.evaluate("document.querySelector('#reader-font-larger').click()")?;
    ctx.wait_until(
        "getComputedStyle(document.querySelector('.reader-html')).fontSize === '20px'",
        5.0,
    )?;
    ctx.evaluate("document.querySelector('#reader-font-smaller').click()")?;
    let font_restored_expr = format!(
        "(() => {{ const el = document.querySelector('.reader-html'); return !!el && getComputedStyle(el).fontSize === {}; }})()",
        base_font.js_literal()
    );
    let font_restored = ctx.wait_until(&font_restored_expr, 5.0)?;
    ctx.check(
        "A- で文字サイズが元に戻る",
        font_restored,
        &format!("(base={})", base_font.py_repr()),
    );
    ctx.evaluate("document.querySelector('#reader-font-smaller').click()")?;
    let smaller_disabled = ctx.wait_until(
        "document.querySelector('#reader-font-smaller')?.disabled === true",
        5.0,
    )?;
    ctx.check_simple(
        "最小値まで下げると A- が disabled になる",
        smaller_disabled,
    );

    // - キーでも文字が小さくなる（CDP の Input.dispatchKeyEvent を使用）。
    ctx.evaluate("document.querySelector('#reader-font-larger').click()")?;
    ctx.wait_until(
        "getComputedStyle(document.querySelector('.reader-html')).fontSize === '18px'",
        5.0,
    )?;
    let before_minus = ctx.evaluate(
        "getComputedStyle(document.querySelector('.reader-html')).fontSize",
    )?;
    ctx.evaluate("document.body.focus()")?;
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyDown")),
            ("key", Json::str("-")),
            ("code", Json::str("Minus")),
            ("text", Json::str("-")),
            ("windowsVirtualKeyCode", Json::from_i64(189)),
        ]),
    )?;
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyUp")),
            ("key", Json::str("-")),
            ("code", Json::str("Minus")),
            ("windowsVirtualKeyCode", Json::from_i64(189)),
        ]),
    )?;
    let minus_shrunk = ctx.wait_until(
        "getComputedStyle(document.querySelector('.reader-html')).fontSize === '16px'",
        5.0,
    )?;
    ctx.check(
        "- キーで文字サイズが小さくなる",
        minus_shrunk,
        &format!("(before={})", before_minus.py_repr()),
    );

    // localStorage の setItem を一時的に失敗させ、設定保存の失敗が利用者向け
    // status と console.error の両方へ出ることを確認する。オーバーライドは
    // 後続チェックへ影響しないよう必ず元に戻す。
    let save_failure_result: Res<()> = (|| {
        ctx.evaluate(
            r#"(() => {
      window.__orbOriginalSetItem = Storage.prototype.setItem;
      window.__orbOriginalConsoleError = console.error;
      window.__orbSaveErrors = [];
      Storage.prototype.setItem = function () {
        throw new Error('QuotaExceededError (E2E)');
      };
      console.error = function (...args) {
        window.__orbSaveErrors.push(args.map(String).join(' '));
        return window.__orbOriginalConsoleError.apply(console, args);
      };
      return true;
    })()"#,
        )?;
        ctx.evaluate("document.querySelector('#reader-font-larger').click()")?;
        let save_error_shown = ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('保存に失敗しました')",
            5.0,
        )?;
        let save_error_status = ctx.evaluate(
            "document.querySelector('.reader-status')?.textContent ?? ''",
        )?;
        let save_error_logs = ctx.evaluate("JSON.stringify(window.__orbSaveErrors ?? [])")?;
        let save_error_console = if save_error_logs.truthy() {
            Json::parse(&save_error_logs.py_str())
                .map_err(|e| format!("保存エラーログの JSON を解析できません: {}", e))?
        } else {
            Json::arr(vec![])
        };
        let console_has = save_error_console
            .as_array()
            .map(|lines| lines.iter().any(|line| line.py_str().contains("保存に失敗")))
            .unwrap_or(false);
        ctx.check(
            "保存失敗時に status と console へ通知する",
            save_error_shown
                && save_error_status
                    .py_str()
                    .contains("ブラウザの設定または空き容量")
                && console_has,
            &format!(
                "(status={}, console={})",
                save_error_status.py_repr(),
                save_error_console.py_repr()
            ),
        );
        Ok(())
    })();
    let save_failure_cleanup = ctx.evaluate(
        r#"(() => {
      Storage.prototype.setItem = window.__orbOriginalSetItem;
      console.error = window.__orbOriginalConsoleError;
      delete window.__orbOriginalSetItem;
      delete window.__orbOriginalConsoleError;
      delete window.__orbSaveErrors;
      return true;
    })()"#,
    );
    save_failure_cleanup?;
    save_failure_result?;

    // 設定画面: ブラウザ単体では window.__TAURI__ が無いため invoke せず、
    // 例外ではなく「デスクトップ版のみ利用可能」が表示されることを確認する。
    // エラーはページ読込前に注入したリスナーで収集する（SPA 遷移でも維持される）。
    ctx.send(
        "Page.addScriptToEvaluateOnNewDocument",
        Json::obj(vec![(
            "source",
            Json::str(
                r#"window.__orbSettingsErrors = [];window.addEventListener('error', (e) => window.__orbSettingsErrors.push(String(e.message)));window.addEventListener('unhandledrejection', (e) => window.__orbSettingsErrors.push(String(e.reason)));"#,
            ),
        )]),
    )?;
    let settings_url = format!("http://127.0.0.1:{}/settings", ctx.port);
    ctx.send(
        "Page.navigate",
        Json::obj(vec![("url", Json::owned(settings_url))]),
    )?;
    let settings_mounted =
        ctx.wait_until_default("document.querySelector('.settings-form') !== null")?;
    let offline_notice = ctx.wait_until(
        "document.querySelector('.settings-form')?.textContent.includes('デスクトップ版のみ利用可能')",
        5.0,
    )?;
    let settings_errors = ctx.evaluate(
        "Array.isArray(window.__orbSettingsErrors) ? window.__orbSettingsErrors : ['listener missing']",
    )?;
    ctx.check(
        "ブラウザ版の設定画面は例外なくデスクトップ版のみと表示する",
        settings_mounted
            && offline_notice
            && json_equal(&settings_errors, &Json::arr(vec![])),
        &format!(
            "(mounted={}, notice={}, errors={})",
            Json::from_bool(settings_mounted).py_repr(),
            Json::from_bool(offline_notice).py_repr(),
            settings_errors.py_repr()
        ),
    );

    // ADR-0128 / R6 PR-M11: ブラウザ版の設定フォームは読み取り専用契約。
    // text/number（と API Key の password）が readonly、checkbox/select が disabled
    // で、常時説明の settings-notice が表示されることを確認する（既存 1 件は維持）。
    let settings_readonly = {
        let value = ctx.evaluate(
            r#"(() => {
      const form = document.querySelector('.settings-form');
      if (!form) return { mounted: false };
      const texts = Array.from(form.querySelectorAll(
        'input[type="text"], input[type="number"]'));
      const password = form.querySelector('input[type="password"]');
      const toggles = Array.from(form.querySelectorAll(
        'input[type="checkbox"], select'));
      const notice = Array.from(form.querySelectorAll('.settings-notice'))
        .some((el) => el.textContent.includes('ブラウザ版は表示のみです'));
      // ADR-0222 / ADR-0277: updater 未実装の固定文言が常時あり、editable input は無い。
      const updaterNotice = Array.from(form.querySelectorAll('.settings-notice'))
        .some((el) => el.textContent.includes('アプリ内自動更新は未実装'));
      const updaterInputAbsent = form.querySelector('#settings-check-updates') === null;
      return {
        mounted: true,
        textCount: texts.length,
        textsReadonly: texts.length > 0 && texts.every((el) => el.readOnly === true),
        passwordReadonly: password !== null && password.readOnly === true,
        toggleCount: toggles.length,
        togglesDisabled: toggles.length > 0 && toggles.every((el) => el.disabled === true),
        notice: notice,
        updaterNotice: updaterNotice,
        updaterInputAbsent: updaterInputAbsent,
      };
    })()"#,
        )?;
        if value.truthy() {
            value
        } else {
            Json::obj(vec![])
        }
    };
    let settings_flag = |key: &str| {
        settings_readonly.get(key).and_then(Json::as_bool) == Some(true)
    };
    ctx.check(
        "ブラウザ版の設定フォームは入力不可で常時説明を表示する",
        settings_flag("mounted")
            && settings_flag("textsReadonly")
            && settings_flag("passwordReadonly")
            && settings_flag("togglesDisabled")
            && settings_flag("notice")
            && settings_flag("updaterNotice")
            && settings_flag("updaterInputAbsent"),
        &format!("(state={})", settings_readonly.py_repr()),
    );

    // ADR-0271 / 0272: desktop 相当の Tauri mock 成功経路。get_config は完全な
    // ConfigView を返し、update_config_patch は expected + 1 の ConfigView を返す。
    // 保存ボタン押下後に固定成功文言・revision の +1・JS エラー 0 を 1 check で検証する。
    // 注入は addScriptToEvaluateOnNewDocument、後始末は identifier を使う try/finally で
    // 確実に削除し、再 navigated する後続チェックへ漏らさない。
    let mock_config = Json::parse(
        r#"{
        "revision": 0,
        "general": {
            "language": "ja",
            "theme": "auto",
            "check_updates": true,
            "log_level": "info"
        },
        "ai": {
            "enabled": false,
            "default_provider": "openai",
            "openai": {
                "base_url": "https://api.openai.com/v1",
                "has_api_key": true,
                "model": "gpt-4o-mini",
                "organization": null
            },
            "ollama": {
                "base_url": "http://localhost:11434",
                "model": "llama3.1:8b"
            },
            "max_tokens_per_request": 4096,
            "timeout_secs": 60,
            "streaming": true
        },
        "lint": {
            "enabled": true,
            "enable_rules": [],
            "disable_rules": [],
            "auto_fix": false,
            "warnings_as_errors": false
        },
        "storage": {
            "local_roots": [
                {"id": "root-1", "name": "Local", "read_only": false}
            ],
            "google_drive": null
        },
        "editor": {
            "font_family": "monospace",
            "font_size": 14.0,
            "line_height": 1.6,
            "tab_size": 2,
            "insert_spaces": true,
            "line_numbers": true,
            "word_wrap": true,
            "minimap": false,
            "vim_mode": false,
            "match_brackets": true,
            "auto_close_brackets": true,
            "indent_with_tabs": false
        },
        "reader": {
            "font_family": "serif",
            "font_size": 16.0,
            "line_height": 1.8,
            "theme": "auto",
            "column_width": null,
            "scroll_mode": "vertical",
            "hyphenation": false,
            "vertical_writing": false,
            "show_page_numbers": true,
            "remember_position": true
        }
    }"#,
    )
    .map_err(|e| format!("Tauri mock 設定の JSON を解析できません: {}", e))?;
    let tauri_mock_source = r#"window.__orbTauriErrors = [];window.addEventListener('error', (e) => window.__orbTauriErrors.push(String(e.message)));window.addEventListener('unhandledrejection', (e) => window.__orbTauriErrors.push(String(e.reason)));window.__TAURI__ = { core: { invoke: async (command, args) => {const cfg = __CFG__;if (command === 'get_config') return cfg;if (command === 'update_config_patch') {const expected = (args && args.patch && typeof args.patch.expected === 'number') ? args.patch.expected : 0;return Object.assign({}, cfg, {revision: expected + 1});}throw { code: 'CONFIG_INTERNAL', message: 'unexpected command' };} } };"#
        .replace("__CFG__", &mock_config.js_literal());
    let injected = ctx.send(
        "Page.addScriptToEvaluateOnNewDocument",
        Json::obj(vec![("source", Json::owned(tauri_mock_source))]),
    )?;
    let identifier = injected
        .get("result")
        .and_then(|r| r.get("identifier"))
        .cloned();
    let tauri_result: Res<()> = (|| {
        let settings_url = format!("http://127.0.0.1:{}/settings", ctx.port);
        ctx.send(
            "Page.navigate",
            Json::obj(vec![("url", Json::owned(settings_url))]),
        )?;
        ctx.wait_until(
            "document.querySelector('#settings-revision')?.textContent === '0'",
            20.0,
        )?;
        ctx.wait_until(
            "document.querySelector('#settings-save')?.disabled === false",
            20.0,
        )?;
        ctx.evaluate("document.querySelector('#settings-save').click()")?;
        let saved = ctx.wait_until(
            "(() => { const status = document.querySelector('.settings-form [role=\"status\"]')?.textContent || ''; const rev = document.querySelector('#settings-revision')?.textContent; return status.includes('設定を保存しました。') && rev === '1'; })()",
            10.0,
        )?;
        let tauri_status = ctx.evaluate(
            "document.querySelector('.settings-form [role=\"status\"]')?.textContent || ''",
        )?;
        let tauri_revision = ctx.evaluate(
            "document.querySelector('#settings-revision')?.textContent",
        )?;
        let tauri_errors = ctx.evaluate(
            "Array.isArray(window.__orbTauriErrors) ? window.__orbTauriErrors : ['listener missing']",
        )?;
        // R6 A05: desktop（editable=true）では browser-only 説明が DOM に存在しないこと。
        // role=status の <p> は常時存在するため .some() の判定対象は必ず 1 件以上ある。
        let browser_notice_absent = ctx.evaluate(
            "!Array.from(document.querySelectorAll('.settings-form .settings-notice')).some((el) => el.textContent.includes('ブラウザ版は表示のみです'))",
        )?;
        // ADR-0222 / ADR-0277: desktop でも updater 固定文言は常時表示され、
        // check_updates の editable input は DOM に存在しないこと。
        // mock_config の check_updates=true と無関係に固定表示が出る点も同時に確認する。
        let updater_notice = ctx.evaluate(
            "Array.from(document.querySelectorAll('.settings-form .settings-notice')).some((el) => el.textContent.includes('アプリ内自動更新は未実装'))",
        )?;
        let updater_input_absent = ctx.evaluate(
            "document.querySelector('#settings-check-updates') === null",
        )?;
        ctx.check(
            "Tauri モックの設定保存で成功文言と revision +1 と JS エラー 0 を検証",
            saved
                && json_equal(&tauri_errors, &Json::arr(vec![]))
                && browser_notice_absent.as_bool() == Some(true)
                && updater_notice.as_bool() == Some(true)
                && updater_input_absent.as_bool() == Some(true),
            &format!(
                "(status={}, revision={}, errors={}, browserNoticeAbsent={}, updaterNotice={}, updaterInputAbsent={})",
                tauri_status.py_repr(),
                tauri_revision.py_repr(),
                tauri_errors.py_repr(),
                browser_notice_absent.py_repr(),
                updater_notice.py_repr(),
                updater_input_absent.py_repr()
            ),
        );
        Ok(())
    })();
    if let Some(id) = identifier.as_ref().filter(|v| v.truthy()) {
        ctx.send(
            "Page.removeScriptToEvaluateOnNewDocument",
            Json::obj(vec![("identifier", id.clone())]),
        )?;
    }
    tauri_result?;

    Ok(())
}
