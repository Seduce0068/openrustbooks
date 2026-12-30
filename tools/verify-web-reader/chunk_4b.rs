fn checks_4b(ctx: &mut Ctx) -> Res<()> {
    // 既存サンプル（remote-resources 宣言なし）では警告が出ない。
    ctx.evaluate("localStorage.clear()")?;
    ctx.open_sample()?;
    ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        10.0,
    )?;
    sleep_secs(1.0);
    let no_remote_warning = ctx.evaluate(
        r#"(() => { const s = document.querySelector('.reader-status')?.textContent || ''; return !s.includes('リモートリソース'); })()"#,
    )?;
    ctx.check(
        "宣言なしでは remote-resources 警告が出ない",
        no_remote_warning.as_bool() == Some(true),
        "",
    );

    // remote-resources を宣言する EPUB を生成して開く。
    let remote_opf = OPF.replace(
        "properties=\"nav\"",
        "properties=\"nav remote-resources\"",
    );
    let remote_epub = ctx.temp_dir().join("remote.epub");
    let remote_entries: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".to_string(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".to_string(),
            CONTAINER.as_bytes().to_vec(),
        ),
        (
            "OEBPS/content.opf".to_string(),
            remote_opf.into_bytes(),
        ),
        ("OEBPS/nav.xhtml".to_string(), NAV.as_bytes().to_vec()),
        ("OEBPS/ch1.xhtml".to_string(), CH1.as_bytes().to_vec()),
        ("OEBPS/ch2.xhtml".to_string(), CH2.as_bytes().to_vec()),
        (
            "OEBPS/images/pic.png".to_string(),
            PNG_BYTES.to_vec(),
        ),
        (
            "OEBPS/images/tall.png".to_string(),
            tall_png_py(3000, 4000),
        ),
    ];
    write_zip_owned(&remote_epub, &remote_entries)?;

    if c4_open_epub_file(ctx, &remote_epub)? {
        ctx.wait_until(
            "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
            10.0,
        )?;
        let remote_warned = ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('リモートリソース')",
            5.0,
        )?;
        let remote_status = ctx.evaluate(
            "document.querySelector('.reader-status')?.textContent || ''",
        )?;
        ctx.check(
            "remote-resources 宣言で警告が出る",
            remote_warned,
            &format!("(status={})", remote_status.py_repr()),
        );
    }

    // オプトインの画像縮小。幅が本文より大きい 4500x100 の画像を使う。
    let downscale_toggle_exists =
        ctx.evaluate("document.querySelector('#reader-downscale') !== null")?;
    ctx.check(
        "画像縮小トグルが存在する",
        downscale_toggle_exists.truthy(),
        "",
    );
    let wide_ch2 = CH2.replace(
        "<img id=\"tall\" src=\"images/tall.png\" alt=\"tall\"/>",
        "<img id=\"wide\" src=\"images/wide.png\" alt=\"wide\"/>",
    );
    let wide_epub = ctx.temp_dir().join("wide.epub");
    let wide_entries: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".to_string(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".to_string(),
            CONTAINER.as_bytes().to_vec(),
        ),
        ("OEBPS/content.opf".to_string(), OPF.as_bytes().to_vec()),
        ("OEBPS/nav.xhtml".to_string(), NAV.as_bytes().to_vec()),
        ("OEBPS/ch1.xhtml".to_string(), CH1.as_bytes().to_vec()),
        (
            "OEBPS/ch2.xhtml".to_string(),
            wide_ch2.into_bytes(),
        ),
        (
            "OEBPS/images/pic.png".to_string(),
            PNG_BYTES.to_vec(),
        ),
        (
            "OEBPS/images/wide.png".to_string(),
            tall_png_py(4500, 100),
        ),
    ];
    write_zip_owned(&wide_epub, &wide_entries)?;

    let _root_id_wide = c4_document_root(ctx)?;

    // 既定（オフ）では縮小されない。
    ctx.evaluate("localStorage.clear()")?;
    ctx.reload_reader()?;
    open_wide(ctx, &wide_epub)?;
    let original_width =
        ctx.evaluate("document.querySelector('#wide')?.naturalWidth ?? 0")?;
    ctx.check(
        "既定では巨大画像が縮小されない",
        original_width.as_i64() == Some(4500),
        &format!("(naturalWidth={})", original_width.py_str()),
    );

    // トグルを有効にして再度開く。
    ctx.evaluate("document.querySelector('#reader-downscale').click()")?;
    sleep_secs(0.3);
    let pressed = ctx.evaluate(
        "document.querySelector('#reader-downscale')?.getAttribute('aria-pressed')",
    )?;
    ctx.check(
        "画像縮小トグルが有効になる",
        pressed.as_str() == Some("true"),
        "",
    );
    open_wide(ctx, &wide_epub)?;
    // 縮小は spawn_local の非同期処理（Canvas → Blob → src 差し替え → load）で
    // 完了時刻に揺れがある。Wasm 側が差し替え後の load で付与する
    // data-downscaled シグナルを待ってから naturalWidth を読む。
    // wait_until の戻り値を確認し、タイムアウト時は診断情報を出してから
    // 再待機する（期待値・チェック数は変更しない）。
    let downscaled = r#"(() => { const img = document.querySelector('#wide'); return img?.getAttribute('data-downscaled') === '1' && img.naturalWidth > 0 && img.naturalWidth <= 2000; })()"#;
    let resized = ctx.wait_until(downscaled, 10.0)?;
    if !resized {
        let diag = ctx.evaluate(
            r#"(() => { const img = document.querySelector('#wide'); return { naturalWidth: img?.naturalWidth ?? 0, src: (img?.src || '').slice(0, 64), status: document.querySelector('.reader-status')?.textContent || '', }; })()"#,
        )?;
        println!(
            "warn 画像縮小の完了待ちが 10s でタイムアウト: {}",
            diag.py_str()
        );
        let _ = ctx.wait_until(downscaled, 10.0)?;
    }
    let resized_width =
        ctx.evaluate("document.querySelector('#wide')?.naturalWidth ?? 0")?;
    ctx.check(
        "有効時は巨大画像が 2000px 以下に縮小される",
        resized_width
            .as_f64()
            .map(|value| 0.0 < value && value <= 2000.0)
            .unwrap_or(false),
        &format!("(naturalWidth={})", resized_width.py_str()),
    );
    let resized_mime = ctx.evaluate(
        r#"fetch(document.querySelector('#wide').src).then((r) => r.blob()).then((b) => b.type)"#,
    )?;
    ctx.check(
        "縮小後も元画像の MIME が保持される",
        resized_mime.as_str() == Some("image/png"),
        &format!("(mime={})", resized_mime.py_repr()),
    );

    // 表示設定の一括リセット。
    let reset_button_exists =
        ctx.evaluate("document.querySelector('#reader-reset-settings') !== null")?;
    ctx.check("リセットボタンが存在する", reset_button_exists.truthy(), "");
    // 複数の設定を変更する。
    ctx.evaluate("document.querySelector('#reader-font-larger').click()")?;
    ctx.evaluate("document.querySelector('#reader-line-spacing').click()")?;
    ctx.evaluate("document.querySelector('#reader-theme').click()")?;
    ctx.evaluate(
        r#"(() => { const input = document.querySelector('#reader-swipe-threshold'); input.value = '100'; input.dispatchEvent(new Event('change', {bubbles: true})); })()"#,
    )?;
    // 設定変更は保存完了を条件に待つ（固定 sleep を置換）。
    ctx.wait_until(
        r#"(() => { const s = JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}'); return s.swipeThreshold === 100 && s.dark === true; })()"#,
        3.0,
    )?;
    let modified = ctx.evaluate(
        "JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}')",
    )?;
    ctx.check(
        "リセット前に設定が変更されている",
        modified.get("swipeThreshold").and_then(Json::as_i64) == Some(100)
            && modified.get("dark").and_then(Json::as_bool) == Some(true),
        &format!("(settings={})", modified.py_repr()),
    );
    ctx.evaluate("document.querySelector('#reader-reset-settings').click()")?;
    // リセット後の設定保存と状態メッセージの両方を条件に待つ。
    ctx.wait_until(
        r#"(() => { const s = JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}'); return s.swipeThreshold === 50 && s.dark === false && (document.querySelector('.reader-status')?.textContent ?? '')      .includes('表示設定をリセットしました'); })()"#,
        3.0,
    )?;
    let reset = ctx.evaluate(
        "JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}')",
    )?;
    ctx.check(
        "リセットで全表示設定が既定値になる",
        reset.get("fontScale").and_then(Json::as_i64) == Some(1)
            && reset.get("lineHeight").and_then(Json::as_i64) == Some(1)
            && reset.get("dark").and_then(Json::as_bool) == Some(false)
            && reset.get("followSystem").and_then(Json::as_bool) == Some(false)
            && reset.get("swipeThreshold").and_then(Json::as_i64) == Some(50)
            && reset.get("verticalScrollThreshold").and_then(Json::as_i64) == Some(30)
            && reset.get("downscaleImages").and_then(Json::as_bool) == Some(false),
        &format!("(settings={})", reset.py_repr()),
    );
    let reset_status = ctx.evaluate(
        "document.querySelector('.reader-status')?.textContent || ''",
    )?;
    ctx.check(
        "リセットの状態メッセージが出る",
        reset_status
            .as_str()
            .unwrap_or("")
            .contains("表示設定をリセットしました"),
        &format!("(status={})", reset_status.py_repr()),
    );

    // リセット時の設定保存失敗: setItem を一時的に失敗させ、成功文言を出さずに
    // status と console.error の固定分類文言だけが出ることを確認する（ADR-0165）。
    // 設定キーは後続テストも使うため、try/finally でオーバーライドとキーの値を戻す。
    let settings_key_js = js_string("openrustbooks:settings");
    let settings_before_failed_reset = ctx.evaluate(&format!(
        "localStorage.getItem({})",
        settings_key_js
    ))?;
    let reset_fail_result: Res<()> = (|| {
        ctx.evaluate(
            r#"(() => {
              window.__orbResetOriginalSetItem = Storage.prototype.setItem;
              window.__orbResetOriginalConsoleError = console.error;
              window.__orbResetSaveErrors = [];
              Storage.prototype.setItem = function () {
                throw new Error('QuotaExceededError (E2E reset)');
              };
              console.error = function (...args) {
                window.__orbResetSaveErrors.push(args.map(String).join(' '));
                return window.__orbResetOriginalConsoleError.apply(console, args);
              };
              return true;
            })()"#,
        )?;
        ctx.evaluate("document.querySelector('#reader-reset-settings').click()")?;
        let reset_fail_shown = ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('保存に失敗しました')",
            5.0,
        )?;
        let reset_fail_status = ctx.evaluate(
            "document.querySelector('.reader-status')?.textContent ?? ''",
        )?;
        let reset_fail_logs = ctx.evaluate(
            "JSON.stringify(window.__orbResetSaveErrors ?? [])",
        )?;
        let reset_fail_logs_text = reset_fail_logs.as_str().unwrap_or("").to_string();
        let reset_fail_console = if !reset_fail_logs_text.is_empty() {
            Json::parse(&reset_fail_logs_text)
                .map_err(|e| format!("console エラーログのパースに失敗しました: {}", e))?
        } else {
            Json::arr(vec![])
        };
        let reset_fail_status_text = reset_fail_status.as_str().unwrap_or("");
        let console_line_ok = reset_fail_console
            .as_array()
            .map(|lines| {
                lines
                    .iter()
                    .any(|line| line.py_str().contains("表示設定 の保存に失敗しました"))
            })
            .unwrap_or(false);
        ctx.check(
            "リセット保存失敗時に成功文言を出さず status と console へ通知する",
            reset_fail_shown
                && reset_fail_status_text.contains("ブラウザの設定または空き容量")
                && !reset_fail_status_text.contains("表示設定をリセットしました")
                && console_line_ok,
            &format!(
                "(status={}, console={})",
                reset_fail_status.py_repr(),
                reset_fail_console.py_repr()
            ),
        );
        Ok(())
    })();
    let reset_fail_cleanup: Res<()> = (|| {
        ctx.evaluate(
            r#"(() => {
              if (window.__orbResetOriginalSetItem) {
                Storage.prototype.setItem = window.__orbResetOriginalSetItem;
                delete window.__orbResetOriginalSetItem;
              }
              if (window.__orbResetOriginalConsoleError) {
                console.error = window.__orbResetOriginalConsoleError;
                delete window.__orbResetOriginalConsoleError;
              }
              delete window.__orbResetSaveErrors;
              return true;
            })()"#,
        )?;
        // 保存に失敗したリセットでは設定キーが更新されないため、
        // テスト前の値を書き戻して後続チェックへ影響させない。
        if settings_before_failed_reset.is_null() {
            ctx.evaluate(&format!(
                "localStorage.removeItem({})",
                settings_key_js
            ))?;
        } else {
            ctx.evaluate(&format!(
                "localStorage.setItem({}, {})",
                settings_key_js,
                js_string(settings_before_failed_reset.as_str().unwrap_or(""))
            ))?;
        }
        Ok(())
    })();
    reset_fail_cleanup?;
    reset_fail_result?;

    // JPEG 品質設定。
    let jpeg_input_exists =
        ctx.evaluate("document.querySelector('#reader-jpeg-quality') !== null")?;
    ctx.check(
        "JPEG 品質入力が存在する",
        jpeg_input_exists.truthy(),
        "",
    );
    ctx.evaluate(
        r#"(() => { const input = document.querySelector('#reader-jpeg-quality'); input.value = '70'; input.dispatchEvent(new Event('change', {bubbles: true})); })()"#,
    )?;
    sleep_secs(0.5);
    let jpeg_saved = ctx.evaluate(
        "JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}').jpegQuality",
    )?;
    ctx.check(
        "JPEG 品質が設定に保存される",
        jpeg_saved.as_i64() == Some(70),
        &format!("(jpegQuality={})", jpeg_saved.py_repr()),
    );
    ctx.evaluate("localStorage.clear()")?;
    ctx.evaluate(
        "localStorage.setItem('openrustbooks:settings', JSON.stringify({jpegQuality: 999}))",
    )?;
    ctx.reload_reader()?;
    sleep_secs(0.5);
    let jpeg_clamped = ctx.evaluate(
        "document.querySelector('#reader-jpeg-quality')?.value",
    )?;
    ctx.check(
        "範囲外の JPEG 品質は 100 にクランプされる",
        jpeg_clamped.as_str() == Some("100"),
        &format!("(value={})", jpeg_clamped.py_repr()),
    );

    // キーボードショートカットのヘルプ。
    let help_button_exists =
        ctx.evaluate("document.querySelector('#reader-help') !== null")?;
    ctx.check("ヘルプボタンが存在する", help_button_exists.truthy(), "");
    // 入力欄にフォーカスがあるときは ? を奪わない。
    ctx.evaluate("document.body.focus()")?;
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyDown")),
            ("key", Json::str("?")),
            ("code", Json::str("Slash")),
            ("text", Json::str("?")),
            ("windowsVirtualKeyCode", Json::from_i64(191)),
            ("modifiers", Json::from_i64(8)),
        ]),
    )?;
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyUp")),
            ("key", Json::str("?")),
            ("code", Json::str("Slash")),
            ("windowsVirtualKeyCode", Json::from_i64(191)),
            ("modifiers", Json::from_i64(8)),
        ]),
    )?;
    sleep_secs(0.3);
    let help_open = ctx.evaluate(
        "document.querySelector('#reader-help-dialog')?.open === true",
    )?;
    ctx.check(
        "? キーでヘルプが開く",
        help_open.as_bool() == Some(true),
        "",
    );
    let help_text = ctx.evaluate(
        "document.querySelector('#reader-help-dialog')?.textContent || ''",
    )?;
    let help_text_string = help_text.py_str();
    ctx.check(
        "ヘルプに主要なショートカットが含まれる",
        help_text_string.contains("Previous") && help_text_string.contains("dark mode"),
        &format!(
            "(text={})",
            Json::str(&help_text_string.chars().take(120).collect::<String>()).py_repr()
        ),
    );
    ctx.evaluate("document.querySelector('#reader-help-dialog button').click()")?;
    sleep_secs(0.3);
    let help_closed = ctx.evaluate(
        "document.querySelector('#reader-help-dialog')?.open === false",
    )?;
    ctx.check(
        "ヘルプを閉じられる",
        help_closed.as_bool() == Some(true),
        "",
    );

    // 章タイトルの検索フィルター。
    ctx.evaluate("localStorage.clear()")?;
    ctx.reload_reader()?;
    ctx.open_sample()?;
    ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        10.0,
    )?;
    sleep_secs(0.5);
    let chapter_filter_exists =
        ctx.evaluate("document.querySelector('#reader-chapter-filter') !== null")?;
    ctx.check(
        "章フィルター入力が存在する",
        chapter_filter_exists.truthy(),
        "",
    );
    let all_count = ctx.evaluate(
        "document.querySelectorAll('#reader-chapter-select option').length",
    )?;
    ctx.evaluate(
        r#"(() => { const input = document.querySelector('#reader-chapter-filter'); input.value = 'Two'; input.dispatchEvent(new Event('input', {bubbles: true})); })()"#,
    )?;
    sleep_secs(0.4);
    let filtered_labels = ctx.evaluate(
        r#"Array.from(document.querySelectorAll('#reader-chapter-select option')).map((o) => o.textContent)"#,
    )?;
    ctx.check(
        "フィルターで該当章が残る",
        filtered_labels
            .as_array()
            .map(|labels| labels.iter().any(|label| label.py_str().contains("Two")))
            .unwrap_or(false),
        &format!(
            "(labels={}, all={})",
            filtered_labels.py_repr(),
            all_count.py_str()
        ),
    );
    // 一致しない語では、選択状態を保つため現在章だけが残る。
    ctx.evaluate(
        r#"(() => { const input = document.querySelector('#reader-chapter-filter'); input.value = 'ZZZNOTFOUND'; input.dispatchEvent(new Event('input', {bubbles: true})); })()"#,
    )?;
    sleep_secs(0.4);
    let no_match_labels = ctx.evaluate(
        r#"Array.from(document.querySelectorAll('#reader-chapter-select option')).map((o) => o.textContent)"#,
    )?;
    ctx.check(
        "一致しないフィルターでは現在章だけが残る",
        no_match_labels
            .as_array()
            .map(|labels| labels.len() == 1)
            .unwrap_or(false),
        &format!("(labels={})", no_match_labels.py_repr()),
    );
    ctx.evaluate(
        r#"(() => { const input = document.querySelector('#reader-chapter-filter'); input.value = ''; input.dispatchEvent(new Event('input', {bubbles: true})); })()"#,
    )?;
    sleep_secs(0.4);
    let restored_count = ctx.evaluate(
        "document.querySelectorAll('#reader-chapter-select option').length",
    )?;
    ctx.check(
        "フィルターを消すと全章に戻る",
        json_equal(&restored_count, &all_count),
        &format!(
            "(count={}, expected={})",
            restored_count.py_str(),
            all_count.py_str()
        ),
    );

    // / キーでフィルター入力にフォーカスする。
    ctx.evaluate("document.body.focus()")?;
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyDown")),
            ("key", Json::str("/")),
            ("code", Json::str("Slash")),
            ("text", Json::str("/")),
            ("windowsVirtualKeyCode", Json::from_i64(191)),
        ]),
    )?;
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyUp")),
            ("key", Json::str("/")),
            ("code", Json::str("Slash")),
            ("windowsVirtualKeyCode", Json::from_i64(191)),
        ]),
    )?;
    sleep_secs(0.3);
    let focused_filter = ctx.evaluate(
        "document.activeElement?.id === 'reader-chapter-filter'",
    )?;
    ctx.check(
        "/ キーで章フィルターにフォーカスする",
        focused_filter.as_bool() == Some(true),
        "",
    );
    // ヘルプに / の記載が増えている。
    ctx.evaluate("document.querySelector('#reader-help').click()")?;
    sleep_secs(0.3);
    let help_with_slash = ctx.evaluate(
        "document.querySelector('#reader-help-dialog')?.textContent.includes('chapter filter')",
    )?;
    ctx.check(
        "ヘルプに / の記載がある",
        help_with_slash.as_bool() == Some(true),
        "",
    );
    ctx.evaluate("document.querySelector('#reader-help-dialog button').click()")?;

    // 外部リンクのクリックで window.open が noopener/noreferrer 付きで呼ばれる。
    // 実際にタブを開かず、呼び出し引数だけを記録する。
    ctx.evaluate(
        r#"(() => { window.__openCalls = []; window.open = (url, target, features) => {  window.__openCalls.push({url, target, features}); return null; }; })()"#,
    )?;
    ctx.evaluate("document.querySelector('#external-link').click()")?;
    sleep_secs(0.3);
    let open_calls = ctx.evaluate("window.__openCalls")?;
    let open_calls_len = open_calls
        .as_array()
        .map(|calls| calls.len())
        .unwrap_or(0);
    ctx.check(
        "外部リンクのクリックで window.open が呼ばれる",
        open_calls_len == 1,
        &format!("(calls={})", open_calls.py_repr()),
    );
    if open_calls.truthy() {
        if let Some(call) = open_calls.as_array().and_then(|calls| calls.first()) {
            let call_features = call
                .get("features")
                .map(|value| value.py_str())
                .unwrap_or_else(|| "None".to_string());
            ctx.check(
                "外部リンクが _blank / noopener,noreferrer で開かれる",
                call.get("url").and_then(Json::as_str) == Some("https://example.com")
                    && call.get("target").and_then(Json::as_str) == Some("_blank")
                    && call_features.contains("noopener")
                    && call_features.contains("noreferrer"),
                &format!("(call={})", call.py_repr()),
            );
        }
    }
    // mailto: リンクも同じ分岐で noopener/noreferrer 付きで開かれる。
    ctx.evaluate("window.__openCalls = []")?;
    let mail_href = ctx.evaluate(
        "document.querySelector('#mailto-link')?.getAttribute('href')",
    )?;
    ctx.check(
        "mailto リンクの href が保持される",
        mail_href.as_str() == Some("mailto:test@example.com"),
        &format!("(href={})", mail_href.py_repr()),
    );
    ctx.evaluate("document.querySelector('#mailto-link').click()")?;
    sleep_secs(0.3);
    let mail_calls = ctx.evaluate("window.__openCalls")?;
    let mail_calls_len = mail_calls
        .as_array()
        .map(|calls| calls.len())
        .unwrap_or(0);
    ctx.check(
        "mailto リンクのクリックで window.open が呼ばれる",
        mail_calls_len == 1,
        &format!("(calls={})", mail_calls.py_repr()),
    );
    if mail_calls.truthy() {
        if let Some(call) = mail_calls.as_array().and_then(|calls| calls.first()) {
            let call_features = call
                .get("features")
                .map(|value| value.py_str())
                .unwrap_or_else(|| "None".to_string());
            ctx.check(
                "mailto が _blank / noopener,noreferrer で開かれる",
                call.get("url").and_then(Json::as_str) == Some("mailto:test@example.com")
                    && call.get("target").and_then(Json::as_str) == Some("_blank")
                    && call_features.contains("noopener")
                    && call_features.contains("noreferrer"),
                &format!("(call={})", call.py_repr()),
            );
        }
    }

    // スタブを元に戻す（後続のテストに影響しないように）。
    ctx.reload_reader()?;

    Ok(())
}
