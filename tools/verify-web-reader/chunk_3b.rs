fn checks_3b(ctx: &mut Ctx) -> Res<()> {
    // prefers-contrast: more。色リテラル固定に依存せず、emulation 前後の CSS
    // 変数の変化と背景とのコントラスト比で検証する（ADR-0236）。
    // 枠線は WCAG 1.4.11 の 3:1、補助文字は 1.4.3 の 4.5:1 を要求する。
    let contrast_result: Res<()> = (|| {
        // ライト（OS が light / html.dark なし）
        set_media(ctx, &[("prefers-color-scheme", "light")])?;
        let light_base = contrast_state(ctx)?;
        set_media(
            ctx,
            &[
                ("prefers-color-scheme", "light"),
                ("prefers-contrast", "more"),
            ],
        )?;
        let light_more = contrast_state(ctx)?;
        ctx.check_simple(
            "prefers-contrast: more が有効になる",
            light_more.get("matches").and_then(Json::as_bool) == Some(true),
        );
        let light_bg = light_more.get("bg").and_then(Json::as_str).unwrap_or("");
        let light_border_color = light_more
            .get("border")
            .and_then(Json::as_str)
            .unwrap_or("");
        let light_muted_color = light_more
            .get("muted")
            .and_then(Json::as_str)
            .unwrap_or("");
        let light_border = contrast_ratio(light_bg, light_border_color);
        let light_muted = contrast_ratio(light_bg, light_muted_color);
        ctx.check(
            "ライトで prefers-contrast: more の枠線が強調され 3:1 を満たす",
            light_base.get("border") != light_more.get("border") && light_border >= 3.0,
            &format!(
                "(before={}, after={}, ratio={:.2})",
                c3_opt_repr(light_base.get("border")),
                c3_opt_repr(light_more.get("border")),
                light_border
            ),
        );
        ctx.check(
            "ライトで prefers-contrast: more の補助文字が強調され 4.5:1 を満たす",
            light_base.get("muted") != light_more.get("muted") && light_muted >= 4.5,
            &format!(
                "(before={}, after={}, ratio={:.2})",
                c3_opt_repr(light_base.get("muted")),
                c3_opt_repr(light_more.get("muted")),
                light_muted
            ),
        );

        // ダーク（OS が dark。html.dark 未付与でも media query の dark 経路が適用される）
        set_media(ctx, &[("prefers-color-scheme", "dark")])?;
        let dark_base = contrast_state(ctx)?;
        set_media(
            ctx,
            &[
                ("prefers-color-scheme", "dark"),
                ("prefers-contrast", "more"),
            ],
        )?;
        let dark_more = contrast_state(ctx)?;
        let dark_bg = dark_more.get("bg").and_then(Json::as_str).unwrap_or("");
        let dark_border_color = dark_more
            .get("border")
            .and_then(Json::as_str)
            .unwrap_or("");
        let dark_muted_color = dark_more
            .get("muted")
            .and_then(Json::as_str)
            .unwrap_or("");
        let dark_border = contrast_ratio(dark_bg, dark_border_color);
        let dark_muted = contrast_ratio(dark_bg, dark_muted_color);
        ctx.check(
            "ダークで prefers-contrast: more の枠線が強調され 3:1 を満たす",
            dark_base.get("border") != dark_more.get("border") && dark_border >= 3.0,
            &format!(
                "(before={}, after={}, ratio={:.2})",
                c3_opt_repr(dark_base.get("border")),
                c3_opt_repr(dark_more.get("border")),
                dark_border
            ),
        );
        ctx.check(
            "ダークで prefers-contrast: more の補助文字が強調され 4.5:1 を満たす",
            dark_base.get("muted") != dark_more.get("muted") && dark_muted >= 4.5,
            &format!(
                "(before={}, after={}, ratio={:.2})",
                c3_opt_repr(dark_base.get("muted")),
                c3_opt_repr(dark_more.get("muted")),
                dark_muted
            ),
        );
        Ok(())
    })();
    let contrast_cleanup = ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![("features", Json::Arr(vec![]))]),
    );
    contrast_cleanup?;
    contrast_result?;

    // prefers-reduced-motion: reduce。色の transition は残し、空間移動は外す。
    // フラグメント移動は画像確定待ちの後の 1 回の適用で即時に反映される。
    let reduce_result: Res<()> = (|| {
        ctx.send(
            "Emulation.setEmulatedMedia",
            Json::obj(vec![(
                "features",
                Json::arr(vec![Json::obj(vec![
                    ("name", Json::str("prefers-reduced-motion")),
                    ("value", Json::str("reduce")),
                ])]),
            )]),
        )?;
        sleep_secs(0.3);
        let reduce_state = ctx.evaluate(
            "(() => { const btn = document.querySelector('.btn'); if (!btn || !window.matchMedia('(prefers-reduced-motion: reduce)').matches) return {reduce: false}; const st = getComputedStyle(btn); return { reduce: true, property: st.transitionProperty, duration: st.transitionDuration, animation: st.animationName, transform: st.transform, }; })()",
        )?;
        // 第 1 章へ戻り、フラグメント付きリンクで第 2 章の目的位置へ移動する。
        ctx.evaluate("document.querySelector('#back')?.click()")?;
        let _ = ctx.wait_until(
            "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
            10.0,
        )?;
        ctx.evaluate("document.querySelector('#to-ch2-part').click()")?;
        let scroll_expr = scroll_read_expr(READER_CONTENT, "0");
        let fragment_expr = format!(
            "document.querySelector('.reader-html')?.textContent.includes('Part two text.') && {} > 0",
            scroll_expr
        );
        let fragment_ready = ctx.wait_until(&fragment_expr, 3.0)?;
        let scroll_top = ctx.evaluate(&scroll_expr)?;
        let is_dict = reduce_state.as_object().is_some();
        let properties = if is_dict {
            reduce_state
                .get("property")
                .and_then(Json::as_str)
                .unwrap_or("")
        } else {
            ""
        };
        let reduced_ok = is_dict
            && reduce_state.get("reduce").and_then(Json::as_bool) == Some(true)
            && properties.contains("color")
            && !properties.contains("all")
            && !properties.contains("transform")
            && reduce_state.get("animation").and_then(Json::as_str) == Some("none")
            && reduce_state.get("transform").and_then(Json::as_str) == Some("none")
            && fragment_ready;
        ctx.check(
            "Reduce で色 transition を保ち空間移動なしでフラグメントへ即時移動する",
            reduced_ok,
            &format!(
                "(state={}, scrollTop={})",
                reduce_state.py_repr(),
                scroll_top.py_repr()
            ),
        );
        Ok(())
    })();
    let reduce_cleanup = ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![("features", Json::Arr(vec![]))]),
    );
    reduce_cleanup?;
    reduce_result?;

    // 履歴サマリーの日時表示。章移動したエントリに日時が入る。
    let _ = ctx.open_sample()?;
    let _ = ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        10.0,
    )?;
    sleep_secs(0.5);
    ctx.select_chapter(1)?;
    let _ = ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
        5.0,
    )?;
    sleep_secs(0.5);
    let labels = ctx.evaluate(
        "Array.from(document.querySelectorAll('#reader-history option')).map((o) => o.textContent)",
    )?;
    let has_time = labels
        .as_array()
        .map(|items| items.iter().any(|label| c3_has_datetime(&label.py_str())))
        .unwrap_or(false);
    ctx.check(
        "履歴一覧のラベルに保存日時が表示される",
        has_time,
        &format!("(labels={})", labels.py_repr()),
    );

    // SVG Blob URL のサニタイズ。スクリプトを含む SVG を開いた章で確認する。
    // 直前のテストで ch1 にいるため ch2 へ移動する。
    ctx.select_chapter(1)?;
    let _ = ctx.wait_until(
        "document.querySelector('#evil-svg')?.src.startsWith('blob:') === true",
        5.0,
    )?;
    let svg_src = ctx.evaluate("document.querySelector('#evil-svg')?.src")?;
    let svg_text = ctx.evaluate(
        "fetch(document.querySelector('#evil-svg').src).then((r) => r.text())",
    )?;
    ctx.check_simple(
        "SVG が Blob URL で表示される",
        svg_src
            .as_str()
            .map(|s| s.starts_with("blob:"))
            .unwrap_or(false),
    );
    // SVG のルートには width="20" height="20" がある。img 側の属性は上書きせず
    // 足りない分だけ埋めるため、#evil-svg には 20/20 が付き、サニタイズ済み
    // Blob のルート属性も 20 のまま維持される。
    let svg_dims = ctx.evaluate(
        "(() => { const img = document.querySelector('#evil-svg'); return [img?.getAttribute('width'), img?.getAttribute('height')]; })()",
    )?;
    let svg_text_plain = svg_text.py_str();
    let svg_text_or_empty = if svg_text.truthy() {
        svg_text.py_str()
    } else {
        String::new()
    };
    let svg_trunc120 = Json::str(&c3_truncate(&svg_text_plain, 120)).py_repr();
    let svg_trunc200 = Json::str(&c3_truncate(&svg_text_plain, 200)).py_repr();
    let dims_ok = json_equal(
        &svg_dims,
        &Json::arr(vec![Json::str("20"), Json::str("20")]),
    );
    ctx.check(
        "SVG の既存 width/height が維持される",
        dims_ok
            && svg_text_plain.contains("width=\"20\"")
            && svg_text_plain.contains("height=\"20\""),
        &format!("(dims={}, svg={})", svg_dims.py_repr(), svg_trunc120),
    );
    let lowered = svg_text_or_empty.to_lowercase();
    ctx.check(
        "SVG から script が除去される",
        !lowered.contains("<script"),
        &format!("(svg={})", svg_trunc120),
    );
    ctx.check(
        "SVG から on* 属性が除去される",
        !lowered.contains("onload=") && !lowered.contains("onclick="),
        &format!("(svg={})", svg_trunc120),
    );
    ctx.check(
        "SVG から foreignObject が除去される",
        !lowered.contains("foreignobject"),
        &format!("(svg={})", svg_trunc120),
    );
    ctx.check(
        "SVG から javascript: リンクが除去される",
        !lowered.contains("javascript:")
            && !lowered.replace('\n', "").contains("script:"),
        &format!("(svg={})", svg_trunc120),
    );
    ctx.check(
        "SVG から SMIL 属性書き換えが除去される",
        !lowered.contains("<set") && !lowered.contains("<animate"),
        &format!("(svg={})", svg_trunc120),
    );
    ctx.check(
        "SVG から外部スキーム参照が除去される",
        !lowered.contains("attacker.example") && !lowered.contains("data:image"),
        &format!("(svg={})", svg_trunc200),
    );
    ctx.check(
        "SVG の相対参照は維持される",
        svg_text_plain.contains("images/pic.png"),
        &format!("(svg={})", svg_trunc200),
    );
    let svg_text_lower = svg_text_plain.to_lowercase();
    ctx.check(
        "SVG から xml-stylesheet 処理命令が除去される",
        !svg_text_lower.contains("xml-stylesheet")
            && !svg_text_lower.contains("attacker.example/style.css"),
        &format!("(svg={})", svg_trunc200),
    );
    let pwned = ctx.evaluate("window.__pwned === 1")?;
    ctx.check_simple(
        "SVG のスクリプトが実行されない",
        pwned.as_bool() == Some(false),
    );

    // エクスポート→インポートのラウンドトリップ。
    let download_dir = ctx.temp_dir().join("downloads");
    fs::create_dir_all(&download_dir)
        .map_err(|e| format!("{} の作成に失敗しました: {}", download_dir.display(), e))?;
    ctx.send(
        "Browser.setDownloadBehavior",
        Json::obj(vec![
            ("behavior", Json::str("allow")),
            (
                "downloadPath",
                Json::str(&download_dir.to_string_lossy()),
            ),
            ("eventsEnabled", Json::from_bool(true)),
        ]),
    )?;
    // 書き出す内容を作る（設定・履歴・位置）。
    ctx.evaluate(
        "localStorage.setItem('openrustbooks:settings', JSON.stringify({fontScale: 2, lineHeight: 1, dark: true, followSystem: false}))",
    )?;
    ctx.evaluate(
        "localStorage.setItem('openrustbooks:position:sample.epub:1:1', JSON.stringify({chapterIndex: 1, fragment: null, scrollTop: 33, savedAt: 1000}))",
    )?;
    ctx.evaluate(
        "localStorage.setItem('openrustbooks:history:sample.epub:1:1', JSON.stringify({entries: [{chapterIndex: 0, fragment: null, scrollTop: 0, savedAt: 100}, {chapterIndex: 1, fragment: null, scrollTop: 0, savedAt: 200}], index: 1}))",
    )?;
    ctx.evaluate("document.querySelector('#reader-export').click()")?;
    // ダウンロード完了まで待つ。
    let mut exported: Option<PathBuf> = None;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let candidates = c3_json_files(&download_dir);
        if let Some(first) = candidates.first() {
            exported = Some(first.clone());
            break;
        }
        sleep_secs(0.2);
    }
    ctx.check_simple(
        "エクスポートファイルがダウンロードされる",
        exported.is_some(),
    );
    if let Some(exported) = exported.as_ref() {
        let exported_name = exported
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        ctx.check(
            "エクスポート名にタイムスタンプが付く",
            c3_export_filename_ok(&exported_name),
            &format!("(filename={})", Json::str(&exported_name).py_repr()),
        );
        let exported_text = fs::read_to_string(exported)
            .map_err(|e| format!("{} の読み込みに失敗しました: {}", exported.display(), e))?;
        let payload = Json::parse(&exported_text)
            .map_err(|e| format!("{} の JSON 解析に失敗しました: {}", exported.display(), e))?;
        ctx.check_simple(
            "エクスポートに形式バージョンが含まれる",
            payload.get("version").and_then(Json::as_i64) == Some(1),
        );
        let positions_present = payload.get("positions").is_some();
        let font_scale_restored = payload
            .get("settings")
            .and_then(|s| s.get("fontScale"))
            .and_then(Json::as_i64)
            == Some(2);
        let history_present = payload.get("history").is_some();
        ctx.check_simple(
            "エクスポートに位置・設定・履歴が含まれる",
            positions_present && font_scale_restored && history_present,
        );
        // 書き出したファイルをそのままインポートする。
        ctx.evaluate("localStorage.clear()")?;
        let document = ctx.send(
            "DOM.getDocument",
            Json::obj(vec![("depth", Json::from_i64(-1))]),
        )?;
        let root_id2 = document
            .get("result")
            .and_then(|r| r.get("root"))
            .and_then(|r| r.get("nodeId"))
            .and_then(Json::as_i64)
            .unwrap_or(0);
        let node = ctx.send(
            "DOM.querySelector",
            Json::obj(vec![
                ("nodeId", Json::from_i64(root_id2)),
                ("selector", Json::str("#reader-import-file")),
            ]),
        )?;
        let node_id = node
            .get("result")
            .and_then(|r| r.get("nodeId"))
            .and_then(Json::as_i64)
            .unwrap_or(0);
        if node_id != 0 {
            ctx.select_import_file(node_id, exported, true)?;
            let _ = ctx.wait_until(
                "document.querySelector('.reader-status')?.textContent.includes('件インポートしました')",
                5.0,
            )?;
            let restored = ctx.evaluate(
                "(() => ({ settings: JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}'), history: localStorage.getItem('openrustbooks:history:sample.epub:1:1'), position: localStorage.getItem('openrustbooks:position:sample.epub:1:1') }))()",
            )?;
            let restored_settings_match = restored
                .get("settings")
                .and_then(|s| s.get("fontScale"))
                .and_then(Json::as_i64)
                == Some(2);
            let restored_settings_repr = restored
                .get("settings")
                .map(|s| s.py_repr())
                .unwrap_or_else(|| "None".to_string());
            ctx.check(
                "ラウンドトリップで表示設定が復元される",
                restored_settings_match,
                &format!("(settings={})", restored_settings_repr),
            );
            let history_ok = restored
                .get("history")
                .map(|h| !h.is_null() && h.py_str().contains("\"entries\""))
                .unwrap_or(false);
            ctx.check_simple("ラウンドトリップで履歴が復元される", history_ok);
            let position_ok = restored
                .get("position")
                .map(|p| !p.is_null())
                .unwrap_or(false);
            ctx.check_simple("ラウンドトリップで読書位置が復元される", position_ok);
        }
    }
    let _ = fs::remove_dir_all(&download_dir);

    // 下書きのエクスポート→インポートのラウンドトリップ。
    // エクスポート JSON に drafts が含まれること（1 MiB 超は除外）、
    // バックアップ関連キーを片付けた後で下書きが復元されること、改ざん JSON の
    // 1 MiB 超 drafts がインポート側でも拒否されることを 1 check で検証する。
    let draft_key = "openrustbooks:editor:e2e-export";
    let oversized_key = "openrustbooks:editor:e2e-oversized";
    let tampered_key = "openrustbooks:editor:e2e-tampered-valid";
    let draft_text = "E2E draft body for export/import";
    let tampered_text = "tampered valid draft";
    let tampered_path = ctx.temp_dir().join("draft-tampered.json");
    ctx.evaluate(&format!(
        "localStorage.setItem({}, {})",
        js_string(draft_key),
        js_string(draft_text)
    ))?;
    // 1 MiB 超の下書きはバックアップに含めない（ADR-0167 / ADR-0180）。
    ctx.evaluate(&format!(
        "localStorage.setItem({}, 'x'.repeat(1048577))",
        js_string(oversized_key)
    ))?;
    let draft_dl = ctx.temp_dir().join("draft-downloads");
    fs::create_dir_all(&draft_dl)
        .map_err(|e| format!("{} の作成に失敗しました: {}", draft_dl.display(), e))?;
    ctx.send(
        "Browser.setDownloadBehavior",
        Json::obj(vec![
            ("behavior", Json::str("allow")),
            ("downloadPath", Json::str(&draft_dl.to_string_lossy())),
            ("eventsEnabled", Json::from_bool(true)),
        ]),
    )?;
    ctx.evaluate("document.querySelector('#reader-export').click()")?;
    let mut draft_exported: Option<PathBuf> = None;
    let draft_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < draft_deadline {
        let candidates = c3_json_files(&draft_dl);
        if let Some(first) = candidates.first() {
            draft_exported = Some(first.clone());
            break;
        }
        sleep_secs(0.2);
    }
    let mut draft_roundtrip = false;
    if let Some(draft_exported_path) = draft_exported.as_ref() {
        let draft_text_file = fs::read_to_string(draft_exported_path).map_err(|e| {
            format!(
                "{} の読み込みに失敗しました: {}",
                draft_exported_path.display(),
                e
            )
        })?;
        let draft_payload = Json::parse(&draft_text_file).map_err(|e| {
            format!(
                "{} の JSON 解析に失敗しました: {}",
                draft_exported_path.display(),
                e
            )
        })?;
        let exported_drafts = draft_payload
            .get("drafts")
            .cloned()
            .unwrap_or_else(|| Json::obj(vec![]));
        // localStorage.clear() の代わりに、このラウンドトリップが対象とする
        // バックアップ関連キーだけを片付ける（後続テストの状態を汚さない）。
        ctx.evaluate(&format!(
            "localStorage.removeItem('openrustbooks:settings');localStorage.removeItem('openrustbooks:position:sample.epub:1:1');localStorage.removeItem('openrustbooks:history:sample.epub:1:1');localStorage.removeItem({});localStorage.removeItem({})",
            js_string(draft_key),
            js_string(oversized_key)
        ))?;
        let document = ctx.send(
            "DOM.getDocument",
            Json::obj(vec![("depth", Json::from_i64(-1))]),
        )?;
        let root_id3 = document
            .get("result")
            .and_then(|r| r.get("root"))
            .and_then(|r| r.get("nodeId"))
            .and_then(Json::as_i64)
            .unwrap_or(0);
        let node = ctx.send(
            "DOM.querySelector",
            Json::obj(vec![
                ("nodeId", Json::from_i64(root_id3)),
                ("selector", Json::str("#reader-import-file")),
            ]),
        )?;
        let node_id = node
            .get("result")
            .and_then(|r| r.get("nodeId"))
            .and_then(Json::as_i64)
            .unwrap_or(0);
        if node_id != 0 {
            ctx.select_import_file(node_id, draft_exported_path, true)?;
            let _ = ctx.wait_until(
                "document.querySelector('.reader-status')?.textContent.includes('件インポートしました')",
                5.0,
            )?;
            let restored_draft =
                ctx.evaluate(&format!("localStorage.getItem({})", js_string(draft_key)))?;
            let oversized_restored =
                ctx.evaluate(&format!("localStorage.getItem({})", js_string(oversized_key)))?;
            // 改ざん JSON を直接インポートし、import 側の 1 MiB ガードを確認する。
            // positions は空で settings/history は含めないため、下書きだけでも
            // 「データなし」エラーにならないことも同時に確認できる。
            let mut drafts = Json::obj(vec![]);
            if let Json::Obj(ref mut map) = drafts {
                map.insert(
                    oversized_key.to_string(),
                    Json::str(&"x".repeat(1048577)),
                );
                map.insert(tampered_key.to_string(), Json::str(tampered_text));
            }
            let tampered_payload = Json::obj(vec![
                ("version", Json::from_i64(1)),
                ("positions", Json::obj(vec![])),
                ("drafts", drafts),
            ]);
            fs::write(&tampered_path, tampered_payload.to_json()).map_err(|e| {
                format!("{} への書き込みに失敗しました: {}", tampered_path.display(), e)
            })?;
            ctx.select_import_file(node_id, &tampered_path, true)?;
            let tampered_valid_restored = ctx.wait_until(
                &format!(
                    "localStorage.getItem({}) === {}",
                    js_string(tampered_key),
                    js_string(tampered_text)
                ),
                5.0,
            )?;
            let tampered_oversized_restored =
                ctx.evaluate(&format!("localStorage.getItem({})", js_string(oversized_key)))?;
            let exported_draft_matches =
                exported_drafts.get(draft_key).and_then(Json::as_str) == Some(draft_text);
            let oversized_not_exported = exported_drafts.get(oversized_key).is_none();
            let restored_draft_matches = restored_draft.as_str() == Some(draft_text);
            let oversized_restored_ok = oversized_restored.is_null();
            let tampered_oversized_ok = tampered_oversized_restored.is_null();
            draft_roundtrip = exported_draft_matches
                && oversized_not_exported
                && restored_draft_matches
                && oversized_restored_ok
                && tampered_valid_restored
                && tampered_oversized_ok;
        }
    }
    ctx.check(
        "下書きがエクスポートされバックアップキー削除後にインポートで復元される",
        draft_roundtrip,
        &format!(
            "(exported={})",
            if draft_exported.is_some() {
                "True"
            } else {
                "False"
            }
        ),
    );
    // 自キーだけ片付ける（後続テストが同じ localStorage を使うため clear しない）。
    ctx.evaluate(&format!(
        "localStorage.removeItem({});localStorage.removeItem({});localStorage.removeItem({})",
        js_string(draft_key),
        js_string(oversized_key),
        js_string(tampered_key)
    ))?;
    let _ = fs::remove_dir_all(&draft_dl);
    let _ = fs::remove_file(&tampered_path);
    Ok(())
}
