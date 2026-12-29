fn c1_has_deleted_status(text: &str) -> bool {
    let prefix = "保存済みの読書位置を ";
    let suffix = " 件削除しました";
    let mut rest = text;
    while let Some(idx) = rest.find(prefix) {
        let after = &rest[idx + prefix.len()..];
        let digits = after.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0 && after[digits..].starts_with(suffix) {
            return true;
        }
        rest = &rest[idx + prefix.len()..];
    }
    false
}

fn c1_json_array_strings(value: &Json) -> Res<Vec<String>> {
    if !value.truthy() {
        return Ok(Vec::new());
    }
    let text = value.as_str().unwrap_or("");
    let parsed = Json::parse(text).map_err(|e| format!("JSON parse error: {}", e))?;
    match parsed.as_array() {
        Some(items) => Ok(items
            .iter()
            .filter_map(|item| item.as_str().map(|s| s.to_string()))
            .collect()),
        None => Ok(Vec::new()),
    }
}

fn checks_1(ctx: &mut Ctx) -> Res<Option<i32>> {
    let opt_repr = |value: &Option<Json>| match value {
        Some(v) => v.py_repr(),
        None => "None".to_string(),
    };

    // 前回の実行で残った保存値を消してから、ファイルをセットする。
    ctx.evaluate("localStorage.clear()")?;
    let opened_file = ctx.open_sample()?;
    ctx.check_simple("EPUB のファイル入力を操作できる", opened_file);

    let opened = ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    ctx.check_simple("EPUB を開いて第 1 章を表示する", opened);
    let back_disabled =
        ctx.evaluate("document.querySelector('#reader-back')?.disabled === true")?;
    ctx.check_simple(
        "保存された履歴が無いときは Back が disabled",
        back_disabled.truthy(),
    );
    if !opened {
        let status = ctx.evaluate("document.querySelector('.reader-status')?.textContent")?;
        println!("status: {}", status.py_str());
        ctx.dump_startup_diagnostics("EPUB 読込待ちタイムアウト");
        return Ok(Some(finish(&ctx.checker)));
    }

    // サニタイズ。
    let no_script = ctx.evaluate("document.querySelector('.reader-html script') === null")?;
    ctx.check_simple("script 要素が本文に残らない", no_script.truthy());
    let not_pwned = ctx.evaluate("window.__pwned === undefined")?;
    ctx.check_simple("script が実行されない", not_pwned.truthy());
    let not_pwned2 = ctx.evaluate("window.__pwned2 === undefined")?;
    ctx.check_simple("イベントハンドラが実行されない", not_pwned2.truthy());
    let js_href_removed =
        ctx.evaluate("document.querySelector('#bad-js')?.getAttribute('href') === null")?;
    ctx.check_simple(
        "javascript: リンクの href が除去される",
        js_href_removed.truthy(),
    );
    let external_href =
        ctx.evaluate("document.querySelector('#external-link')?.getAttribute('href')")?;
    ctx.check(
        "外部リンクの href が保持される",
        external_href.as_str() == Some("https://example.com"),
        &format!("(href={})", external_href.py_repr()),
    );
    let external_rel = ctx.evaluate(
        "document.querySelector('#external-link')?.getAttribute('rel') ?? ''",
    )?;
    let external_rel_str = external_rel.py_str();
    ctx.check(
        "外部リンクに noopener noreferrer が付く",
        external_rel_str.contains("noopener") && external_rel_str.contains("noreferrer"),
        &format!("(rel={})", external_rel.py_repr()),
    );
    let ext_img_removed =
        ctx.evaluate("document.querySelector('#ext-img')?.getAttribute('src') === null")?;
    ctx.check_simple(
        "外部画像の src が除去される",
        ext_img_removed.truthy(),
    );
    let blob_src = ctx.evaluate("document.querySelector('#pic')?.getAttribute('src') ?? ''")?;
    let blob_ok = blob_src
        .as_str()
        .map(|s| s.starts_with("blob:"))
        .unwrap_or(false);
    ctx.check(
        "相対画像が Blob URL になる",
        blob_ok,
        &format!("(src={})", blob_src.py_repr()),
    );
    let image_loaded = ctx.evaluate("document.querySelector('#pic')?.naturalWidth === 1")?;
    ctx.check_simple("Blob URL の画像が読み込まれる", image_loaded.truthy());
    // 自然寸法の予約（ADR-0136）。サンプル PNG は 1x1 なので両属性が "1"。
    // 属性は警告・縮小判定には使わず、既存の naturalWidth ロジックは不変。
    let pic_dims = ctx.evaluate(
        "(() => { const img = document.querySelector('#pic'); return [img?.getAttribute('width'), img?.getAttribute('height')]; })()",
    )?;
    ctx.check(
        "サンプル画像に自然寸法の width/height が付与される",
        json_equal(
            &pic_dims,
            &Json::arr(vec![Json::str("1"), Json::str("1")]),
        ),
        &format!("(dims={})", pic_dims.py_repr()),
    );

    // 目次と章タイトル。
    let chapter_options =
        ctx.evaluate("document.querySelectorAll('#reader-chapter-select option').length")?;
    ctx.equal("目次の項目数", &chapter_options, &Json::from_i64(2));
    let chapter_title =
        ctx.evaluate("document.querySelector('.reader-chapter-title')?.textContent")?;
    ctx.equal("章タイトルの表示", &chapter_title, &Json::str("Chapter One"));

    // 相対リンクで次の章へ移動する。
    ctx.evaluate("document.querySelector('#to-ch2').click()")?;
    let moved = ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    ctx.check_simple("相対リンクで第 2 章へ移動する", moved);
    let selected_chapter =
        ctx.evaluate("document.querySelector('#reader-chapter-select')?.value")?;
    ctx.equal("移動後の章選択", &selected_chapter, &Json::str("1"));
    let moved_title =
        ctx.evaluate("document.querySelector('.reader-chapter-title')?.textContent")?;
    ctx.equal("移動後の章タイトル", &moved_title, &Json::str("Chapter Two"));
    let pathname = ctx.evaluate("window.location.pathname")?;
    ctx.equal(
        "相対リンクのクリックでページ遷移しない",
        &pathname,
        &Json::str("/reader/e2e"),
    );

    // フラグメント付きの相対リンク。
    ctx.evaluate("document.querySelector('#back').click()")?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    ctx.evaluate("document.querySelector('#to-ch2-part').click()")?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Part two text.')",
    )?;
    let scrolled = ctx.wait_until(
        &format!("{} > 0", scroll_read_expr(READER_CONTENT, "0")),
        5.0,
    )?;
    let scroll_top = ctx.evaluate(&scroll_read_expr(READER_CONTENT, "0"))?;
    ctx.check(
        "フラグメント付きリンクで移動先へスクロールする",
        scrolled,
        &format!("(scrollTop={})", scroll_top.py_str()),
    );

    // 解決できない相対リンク。
    ctx.evaluate("document.querySelector('#back').click()")?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    ctx.evaluate("document.querySelector('#missing').click()")?;
    sleep_secs(0.3);
    let status_text = ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
    let status_str = status_text.as_str().unwrap_or("");
    ctx.check(
        "解決できないリンクは移動せず状態を表示する",
        status_str.contains("このリンクは開けません"),
        &format!("(status={})", status_text.py_repr()),
    );
    let still_first = ctx.evaluate(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    ctx.check_simple(
        "解決できないリンクでも章は変わらない",
        still_first.truthy(),
    );

    // 読書位置の保存と復元。
    let saved = ctx.saved_position()?;
    ctx.check_simple(
        "読書位置が localStorage に保存される",
        !saved.is_null(),
    );
    let saved_keys_ok = if !saved.is_null() {
        saved
            .as_object()
            .map(|map| {
                let mut keys: Vec<String> = map.keys().cloned().collect();
                keys.sort();
                keys.iter()
                    .map(|s| s.as_str())
                    .eq(["chapterIndex", "fragment", "savedAt", "scrollTop"]
                        .iter()
                        .copied())
            })
            .unwrap_or(false)
    } else {
        false
    };
    ctx.check(
        "保存する値は章・フラグメント・スクロール位置・保存時刻だけ",
        saved_keys_ok,
        &format!("(saved={})", saved.py_repr()),
    );

    ctx.evaluate("document.querySelector('#to-ch2').click()")?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    let saved = ctx.wait_saved(
        |position| position.get("chapterIndex").and_then(|v| v.as_i64()) == Some(1),
        5.0,
    )?;
    let saved_chapter = match &saved {
        Some(s) if s.truthy() => s.get("chapterIndex").cloned().unwrap_or(Json::Null),
        _ => Json::Null,
    };
    ctx.equal(
        "章の移動で位置が保存される",
        &saved_chapter,
        &Json::from_i64(1),
    );

    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    let restored = if reopened {
        ctx.wait_until_default(
            "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
        )?
    } else {
        false
    };
    ctx.check_simple("リロード後に移動した章が復元される", restored);
    let restored_selection =
        ctx.evaluate("document.querySelector('#reader-chapter-select')?.value")?;
    ctx.equal(
        "復元後の章選択",
        &restored_selection,
        &Json::str("1"),
    );

    ctx.evaluate("document.querySelector('#back').click()")?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    ctx.evaluate("document.querySelector('#to-ch2-part').click()")?;
    let saved = ctx.wait_saved(|position| position.get_str("fragment") == Some("part"), 5.0)?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Part two text.')",
    )?;
    let saved_fragment = match &saved {
        Some(s) if s.truthy() => s.get("fragment").cloned().unwrap_or(Json::Null),
        _ => Json::Null,
    };
    ctx.equal(
        "フラグメントも位置として保存される",
        &saved_fragment,
        &Json::str("part"),
    );
    // スクロールのデバウンス保存がフラグメントを消さない。
    sleep_secs(0.6);
    let stable = ctx.saved_position()?;
    let stable_fragment = if stable.truthy() {
        stable.get("fragment").cloned().unwrap_or(Json::Null)
    } else {
        Json::Null
    };
    ctx.equal(
        "スクロール保存後もフラグメントが残る",
        &stable_fragment,
        &Json::str("part"),
    );

    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    let restored_fragment = if reopened {
        ctx.wait_until_default(
            "document.querySelector('.reader-html')?.textContent.includes('Part two text.')",
        )?
    } else {
        false
    };
    let scrolled = ctx.wait_until(
        &format!("{} > 0", scroll_read_expr(READER_CONTENT, "0")),
        5.0,
    )?;
    ctx.check_simple("フラグメント付きの位置が復元される", restored_fragment);
    ctx.check_simple("復元時にフラグメントへスクロールする", scrolled);

    // 範囲外の保存値は先頭の章にフォールバックする。
    // 保存値は章の切り替えで上書きされるため、上書き後にページを再読み込みする。
    ctx.set_sample_position("{chapterIndex: 999, fragment: null}")?;
    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    let fallback = if reopened {
        ctx.wait_until_default(
            "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        )?
    } else {
        false
    };
    ctx.check_simple("範囲外の保存値では先頭の章になる", fallback);

    // 旧形式（`savedAt` なし）の保存値でも章が復元される。
    ctx.set_sample_position("{chapterIndex: 1, fragment: null}")?;
    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    let legacy_restored = if reopened {
        ctx.wait_until_default(
            "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
        )?
    } else {
        false
    };
    ctx.check_simple("savedAt の無い旧形式でも章が復元される", legacy_restored);

    // 目次の選択そのもので章を移動できる。
    ctx.select_chapter(1)?;
    let dropdown_moved = ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    ctx.check_simple("目次の選択で章を移動できる", dropdown_moved);
    ctx.select_chapter(0)?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;

    // 章内のスクロール位置の保存と復元。
    ctx.evaluate("document.querySelector('#to-ch2').click()")?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    // 描画後のスクロール適用（先頭へ戻す）が終わるのを待ってからスクロールする。
    sleep_secs(0.3);
    ctx.evaluate(&scroll_set_expr("400", READER_CONTENT))?;
    let saved = ctx.wait_saved(|position| position.get_f64("scrollTop", 0.0) > 0.0, 5.0)?;
    let scroll_saved = match &saved {
        Some(s) => s.get_f64("scrollTop", 0.0) > 0.0,
        None => false,
    };
    ctx.check(
        "スクロール位置が保存される",
        scroll_saved,
        &format!("(saved={})", opt_repr(&saved)),
    );

    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    let restored_scroll = if reopened {
        ctx.wait_until(
            &format!("{} > 300", scroll_read_expr(READER_CONTENT, "0")),
            5.0,
        )?
    } else {
        false
    };
    ctx.check_simple("リロード後にスクロール位置が復元される", restored_scroll);
    let restored_top = ctx.evaluate(&scroll_read_expr(READER_CONTENT, "0"))?;
    let expected_top = match &saved {
        Some(s) if s.truthy() => s.get_f64("scrollTop", 0.0),
        _ => 0.0,
    };
    let restored_top_f = restored_top.as_f64().unwrap_or(0.0);
    ctx.check(
        "復元後のスクロール位置が保存値と一致する",
        (restored_top_f - expected_top).abs() <= 2.0,
        &format!(
            "(restored={}, saved={})",
            format_float(restored_top_f),
            format_float(expected_top)
        ),
    );

    // 章を切り替えると先頭に戻る。
    ctx.evaluate("document.querySelector('#back').click()")?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    sleep_secs(0.3);
    let saved = ctx.saved_position()?;
    let saved_scroll = if saved.truthy() {
        saved.get("scrollTop").cloned().unwrap_or(Json::Null)
    } else {
        Json::Null
    };
    ctx.equal(
        "章の切り替えで保存値が先頭になる",
        &saved_scroll,
        &Json::from_i64(0),
    );
    sleep_secs(1.0);
    let scroll_after_switch = ctx.evaluate(&scroll_read_expr(READER_CONTENT, "-1"))?;
    ctx.check_simple(
        "章の切り替えでスクロール位置が先頭になる",
        json_equal(&scroll_after_switch, &Json::from_i64(0)),
    );

    // scrollTop の無い旧形式の保存値でも章は復元される。
    ctx.set_sample_position("{chapterIndex: 1, fragment: null}")?;
    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    let legacy = if reopened {
        ctx.wait_until_default(
            "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
        )?
    } else {
        false
    };
    ctx.check_simple("旧形式の保存値でも章が復元される", legacy);

    // 復元直後の描画後スクロールが終わるのを待ってから操作する。
    sleep_secs(0.3);

    // 移動履歴（戻る・進む）。
    // 履歴が無い状態は最初のオープンで確認済み。ここでは機能を確認する。
    ctx.select_chapter(1)?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    sleep_secs(0.3);

    ctx.evaluate(&scroll_set_expr("150", READER_CONTENT))?;
    sleep_secs(0.3);
    ctx.evaluate("document.querySelector('#back').click()")?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    sleep_secs(0.2);
    let back_enabled =
        ctx.evaluate("document.querySelector('#reader-back')?.disabled === false")?;
    ctx.check_simple("章を移動すると Back が有効になる", back_enabled.truthy());

    ctx.evaluate("document.querySelector('#reader-back').click()")?;
    let restored_chapter = ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    ctx.check_simple("Back で前の章へ戻る", restored_chapter);
    let back_selection =
        ctx.evaluate("document.querySelector('#reader-chapter-select')?.value")?;
    ctx.equal("Back で戻った章の選択", &back_selection, &Json::str("1"));
    let back_scrolled = ctx.wait_until(
        &format!("{} > 100", scroll_read_expr(READER_CONTENT, "0")),
        5.0,
    )?;
    ctx.check_simple("Back でスクロール位置が復元される", back_scrolled);
    let forward_enabled =
        ctx.evaluate("document.querySelector('#reader-forward')?.disabled === false")?;
    ctx.check_simple(
        "Back 後は Forward が有効になる",
        forward_enabled.truthy(),
    );

    ctx.evaluate("document.querySelector('#reader-forward').click()")?;
    let forward_chapter = ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    ctx.check_simple("Forward で元の章へ進む", forward_chapter);

    // 戻った後に新しい移動をすると Forward は捨てられる。
    ctx.evaluate("document.querySelector('#to-ch2').click()")?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    sleep_secs(0.2);
    let forward_disabled =
        ctx.evaluate("document.querySelector('#reader-forward')?.disabled === true")?;
    ctx.check_simple(
        "新しい移動で Forward が disabled になる",
        forward_disabled.truthy(),
    );

    // 本を開き直すと履歴が復元される。
    let reopened = ctx.open_sample()?;
    let restored = if reopened {
        ctx.wait_until_default(
            "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
        )?
    } else {
        false
    };
    ctx.check_simple("開き直すと章が復元される", restored);
    let back_enabled_reopened = if reopened {
        ctx.evaluate("document.querySelector('#reader-back')?.disabled === false")?
            .truthy()
    } else {
        false
    };
    ctx.check_simple("開き直すと Back が有効になる", back_enabled_reopened);
    // 復元した履歴で Back が動く。
    ctx.evaluate("document.querySelector('#reader-back').click()")?;
    let back_after_reload = ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        3.0,
    )?;
    ctx.check_simple("復元した履歴で Back が動く", back_after_reload);

    // 画像のレイアウトずれ補正。
    // 画像の後ろにある #part の位置を基準に確かめる。
    ctx.set_sample_position("{chapterIndex: 1, fragment: null, scrollTop: 0}")?;
    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    let _ = reopened;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Part two text.')",
    )?;
    sleep_secs(0.8);
    let tall_loaded = ctx.evaluate("document.querySelector('#tall')?.naturalHeight === 4000")?;
    ctx.check_simple("縦長画像が読み込まれる", tall_loaded.truthy());

    // CLS の直接計測（ADR-0149 の残項目）。observer は Page.reload で作り直された
    // 文書内で動いており、ここまでに加算されたのは本を開いて画像が落ち着くまでの
    // 数秒だけ。observer コールバックのフラッシュを 1 フレーム分だけ待つ。
    sleep_secs(0.1);
    let cls = ctx.evaluate("typeof window.__orbCls === 'number' ? window.__orbCls : null")?;
    let cls_entries =
        ctx.evaluate("typeof window.__orbClsEntries === 'number' ? window.__orbClsEntries : null")?;
    // observer が登録済みで例外も出ていないことを明示的に確認する（0 件を誤って
    // 合格させない）。陽性対照のシフト注入は E2E 本体には行わない。
    let cls_ready = ctx.evaluate("window.__orbClsReady === true")?;
    let cls_error = ctx.evaluate("window.__orbClsError ?? null")?;
    let cls_ok = tall_loaded.truthy()
        && cls_ready.as_bool() == Some(true)
        && cls_error.is_null()
        && cls.as_f64().is_some()
        && cls_entries.as_i64().is_some()
        && cls.as_f64().map(|v| v <= CLS_THRESHOLD).unwrap_or(false);
    ctx.check(
        "画像読み込み後の CLS が閾値以下に収まる",
        cls_ok,
        &format!(
            "(cls={}, entries={}, ready={}, error={}, threshold={})",
            cls.py_repr(),
            cls_entries.py_repr(),
            cls_ready.py_str(),
            cls_error.py_repr(),
            CLS_THRESHOLD
        ),
    );

    // 画像より後ろの見出しへスクロールし、その位置を保存する。
    let scroll_to_part = scroll_set_expr(
        &scroll_offset_expr("document.querySelector('#part')", READER_CONTENT),
        READER_CONTENT,
    );
    ctx.evaluate(&scroll_to_part)?;
    let before = ctx.wait_saved(|position| position.get_f64("scrollTop", 0.0) > 0.0, 5.0)?;
    ctx.check_simple(
        "画像を含む章でもスクロール位置が保存される",
        before.is_some(),
    );
    let marker_js = format!(
        "(() => {{ const content = document.querySelector('.reader-content'); const part = document.querySelector('#part'); return {}; }})()",
        scroll_delta_expr("part", "content")
    );
    let marker_before = ctx.evaluate(&marker_js)?;
    let saved_top = match &before {
        Some(b) if b.truthy() => b.get_f64("scrollTop", 0.0),
        _ => 0.0,
    };

    ctx.reload_reader()?;
    // 復元時の最初のスクロールが、画像の読み込み完了後に行われるかを記録する。
    let axis_expr = scroll_axis_expr("target");
    let scroll_order_js = r#"(() => { window.__scrollOrder = {attempts: []}; document.addEventListener('scroll', (event) => { const target = event.target; const axis = __AXIS__; const scrollValue = target ? target[axis] : undefined; if (scrollValue === undefined) return; if (window.__scrollOrder.attempts.length > 20) return; const image = document.querySelector('#tall'); window.__scrollOrder.attempts.push({top: scrollValue, complete: image ? image.complete : null, t: performance.now()}); }, true); const mark = () => { const image = document.querySelector('#tall'); if (image && !image.dataset.orderMarked) { image.dataset.orderMarked = '1'; const loaded = () => { window.__scrollOrder.loaded = performance.now(); }; if (image.complete) loaded(); else image.addEventListener('load', loaded, {once: true}); } }; window.__scrollOrderTimer = setInterval(mark, 5); })()"#;
    let scroll_order_js = scroll_order_js.replace("__AXIS__", &axis_expr);
    ctx.evaluate(&scroll_order_js)?;
    let reopened = ctx.open_sample()?;
    let _ = reopened;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Part two text.')",
    )?;
    // 画像の読み込みが終わるまで待ってから位置を比べる。
    ctx.wait_until(
        "document.querySelector('#tall')?.naturalHeight === 4000",
        10.0,
    )?;
    sleep_secs(0.8);
    let order = ctx.evaluate("window.__scrollOrder")?;
    let raw_attempts: Vec<Json> = match order.get("attempts").and_then(|v| v.as_array()) {
        Some(items) => items.to_vec(),
        None => Vec::new(),
    };
    // DOM 更新直後にブラウザが行うスクロール調整は位置適用ではない。
    // 保存位置へ適用されたスクロールだけを評価する（検証は弱めない）。
    let attempts: Vec<Json> = raw_attempts
        .into_iter()
        .filter(|entry| {
            let top = entry.get_f64("top", 0.0);
            top > 0.0 && (top - saved_top).abs() <= 50.0
        })
        .collect();
    let all_complete = !attempts.is_empty()
        && attempts
            .iter()
            .all(|entry| entry.get("complete").and_then(|v| v.as_bool()) == Some(true));
    ctx.check(
        "位置の適用は画像の読み込み完了を待つ",
        all_complete,
        &format!(
            "(attempts={}, saved_top={})",
            Json::arr(attempts.clone()).py_repr(),
            format_float(saved_top)
        ),
    );
    let marker_after = ctx.evaluate(&marker_js)?;
    let restored_top_image = ctx.evaluate(&scroll_read_expr(READER_CONTENT, "0"))?;
    let marker_before_f = marker_before.as_f64().unwrap_or(0.0);
    let marker_after_f = marker_after.as_f64().unwrap_or(0.0);
    ctx.check(
        "画像読み込み後も復元位置が同じ内容を指す",
        (marker_after_f - marker_before_f).abs() <= 30.0,
        &format!(
            "(before={}, after={}, saved={}, restored={})",
            marker_before.py_str(),
            marker_after.py_str(),
            format_float(saved_top),
            restored_top_image.py_str()
        ),
    );
    let restored_image_top_f = restored_top_image.as_f64().unwrap_or(0.0);
    ctx.check(
        "画像を含む章でもスクロール位置が復元される",
        (restored_image_top_f - saved_top).abs() <= 30.0,
        &format!(
            "(saved={}, restored={})",
            format_float(saved_top),
            restored_top_image.py_str()
        ),
    );

    // 表示設定。
    let default_font =
        ctx.evaluate("getComputedStyle(document.querySelector('.reader-html')).fontSize")?;
    ctx.equal("既定の文字サイズ", &default_font, &Json::str("18px"));

    ctx.evaluate("document.querySelector('#reader-font-larger').click()")?;
    let enlarged = ctx.wait_until_default(
        "getComputedStyle(document.querySelector('.reader-html')).fontSize === '20px'",
    )?;
    ctx.check_simple("A+ で文字サイズが上がる", enlarged);
    let settings =
        ctx.evaluate("JSON.parse(localStorage.getItem('openrustbooks:settings') ?? 'null')")?;
    let font_scale = if settings.truthy() {
        settings.get("fontScale").cloned().unwrap_or(Json::Null)
    } else {
        Json::Null
    };
    ctx.equal("文字サイズが保存される", &font_scale, &Json::from_i64(2));

    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    let _ = reopened;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    let persisted_font =
        ctx.evaluate("getComputedStyle(document.querySelector('.reader-html')).fontSize")?;
    ctx.equal(
        "リロード後も文字サイズが維持される",
        &persisted_font,
        &Json::str("20px"),
    );

    ctx.evaluate("document.querySelector('#reader-line-spacing').click()")?;
    let line_spacing = ctx.wait_until_default(
        "parseFloat(getComputedStyle(document.querySelector('.reader-html')).lineHeight) > 40",
    )?;
    ctx.check_simple("行間ボタンで行間が変わる", line_spacing);
    let settings =
        ctx.evaluate("JSON.parse(localStorage.getItem('openrustbooks:settings') ?? 'null')")?;
    let line_height = if settings.truthy() {
        settings.get("lineHeight").cloned().unwrap_or(Json::Null)
    } else {
        Json::Null
    };
    ctx.equal("行間が保存される", &line_height, &Json::from_i64(2));

    ctx.evaluate("document.querySelector('#reader-theme').click()")?;
    let dark = ctx.wait_until_default(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark') === true",
    )?;
    ctx.check_simple("ダーク表示に切り替わる", dark);
    let settings =
        ctx.evaluate("JSON.parse(localStorage.getItem('openrustbooks:settings') ?? 'null')")?;
    let dark_saved = if settings.truthy() {
        settings.get("dark").cloned().unwrap_or(Json::Null)
    } else {
        Json::Null
    };
    ctx.equal(
        "ダーク表示が保存される",
        &dark_saved,
        &Json::from_bool(true),
    );

    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    let _ = reopened;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    let persisted_dark = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark') === true",
    )?;
    ctx.check_simple("リロード後もダーク表示が維持される", persisted_dark.truthy());

    // 読書データの削除。
    // Clear data は window.confirm で確認するため、テスト中は true に固定する。
    // オーバーライドは後続チェックへ影響しないよう try/finally で必ず戻す。
    let position_keys = ctx.evaluate(
        "Object.keys(localStorage).filter((key) => key.startsWith('openrustbooks:position:')).length",
    )?;
    ctx.check_simple(
        "削除前に読書位置が保存されている",
        position_keys.as_f64().map(|v| v > 0.0).unwrap_or(false),
    );
    ctx.evaluate("window.__orbOriginalConfirm = window.confirm; window.confirm = () => true;")?;
    let result: Res<()> = (|| {
        let removed_keys = ctx.evaluate(
            "(() => { document.querySelector('#reader-clear-data').click(); return Object.keys(localStorage).filter((key) => key.startsWith('openrustbooks:position:')).length; })()",
        )?;
        ctx.equal(
            "Clear data で読書位置が削除される",
            &removed_keys,
            &Json::from_i64(0),
        );
        let settings_kept = ctx.evaluate("localStorage.getItem('openrustbooks:settings') !== null")?;
        ctx.check_simple("Clear data で表示設定は残る", settings_kept.truthy());
        let status_text = ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
        let status_str = status_text.as_str().unwrap_or("");
        ctx.check(
            "削除後に状態メッセージが出る",
            c1_has_deleted_status(status_str),
            &format!("(status={})", status_text.py_repr()),
        );
        Ok(())
    })();
    let cleanup = ctx.evaluate(
        "window.confirm = window.__orbOriginalConfirm; delete window.__orbOriginalConfirm;",
    );
    cleanup?;
    result?;

    // confirm=false ならキャンセル扱いで、削除も status 変更も保存失敗通知も出さない。
    // try/finally で confirm・console.error・挿入した位置キーを必ず元へ戻す。
    let cancel_key_js = js_string("openrustbooks:position:e2e-clear-cancel");
    let status_before_cancel =
        ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
    let result: Res<()> = (|| {
        let setup_js = format!(
            "(() => {{ window.__orbOriginalConfirm = window.confirm; window.confirm = () => false; window.__orbCancelOriginalConsoleError = console.error; window.__orbCancelErrors = []; console.error = function (...args) {{ window.__orbCancelErrors.push(args.map(String).join(' ')); return window.__orbCancelOriginalConsoleError.apply(console, args); }}; localStorage.setItem({}, '{{}}'); return true; }})()",
            cancel_key_js
        );
        ctx.evaluate(&setup_js)?;
        ctx.evaluate("document.querySelector('#reader-clear-data').click()")?;
        let cancel_key_left = ctx.evaluate(&format!(
            "localStorage.getItem({}) !== null",
            cancel_key_js
        ))?;
        let status_after_cancel =
            ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
        let cancel_error_logs =
            ctx.evaluate("JSON.stringify(window.__orbCancelErrors ?? [])")?;
        let cancel_errors = c1_json_array_strings(&cancel_error_logs)?;
        let cancel_failure_logs: Vec<String> = cancel_errors
            .into_iter()
            .filter(|line| line.contains("保存に失敗しました") || line.contains("全消去"))
            .collect();
        ctx.check(
            "confirm=false では削除も status 変更も保存失敗通知も出ない",
            cancel_key_left.truthy()
                && json_equal(&status_after_cancel, &status_before_cancel)
                && cancel_failure_logs.is_empty(),
            &format!(
                "(key_exists={}, before={}, after={}, failure_logs={})",
                cancel_key_left.py_str(),
                status_before_cancel.py_repr(),
                status_after_cancel.py_repr(),
                python_list_repr(&cancel_failure_logs)
            ),
        );
        Ok(())
    })();
    let cancel_cleanup_js = format!(
        "(() => {{ window.confirm = window.__orbOriginalConfirm; delete window.__orbOriginalConfirm; if (window.__orbCancelOriginalConsoleError) {{ console.error = window.__orbCancelOriginalConsoleError; delete window.__orbCancelOriginalConsoleError; }} delete window.__orbCancelErrors; localStorage.removeItem({}); return true; }})()",
        cancel_key_js
    );
    let cleanup = ctx.evaluate(&cancel_cleanup_js);
    cleanup?;
    result?;

    // removeItem を一時的に失敗させ、全消去の失敗が status と console.error の
    // 固定分類文言へ出ることを確認する。失敗が複数件でも通知は 1 回だけ。
    // confirm / removeItem / console.error のオーバーライドは後続チェックへ影響しないよう
    // try/finally で必ず戻す。
    ctx.evaluate(
        "localStorage.setItem('openrustbooks:position:e2e-clear-failure-1', '{}');localStorage.setItem('openrustbooks:position:e2e-clear-failure-2', '{}');",
    )?;
    let result: Res<()> = (|| {
        let setup_js = r#"(() => {
          window.__orbOriginalConfirm = window.confirm;
          window.confirm = () => true;
          window.__orbOriginalRemoveItem = Storage.prototype.removeItem;
          window.__orbOriginalConsoleError = console.error;
          window.__orbClearFailures = [];
          Storage.prototype.removeItem = function () {
            throw new Error('QuotaExceededError (E2E clear)');
          };
          console.error = function (...args) {
            window.__orbClearFailures.push(args.map(String).join(' '));
            return window.__orbOriginalConsoleError.apply(console, args);
          };
          return true;
        })()"#;
        ctx.evaluate(setup_js)?;
        ctx.evaluate("document.querySelector('#reader-clear-data').click()")?;
        let clear_fail_shown = ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('保存に失敗しました')",
            5.0,
        )?;
        let clear_fail_status =
            ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
        let clear_fail_logs = ctx.evaluate("JSON.stringify(window.__orbClearFailures ?? [])")?;
        let clear_fail_console = c1_json_array_strings(&clear_fail_logs)?;
        let clear_error_count = ctx.evaluate(
            "window.__orbClearFailures.filter((line) => line.includes('全消去')).length",
        )?;
        let clear_fail_status_str = clear_fail_status.as_str().unwrap_or("");
        ctx.check(
            "全消去の保存失敗時に status と console へ通知する",
            clear_fail_shown
                && clear_fail_status_str.contains("ブラウザの設定または空き容量")
                && !clear_fail_status_str.contains("件削除しました")
                && json_equal(&clear_error_count, &Json::from_i64(1))
                && clear_fail_console
                    .iter()
                    .any(|line| line.contains("全消去 の保存に失敗しました")),
            &format!(
                "(status={}, console={}, count={})",
                clear_fail_status.py_repr(),
                python_list_repr(&clear_fail_console),
                clear_error_count.py_str()
            ),
        );
        Ok(())
    })();
    let failure_cleanup_js = r#"(() => {
          if (window.__orbOriginalConfirm) {
            window.confirm = window.__orbOriginalConfirm;
            delete window.__orbOriginalConfirm;
          }
          if (window.__orbOriginalRemoveItem) {
            Storage.prototype.removeItem = window.__orbOriginalRemoveItem;
            delete window.__orbOriginalRemoveItem;
          }
          if (window.__orbOriginalConsoleError) {
            console.error = window.__orbOriginalConsoleError;
            delete window.__orbOriginalConsoleError;
          }
          delete window.__orbClearFailures;
          localStorage.removeItem('openrustbooks:position:e2e-clear-failure-1');
          localStorage.removeItem('openrustbooks:position:e2e-clear-failure-2');
          return true;
        })()"#;
    let cleanup = ctx.evaluate(failure_cleanup_js);
    cleanup?;
    result?;

    // ARIA 属性。
    let a_minus = ctx.evaluate(
        "document.querySelector('#reader-font-smaller')?.getAttribute('aria-label') === 'Smaller text' && document.querySelector('#reader-font-smaller')?.getAttribute('aria-keyshortcuts') === '-'",
    )?;
    ctx.check_simple(
        "A- ボタンに aria-label と aria-keyshortcuts が付く",
        a_minus.truthy(),
    );
    let a_plus = ctx.evaluate(
        "document.querySelector('#reader-font-larger')?.getAttribute('aria-keyshortcuts') === '+'",
    )?;
    ctx.check_simple("A+ ボタンに aria-keyshortcuts が付く", a_plus.truthy());
    let content_role = ctx.evaluate(
        "document.querySelector('.reader-content')?.getAttribute('role') === 'region' && document.querySelector('.reader-content')?.getAttribute('tabindex') === '0'",
    )?;
    ctx.check_simple("本文領域に role・tabindex が付く", content_role.truthy());
    let aria_live =
        ctx.evaluate("document.querySelector('.reader-status')?.getAttribute('aria-live') === 'polite'")?;
    ctx.check_simple("状態メッセージに aria-live が付く", aria_live.truthy());
    let chapter_aria = ctx.evaluate(
        "document.querySelector('#reader-chapter-select')?.getAttribute('aria-label') === 'Chapter'",
    )?;
    ctx.check_simple("章選択に aria-label が付く", chapter_aria.truthy());

    Ok(None)
}
