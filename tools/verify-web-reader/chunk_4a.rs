fn c4_document_root(ctx: &mut Ctx) -> Res<i64> {
    let document = ctx.send(
        "DOM.getDocument",
        Json::obj(vec![("depth", Json::from_i64(-1))]),
    )?;
    document
        .get("result")
        .and_then(|r| r.get("root"))
        .and_then(|r| r.get("nodeId"))
        .and_then(Json::as_i64)
        .ok_or_else(|| "DOM.getDocument の root.nodeId を取得できません".to_string())
}

fn c4_query_selector_node_id(ctx: &mut Ctx, root_id: i64, selector: &str) -> Res<i64> {
    let node = ctx.send(
        "DOM.querySelector",
        Json::obj(vec![
            ("nodeId", Json::from_i64(root_id)),
            ("selector", Json::str(selector)),
        ]),
    )?;
    node.get("result")
        .and_then(|r| r.get("nodeId"))
        .and_then(Json::as_i64)
        .ok_or_else(|| format!("DOM.querySelector の nodeId を取得できません: {}", selector))
}

fn c4_open_epub_file(ctx: &mut Ctx, path: &Path) -> Res<bool> {
    let root_id = c4_document_root(ctx)?;
    let node_id = c4_query_selector_node_id(ctx, root_id, "#epub-file")?;
    if node_id == 0 {
        return Ok(false);
    }
    ctx.send(
        "DOM.setFileInputFiles",
        Json::obj(vec![
            ("nodeId", Json::from_i64(node_id)),
            (
                "files",
                Json::Arr(vec![Json::owned(path.to_string_lossy().to_string())]),
            ),
        ]),
    )?;
    ctx.evaluate(
        "document.querySelector('#epub-file').dispatchEvent(new Event('change', {bubbles: true}))",
    )?;
    Ok(true)
}

fn c4_option_float_repr(value: Option<f64>) -> String {
    match value {
        None => "None".to_string(),
        Some(n) => {
            if n.is_finite() && n.fract() == 0.0 {
                format!("{:.1}", n)
            } else {
                format!("{}", n)
            }
        }
    }
}

fn checks_4a(ctx: &mut Ctx) -> Res<()> {
    // 同一章内のフラグメント移動も履歴に記録される。
    ctx.open_sample()?;
    ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        10.0,
    )?;
    ctx.select_chapter(1)?;
    ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Part two text.')",
        5.0,
    )?;
    sleep_secs(0.5);
    let before_anchor = ctx.evaluate(
        "document.querySelectorAll('#reader-history option').length",
    )?;
    ctx.evaluate("document.querySelector('#part').scrollIntoView()")?;
    sleep_secs(0.3);
    ctx.evaluate("document.querySelector('#to-start').click()")?;
    sleep_secs(0.8);
    let after_anchor = ctx.evaluate(
        "document.querySelectorAll('#reader-history option').length",
    )?;
    ctx.check(
        "同一章のフラグメント移動で履歴が 1 件増える",
        after_anchor.as_i64() == Some(before_anchor.as_i64().unwrap_or(0) + 1),
        &format!(
            "(before={}, after={})",
            before_anchor.py_str(),
            after_anchor.py_str()
        ),
    );
    let back_enabled = ctx.evaluate(
        "document.querySelector('#reader-back')?.disabled === false",
    )?;
    ctx.check(
        "同一章のフラグメント移動後に戻れる",
        back_enabled.as_bool() == Some(true),
        "",
    );
    // 戻ると #part 付近へ戻る。
    ctx.evaluate("document.querySelector('#reader-back').click()")?;
    sleep_secs(1.0);
    let restored_scroll = ctx.evaluate(&scroll_read_expr(READER_CONTENT, "0"))?;
    ctx.check(
        "戻るでフラグメント移動前の位置へ戻る",
        restored_scroll
            .as_f64()
            .map(|v| v > 0.0)
            .unwrap_or(false),
        &format!("(scrollTop={})", restored_scroll.py_str()),
    );

    // スワイプ閾値の設定。
    let swipe_threshold_exists = ctx.evaluate(
        "document.querySelector('#reader-swipe-threshold') !== null",
    )?;
    ctx.check(
        "スワイプ閾値の入力が存在する",
        swipe_threshold_exists.truthy(),
        "",
    );
    ctx.evaluate(
        r#"(() => { const input = document.querySelector('#reader-swipe-threshold'); input.value = '80'; input.dispatchEvent(new Event('change', {bubbles: true})); })()"#,
    )?;
    sleep_secs(0.5);
    let saved_threshold = ctx.evaluate(
        r#"(() => { const s = JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}'); return s.swipeThreshold; })()"#,
    )?;
    ctx.check(
        "スワイプ閾値が設定に保存される",
        saved_threshold.as_i64() == Some(80),
        &format!("(swipeThreshold={})", saved_threshold.py_repr()),
    );
    // 範囲外はクランプされる。
    ctx.evaluate("localStorage.clear()")?;
    ctx.evaluate(
        r#"localStorage.setItem('openrustbooks:settings', JSON.stringify({swipeThreshold: 999}))"#,
    )?;
    ctx.reload_reader()?;
    sleep_secs(0.5);
    let clamped = ctx.evaluate(
        "document.querySelector('#reader-swipe-threshold')?.value",
    )?;
    ctx.check(
        "範囲外のスワイプ閾値は 120 にクランプされる",
        clamped.as_str() == Some("120"),
        &format!("(value={})", clamped.py_repr()),
    );

    // 本文言語の設定。サンプル EPUB は言語 ja。
    ctx.evaluate("localStorage.clear()")?;
    ctx.open_sample()?;
    ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        10.0,
    )?;
    sleep_secs(0.5);
    let content_lang = ctx.evaluate(
        "document.querySelector('.reader-html')?.getAttribute('lang')",
    )?;
    ctx.check(
        "本文要素に EPUB の言語が設定される",
        content_lang.as_str() == Some("ja"),
        &format!("(lang={})", content_lang.py_repr()),
    );
    let html_lang = ctx.evaluate("document.documentElement.getAttribute('lang')")?;
    ctx.check(
        "UI 全体の言語は変更されない",
        html_lang.as_str() == Some("ja"),
        &format!("(html lang={})", html_lang.py_repr()),
    );

    // 本文領域のアクセシブル名が章タイトルを指す。
    let labelled_by = ctx.evaluate(
        "document.querySelector('.reader-content')?.getAttribute('aria-labelledby')",
    )?;
    ctx.check(
        "本文領域の aria-labelledby が章タイトルを指す",
        labelled_by.as_str() == Some("reader-chapter-title"),
        &format!("(aria-labelledby={})", labelled_by.py_repr()),
    );
    let label_text = ctx.evaluate(
        "document.getElementById('reader-chapter-title')?.textContent || ''",
    )?;
    ctx.check(
        "参照先の章タイトルが入っている",
        label_text.py_str().contains("Chapter"),
        &format!("(text={})", label_text.py_repr()),
    );

    // R6 PR-L02: 可視ラベルが存在する場合は aria-labelledby を優先し、
    // aria-label の重複を避ける。トグル状態は aria-pressed で告知し、
    // 実効ダーク状態（effective_dark = <html> の dark クラス）と同期させる。
    let reader_a11y = ctx.evaluate(
        r#"(() => { const content = document.querySelector('.reader-content'); const theme = document.querySelector('#reader-theme'); const label = content?.getAttribute('aria-label'); const labelledBy = content?.getAttribute('aria-labelledby'); const pressed = theme?.getAttribute('aria-pressed'); const dark = document.documentElement.classList.contains('dark'); return {  label: label ?? null, labelledBy: labelledBy ?? null,  pressed: pressed ?? null, dark: dark,  noDuplicateLabel: label === null || label === '',  namedByTitle: labelledBy === 'reader-chapter-title',  pressedMatchesDark: pressed === (dark ? 'true' : 'false') }; })()"#,
    )?;
    let a11y_flag = |key: &str| -> bool {
        reader_a11y
            .get(key)
            .map(|v| v.truthy())
            .unwrap_or(false)
    };
    let a11y_value = |key: &str| -> Json {
        reader_a11y.get(key).cloned().unwrap_or(Json::Null)
    };
    ctx.check(
        "Reader の ARIA 属性が可視ラベルとトグル状態に整合する",
        a11y_flag("noDuplicateLabel")
            && a11y_flag("namedByTitle")
            && a11y_flag("pressedMatchesDark"),
        &format!(
            "(aria-label={}, aria-labelledby={}, aria-pressed={}, dark={})",
            a11y_value("label").py_repr(),
            a11y_value("labelledBy").py_repr(),
            a11y_value("pressed").py_repr(),
            a11y_value("dark").py_repr()
        ),
    );

    // 縦スクロール閾値の設定。
    let vertical_threshold_exists = ctx.evaluate(
        "document.querySelector('#reader-vertical-threshold') !== null",
    )?;
    ctx.check(
        "縦スクロール閾値の入力が存在する",
        vertical_threshold_exists.truthy(),
        "",
    );
    ctx.evaluate(
        r#"(() => { const input = document.querySelector('#reader-vertical-threshold'); input.value = '60'; input.dispatchEvent(new Event('change', {bubbles: true})); })()"#,
    )?;
    sleep_secs(0.5);
    let saved_vertical = ctx.evaluate(
        r#"(() => { const s = JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}'); return s.verticalScrollThreshold; })()"#,
    )?;
    ctx.check(
        "縦スクロール閾値が設定に保存される",
        saved_vertical.as_i64() == Some(60),
        &format!("(verticalScrollThreshold={})", saved_vertical.py_repr()),
    );
    ctx.evaluate("localStorage.clear()")?;
    ctx.evaluate(
        r#"localStorage.setItem('openrustbooks:settings', JSON.stringify({verticalScrollThreshold: 999}))"#,
    )?;
    ctx.reload_reader()?;
    sleep_secs(0.5);
    let clamped_vertical = ctx.evaluate(
        "document.querySelector('#reader-vertical-threshold')?.value",
    )?;
    ctx.check(
        "範囲外の縦スクロール閾値は 80 にクランプされる",
        clamped_vertical.as_str() == Some("80"),
        &format!("(value={})", clamped_vertical.py_repr()),
    );

    // ブラウザ標準のピンチズームが阻害されていない。
    let viewport = ctx.evaluate(
        "document.querySelector('meta[name=viewport]')?.content || ''",
    )?;
    let viewport_lower = viewport.py_str().to_lowercase();
    ctx.check(
        "viewport がズームを許可している",
        !viewport_lower.contains("user-scalable=no")
            && !viewport_lower.contains("maximum-scale=1"),
        &format!("(viewport={})", viewport.py_repr()),
    );
    let touch_action = ctx.evaluate(
        "getComputedStyle(document.querySelector('.reader-content')).touchAction",
    )?;
    ctx.check(
        "本文領域の touch-action が none でない",
        touch_action.py_str().to_lowercase() != "none",
        &format!("(touch-action={})", touch_action.py_repr()),
    );

    // 旧形式インポート → エクスポート（version 付与）→ 再インポートの連鎖。
    ctx.evaluate("localStorage.clear()")?;
    let legacy_payload = Json::obj(vec![(
        "openrustbooks:position:sample.epub:legacy",
        Json::obj(vec![
            ("chapterIndex", Json::from_i64(0)),
            ("fragment", Json::Null),
            ("scrollTop", Json::from_i64(17)),
            ("savedAt", Json::from_i64(2000)),
        ]),
    )]);
    let legacy_path = ctx.temp_dir().join("legacy-roundtrip.json");
    fs::write(&legacy_path, legacy_payload.to_json())
        .map_err(|e| format!("旧形式 JSON を書き込めません: {}: {}", legacy_path.display(), e))?;
    let root_id_legacy = c4_document_root(ctx)?;
    let node_id_legacy =
        c4_query_selector_node_id(ctx, root_id_legacy, "#reader-import-file")?;
    if node_id_legacy != 0 {
        // 旧形式をインポートする。
        ctx.select_import_file(node_id_legacy, &legacy_path, true)?;
        ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('件インポートしました')",
            5.0,
        )?;
        let legacy_pos = ctx.evaluate(
            "JSON.parse(localStorage.getItem('openrustbooks:position:sample.epub:legacy'))",
        )?;
        ctx.check(
            "旧形式をインポートすると位置が復元される",
            !legacy_pos.is_null()
                && legacy_pos.get("scrollTop").and_then(Json::as_i64) == Some(17),
            &format!("(legacy={})", legacy_pos.py_repr()),
        );

        // エクスポートして version: 1 が付くことを確認する。
        let legacy_dl = ctx.temp_dir().join("legacy-downloads");
        fs::create_dir_all(&legacy_dl).map_err(|e| {
            format!(
                "旧形式ダウンロード先を作成できません: {}: {}",
                legacy_dl.display(),
                e
            )
        })?;
        ctx.send(
            "Browser.setDownloadBehavior",
            Json::obj(vec![
                ("behavior", Json::str("allow")),
                (
                    "downloadPath",
                    Json::owned(legacy_dl.to_string_lossy().to_string()),
                ),
                ("eventsEnabled", Json::from_bool(true)),
            ]),
        )?;
        ctx.evaluate("document.querySelector('#reader-export').click()")?;
        let mut exported_path: Option<PathBuf> = None;
        let deadline = deadline_after(10.0);
        while Instant::now() < deadline {
            let mut candidates: Vec<PathBuf> = fs::read_dir(&legacy_dl)
                .map_err(|e| {
                    format!(
                        "旧形式ダウンロード先を読めません: {}: {}",
                        legacy_dl.display(),
                        e
                    )
                })?
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .map(|name| name.ends_with(".json"))
                        .unwrap_or(false)
                })
                .collect();
            candidates.sort();
            if let Some(first) = candidates.into_iter().next() {
                exported_path = Some(first);
                break;
            }
            sleep_secs(0.2);
        }
        ctx.check(
            "旧形式インポート後にエクスポートできる",
            exported_path.is_some(),
            "",
        );
        if let Some(exported_path) = exported_path {
            let exported_text = fs::read_to_string(&exported_path).map_err(|e| {
                format!(
                    "エクスポート JSON を読めません: {}: {}",
                    exported_path.display(),
                    e
                )
            })?;
            let exported_payload = Json::parse(&exported_text)
                .map_err(|e| format!("エクスポート JSON のパースに失敗しました: {}", e))?;
            let export_version_ok =
                exported_payload.get("version").and_then(Json::as_i64) == Some(1);
            let export_has_legacy_position = exported_payload
                .get("positions")
                .and_then(|positions| {
                    positions.get("openrustbooks:position:sample.epub:legacy")
                })
                .is_some();
            ctx.check(
                "旧形式由来のエクスポートに version: 1 が付く",
                export_version_ok && export_has_legacy_position,
                "",
            );
            // そのファイルを再インポートしても位置が残る。
            ctx.evaluate("localStorage.clear()")?;
            let node_id_reimport =
                c4_query_selector_node_id(ctx, root_id_legacy, "#reader-import-file")?;
            if node_id_reimport != 0 {
                ctx.select_import_file(node_id_reimport, &exported_path, true)?;
                ctx.wait_until(
                    "document.querySelector('.reader-status')?.textContent.includes('件インポートしました')",
                    5.0,
                )?;
                let reimported = ctx.evaluate(
                    "JSON.parse(localStorage.getItem('openrustbooks:position:sample.epub:legacy'))",
                )?;
                ctx.check(
                    "旧形式由来のエクスポートを再インポートできる",
                    !reimported.is_null()
                        && reimported.get("scrollTop").and_then(Json::as_i64) == Some(17),
                    &format!("(reimported={})", reimported.py_repr()),
                );
            }
        }
        let _ = fs::remove_dir_all(&legacy_dl);
    }

    // 閾値ちょうどの画像では警告が出ない（既存サンプル 4000px）。
    ctx.evaluate("localStorage.clear()")?;
    ctx.open_sample()?;
    ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        10.0,
    )?;
    sleep_secs(1.0);
    let no_warning = ctx.evaluate(
        r#"(() => { const s = document.querySelector('.reader-status')?.textContent || ''; return !s.includes('大きな画像を検出しました'); })()"#,
    )?;
    ctx.check(
        "4000px の画像では警告が出ない",
        no_warning.as_bool() == Some(true),
        "",
    );

    // 閾値超えの画像を持つ EPUB を生成して開く。
    let big_ch2 = CH2.replace(
        "<img id=\"tall\" src=\"images/tall.png\" alt=\"tall\"/>",
        "<img id=\"huge\" src=\"images/huge.png\" alt=\"huge\"/>",
    );
    let big_epub = ctx.temp_dir().join("huge.epub");
    let big_entries: Vec<(String, Vec<u8>)> = vec![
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
            big_ch2.into_bytes(),
        ),
        (
            "OEBPS/images/pic.png".to_string(),
            PNG_BYTES.to_vec(),
        ),
        (
            "OEBPS/images/huge.png".to_string(),
            tall_png_py(10, 5000),
        ),
    ];
    write_zip_owned(&big_epub, &big_entries)?;

    if c4_open_epub_file(ctx, &big_epub)? {
        ctx.wait_until(
            "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
            10.0,
        )?;
        ctx.select_chapter(1)?;
        ctx.wait_until(
            "document.querySelector('#huge')?.naturalHeight === 5000",
            10.0,
        )?;
        let warned = ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('大きな画像を検出しました')",
            5.0,
        )?;
        let warning = ctx.evaluate(
            "document.querySelector('.reader-status')?.textContent || ''",
        )?;
        ctx.check(
            "5000px の画像で警告が出る",
            warned,
            &format!("(status={})", warning.py_repr()),
        );
    }

    // 壊れた画像（complete() true / naturalWidth 0）を含む章でも、位置復元が
    // 上限 2 秒まで待たされない（R6 TD-M10 / ADR-0225）。正常画像の待ち契約は
    // 既存の「位置の適用は画像の読み込み完了を待つ」check で維持する。
    // 章に含める画像は壊れた 1 枚だけとし、描画開始→位置適用完了を実測する。
    let broken_ch2 = CH2
        .replace(
            "<img id=\"tall\" src=\"images/tall.png\" alt=\"tall\"/>",
            "<img id=\"broken\" src=\"images/broken.png\" alt=\"broken\"/>",
        )
        .replace(
            "<img id=\"evil-svg\" src=\"images/evil.svg\" alt=\"evil svg\"/>",
            "",
        );
    let broken_epub = ctx.temp_dir().join("broken.epub");
    let broken_entries: Vec<(String, Vec<u8>)> = vec![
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
            broken_ch2.into_bytes(),
        ),
        (
            "OEBPS/images/pic.png".to_string(),
            PNG_BYTES.to_vec(),
        ),
        // 画像としてデコードできないバイト列。リソース解決は成功し Blob URL が
        // 設定されるが、ブラウザは error を出し自然幅が 0 のままになる。
        (
            "OEBPS/images/broken.png".to_string(),
            b"not a valid png".to_vec(),
        ),
    ];
    write_zip_owned(&broken_epub, &broken_entries)?;

    ctx.evaluate("localStorage.clear()")?;
    let mut settled = false;
    let mut timing = Json::obj(vec![]);
    let mut broken_state = Json::obj(vec![]);
    if c4_open_epub_file(ctx, &broken_epub)? {
        let opened_broken = ctx.wait_until(
            "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
            10.0,
        )?;
        if opened_broken {
            // 第 2 章の本文が現れた時刻を描画開始、本文がスクロールされた時刻を
            // 位置適用完了として performance.now() の差を実測する（待ち後計測の
            // 偽陽性を避ける）。
            let probe = r#"(() => { window.__brokenSettle = {started: null, applied: null}; const tick = () => {  const state = window.__brokenSettle;  if (state.applied !== null) return;  const html = document.querySelector('.reader-html');  if (html && state.started === null      && html.textContent.includes('Part two text.')) {   state.started = performance.now();  }  if (state.started !== null && __SCROLL__ > 0) {   state.applied = performance.now();  }  requestAnimationFrame(tick); }; requestAnimationFrame(tick);})()"#
                .replace("__SCROLL__", &scroll_read_expr(READER_CONTENT, "0"));
            ctx.evaluate(&probe)?;
            ctx.evaluate("document.querySelector('#to-ch2-part').click()")?;
            settled = ctx.wait_until(
                "window.__brokenSettle && window.__brokenSettle.applied !== null",
                6.0,
            )?;
            timing = ctx.evaluate("window.__brokenSettle")?;
            if !timing.truthy() {
                timing = Json::obj(vec![]);
            }
            broken_state = ctx.evaluate(
                r#"(() => { const img = document.querySelector('#broken'); return {src: img?.getAttribute('src') ?? '',  complete: img?.complete === true, width: img?.naturalWidth ?? -1}; })()"#,
            )?;
            if !broken_state.truthy() {
                broken_state = Json::obj(vec![]);
            }
        }
    }
    let started = timing
        .get("started")
        .filter(|v| !v.is_null())
        .and_then(Json::as_f64);
    let applied = timing
        .get("applied")
        .filter(|v| !v.is_null())
        .and_then(Json::as_f64);
    let elapsed: Option<f64> = if settled {
        match (started, applied) {
            (Some(start), Some(end)) => Some(end - start),
            _ => None,
        }
    } else {
        None
    };
    ctx.check(
        "壊れた画像を含む章の位置復元が 1.5 秒未満で完了する",
        settled
            && elapsed
                .map(|value| 0.0 <= value && value < 1500.0)
                .unwrap_or(false)
            && broken_state
                .get("src")
                .map(|v| v.py_str())
                .unwrap_or_default()
                .starts_with("blob:")
            && broken_state.get("complete").and_then(Json::as_bool) == Some(true)
            && broken_state.get("width").and_then(Json::as_i64) == Some(0),
        &format!(
            "(elapsed={}, broken={})",
            c4_option_float_repr(elapsed),
            broken_state.py_repr()
        ),
    );

    Ok(())
}
