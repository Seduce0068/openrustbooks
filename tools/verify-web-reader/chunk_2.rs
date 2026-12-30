fn c2_query_node_id(ctx: &mut Ctx, selector: &str) -> Res<i64> {
    let document = ctx.send(
        "DOM.getDocument",
        Json::obj(vec![("depth", Json::from_i64(-1))]),
    )?;
    let root_id = document
        .get("result")
        .and_then(|r| r.get("root"))
        .and_then(|r| r.get("nodeId"))
        .and_then(Json::as_i64)
        .ok_or_else(|| "DOM.getDocument の root.nodeId を取得できません".to_string())?;
    let node = ctx.send(
        "DOM.querySelector",
        Json::obj(vec![
            ("nodeId", Json::from_i64(root_id)),
            ("selector", Json::str(selector)),
        ]),
    )?;
    Ok(node
        .get("result")
        .and_then(|r| r.get("nodeId"))
        .and_then(Json::as_i64)
        .unwrap_or(0))
}

fn c2_split_digits(s: &str) -> Option<(&str, &str)> {
    let end = s
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(s.len());
    if end == 0 {
        None
    } else {
        Some((&s[..end], &s[end..]))
    }
}

fn c2_match_import_status(s: &str) -> bool {
    let marker = "読書位置を ";
    let Some(pos) = s.find(marker) else {
        return false;
    };
    let after = &s[pos + marker.len()..];
    let Some((_, rest)) = c2_split_digits(after) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(" 件、履歴を ") else {
        return false;
    };
    let Some((_, rest)) = c2_split_digits(rest) else {
        return false;
    };
    rest.starts_with(" 件インポートしました")
}

fn c2_match_prune_status(s: &str) -> Option<(String, String)> {
    let marker = "空き容量を確保するため古い読書位置を ";
    let pos = s.find(marker)?;
    let after = &s[pos + marker.len()..];
    let (d1, rest) = c2_split_digits(after)?;
    let rest = rest.strip_prefix(" 件削除しました（残り ")?;
    let (d2, rest) = c2_split_digits(rest)?;
    if rest.starts_with(" 件）。バックアップはエクスポートから保存できます。") {
        Some((d1.to_string(), d2.to_string()))
    } else {
        None
    }
}

fn c2_match_missing_page(s: &str) -> bool {
    let marker = "ページ ";
    let Some(pos) = s.find(marker) else {
        return false;
    };
    let after = &s[pos + marker.len()..];
    let Some((_, rest)) = c2_split_digits(after) else {
        return false;
    };
    rest.starts_with(" が見つかりません")
}

fn checks_2(ctx: &mut Ctx) -> Res<()> {
    let ch1_visible =
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')";
    let ch2_visible =
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')";
    let remove_fake_positions_js = "Object.keys(localStorage) .filter((k) => k.startsWith('openrustbooks:position:fake-')) .forEach((k) => localStorage.removeItem(k))";

    ctx.select_chapter(0)?;
    ctx.wait_until_default(ch1_visible)?;
    key_plain(ctx, "]")?;
    let moved_next = ctx.wait_until_default(ch2_visible)?;
    ctx.check_simple("] で次の章へ進む", moved_next);
    key_plain(ctx, "[")?;
    let moved_prev = ctx.wait_until_default(ch1_visible)?;
    ctx.check_simple("[ で前の章へ戻る", moved_prev);

    key_plain(ctx, "+")?;
    let font_after_plus =
        ctx.evaluate("getComputedStyle(document.querySelector('.reader-html')).fontSize")?;
    let font_ok = matches!(
        font_after_plus.as_str(),
        Some("20px") | Some("22.5px") | Some("24px") | Some("27px") | Some("31.5px")
    );
    ctx.check_simple("+ で文字サイズが上がる", font_ok);
    key_plain(ctx, "-")?;
    sleep_secs(0.2);

    // ダーク表示を一度オフにしてから d でオンになることを確認する。
    if ctx
        .evaluate(
            "document.querySelector('.reader-container')?.classList.contains('reader-dark')",
        )?
        .truthy()
    {
        key_plain(ctx, "d")?;
        ctx.wait_until(
            "document.querySelector('.reader-container')?.classList.contains('reader-dark') === false",
            2.0,
        )?;
    }
    let before_dark = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark')",
    )?;
    key_plain(ctx, "d")?;
    let before_dark_literal = match &before_dark {
        Json::Bool(true) => "true".to_string(),
        Json::Bool(false) => "false".to_string(),
        Json::Null => "none".to_string(),
        other => other.py_str().to_lowercase(),
    };
    let dark_toggle_expr = format!(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark') !== {}",
        before_dark_literal
    );
    let dark_after_d = ctx.wait_until(&dark_toggle_expr, 2.0)?;
    ctx.check_simple("d でダーク表示が切り替わる", dark_after_d);
    key_plain(ctx, "d")?;
    let restore_literal = if before_dark.truthy() { "true" } else { "false" };
    let restore_expr = format!(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark') === {}",
        restore_literal
    );
    ctx.wait_until(&restore_expr, 2.0)?;

    ctx.evaluate("document.querySelector('.reader-chapter-select').focus()")?;
    let before_dark = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark')",
    )?;
    key_plain(ctx, "d")?;
    sleep_secs(0.2);
    let after_dark = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark')",
    )?;
    ctx.check_simple("select にフォーカス中は d が効かない", before_dark == after_dark);

    ctx.evaluate("document.querySelector('.reader-content').focus()")?;
    let before_font =
        ctx.evaluate("getComputedStyle(document.querySelector('.reader-html')).fontSize")?;
    key(ctx, "+", false, true)?;
    sleep_secs(0.2);
    let after_font =
        ctx.evaluate("getComputedStyle(document.querySelector('.reader-html')).fontSize")?;
    ctx.check_simple("Ctrl 併用ではキー操作が起きない", before_font == after_font);

    ctx.select_chapter(0)?;
    ctx.wait_until_default(ch1_visible)?;
    sleep_secs(0.3);
    ctx.select_chapter(1)?;
    ctx.wait_until_default(ch2_visible)?;
    sleep_secs(0.3);
    key(ctx, "ArrowLeft", true, false)?;
    let back_moved = ctx.wait_until(ch1_visible, 3.0)?;
    ctx.check_simple("Alt+ArrowLeft で戻る", back_moved);
    key(ctx, "ArrowRight", true, false)?;
    let forward_moved = ctx.wait_until(ch2_visible, 3.0)?;
    ctx.check_simple("Alt+ArrowRight で進む", forward_moved);

    // アプリ全体のテーマ。
    if ctx
        .evaluate("document.documentElement.classList.contains('dark')")?
        .truthy()
    {
        ctx.evaluate("document.querySelector('#reader-theme').click()")?;
        ctx.wait_until(
            "document.documentElement.classList.contains('dark') === false",
            3.0,
        )?;
    }
    ctx.evaluate("document.querySelector('#reader-theme').click()")?;
    let html_dark = ctx.wait_until(
        "document.documentElement.classList.contains('dark') === true",
        3.0,
    )?;
    ctx.check_simple("Dark で <html> に dark クラスが付く", html_dark);
    let toolbar_bg_json = ctx
        .evaluate("getComputedStyle(document.querySelector('.reader-toolbar')).backgroundColor")?;
    let toolbar_bg = toolbar_bg_json.as_str().unwrap_or("");
    let toolbar_ok = toolbar_bg.contains("15, 23, 42")
        || toolbar_bg.contains("rgb(15, 23, 42)")
        || toolbar_bg.to_lowercase().contains("1e293b")
        || toolbar_bg.contains("30, 41, 59");
    ctx.check(
        "ダーク時にツールバーの背景がダークになる",
        toolbar_ok,
        &format!("(bg={})", toolbar_bg_json.py_repr()),
    );

    ctx.reload_reader()?;
    let _ = ctx.open_sample()?;
    ctx.wait_until_default(ch2_visible)?;
    let persisted_dark =
        ctx.evaluate("document.documentElement.classList.contains('dark')")?;
    ctx.check_simple("リロード後も dark クラスが維持される", persisted_dark.truthy());

    ctx.evaluate("document.querySelector('#reader-theme').click()")?;
    ctx.wait_until(
        "document.documentElement.classList.contains('dark') === false",
        3.0,
    )?;
    let html_light = ctx.evaluate("!document.documentElement.classList.contains('dark')")?;
    ctx.check_simple("Light で dark クラスが外れる", html_light.truthy());

    ctx.select_chapter(0)?;
    ctx.wait_until_default(ch1_visible)?;
    swipe(ctx, -60, 0, 1)?;
    let swiped_next = ctx.wait_until(ch2_visible, 3.0)?;
    ctx.check_simple("左スワイプで次の章へ進む", swiped_next);

    swipe(ctx, 60, 0, 1)?;
    let swiped_prev = ctx.wait_until(ch1_visible, 3.0)?;
    ctx.check_simple("右スワイプで前の章へ戻る", swiped_prev);

    ctx.select_chapter(0)?;
    ctx.wait_until_default(ch1_visible)?;
    let baseline = ctx
        .evaluate("window.__orbSwipeDone ?? 0")?
        .as_i64()
        .unwrap_or(0);
    swipe(ctx, -60, 80, 1)?;
    let vertical_ignored =
        ctx.wait_swipe_ignored("Hello from chapter one.", baseline, 0.3, 3.0)?;
    ctx.check_simple("縦移動が大きいスワイプでは章が変わらない", vertical_ignored);

    let baseline = ctx
        .evaluate("window.__orbSwipeDone ?? 0")?
        .as_i64()
        .unwrap_or(0);
    swipe(ctx, -60, 0, 2)?;
    let multi_ignored =
        ctx.wait_swipe_ignored("Hello from chapter one.", baseline, 0.3, 3.0)?;
    ctx.check_simple("マルチタッチでは章が変わらない", multi_ignored);

    // 読書位置の保存時刻と掃除。
    ctx.open_sample()?;
    ctx.wait_until_default(ch2_visible)?;
    let saved = ctx.wait_saved(
        |position| {
            position
                .get("savedAt")
                .and_then(Json::as_f64)
                .unwrap_or(0.0)
                > 0.0
        },
        5.0,
    )?;
    let now_ms = ctx.evaluate("Date.now()")?;
    let saved_at = saved
        .as_ref()
        .and_then(|s| s.get("savedAt"))
        .and_then(Json::as_f64)
        .unwrap_or(0.0);
    let now_value = now_ms.as_f64().unwrap_or(0.0);
    let saved_time_ok = saved.is_some() && (saved_at - now_value).abs() < 120000.0;
    let saved_repr = saved
        .as_ref()
        .map(|s| s.py_repr())
        .unwrap_or_else(|| "None".to_string());
    ctx.check(
        "保存値に保存時刻が入る",
        saved_time_ok,
        &format!("(saved={}, now={})", saved_repr, now_ms.py_str()),
    );

    sleep_secs(1.0);
    ctx.evaluate(
        "Object.keys(localStorage) .filter((k) => k.startsWith('openrustbooks:position:')) .forEach((k) => localStorage.removeItem(k))",
    )?;
    ctx.select_chapter(1)?;
    ctx.wait_until_default(ch2_visible)?;
    sleep_secs(1.0);

    ctx.evaluate(
        r#"(() => {
  const now = Date.now();
  for (let i = 0; i < 45; i += 1) {
    localStorage.setItem('openrustbooks:position:fake-' + i,
     JSON.stringify({chapterIndex: 0, fragment: null, scrollTop: 0, savedAt: now - i * 60000}));
  }
})()"#,
    )?;
    let injected = ctx.evaluate(
        "Object.keys(localStorage).filter((k) => k.startsWith('openrustbooks:position:')).length",
    )?;
    ctx.check(
        "掃除前に 40 件を超えている",
        injected.as_f64().unwrap_or(0.0) > 40.0,
        &format!("(count={})", injected.py_str()),
    );

    ctx.select_chapter(0)?;
    let pruned = ctx.wait_until(
        "Object.keys(localStorage).filter((k) => k.startsWith('openrustbooks:position:')).length <= 40",
        10.0,
    )?;
    let count_after = ctx.evaluate(
        "Object.keys(localStorage).filter((k) => k.startsWith('openrustbooks:position:')).length",
    )?;
    ctx.check(
        "保存時に件数が上限以下に掃除される",
        pruned,
        &format!("(count={})", count_after.py_str()),
    );
    let current_kept = ctx.evaluate(
        "Object.keys(localStorage).some((k) => k.startsWith('openrustbooks:position:sample.epub'))",
    )?;
    ctx.check_simple("現在の本の位置は残る", current_kept.truthy());

    ctx.evaluate(remove_fake_positions_js)?;
    ctx.evaluate(remove_fake_positions_js)?;
    ctx.evaluate(
        r#"(() => {
  const old = Date.now() - 91 * 24 * 60 * 60 * 1000;
  const recent = Date.now() - 5 * 24 * 60 * 60 * 1000;
  localStorage.setItem('openrustbooks:position:aged-old',
   JSON.stringify({chapterIndex: 0, fragment: null, scrollTop: 0, savedAt: old}));
  localStorage.setItem('openrustbooks:position:aged-recent',
   JSON.stringify({chapterIndex: 0, fragment: null, scrollTop: 0, savedAt: recent}));
})()"#,
    )?;
    ctx.select_chapter(1)?;
    let removed_old = ctx.wait_until(
        "localStorage.getItem('openrustbooks:position:aged-old') === null",
        5.0,
    )?;
    ctx.check_simple("90 日より古い位置は削除される", removed_old);
    let aged_recent = ctx.evaluate(
        "localStorage.getItem('openrustbooks:position:aged-recent') !== null",
    )?;
    ctx.check_simple("90 日以内の位置は残る", aged_recent.truthy());
    let settings_kept = ctx.evaluate("localStorage.getItem('openrustbooks:settings') !== null")?;
    ctx.check_simple("掃除しても表示設定は残る", settings_kept.truthy());

    // 容量超過で古い位置を削除して再保存したときの通知を検証する。
    let quota_result: Res<()> = (|| -> Res<()> {
        sleep_secs(1.0);
        ctx.evaluate(
            r#"(() => {
  const now = Date.now();
  for (let i = 0; i < 20; i += 1) {
    localStorage.setItem('openrustbooks:position:e2e-quota-' + i,
      JSON.stringify({chapterIndex: 0, fragment: null, scrollTop: 0, savedAt: now - i * 60000}));
  }
  window.__orbQuotaOriginalSetItem = Storage.prototype.setItem;
  window.__orbQuotaFailedOnce = false;
  Storage.prototype.setItem = function (key, value) {
    if (!window.__orbQuotaFailedOnce
        && String(key).startsWith('openrustbooks:position:')) {
      window.__orbQuotaFailedOnce = true;
      throw new DOMException('quota');
    }
    return window.__orbQuotaOriginalSetItem.call(this, key, value);
  };
  return true;
})()"#,
        )?;
        ctx.select_chapter(0)?;
        let prune_notified = ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('空き容量を確保するため古い読書位置を')",
            10.0,
        )?;
        let prune_status_json =
            ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
        let prune_status = prune_status_json.py_str();
        let prune_match = c2_match_prune_status(&prune_status);
        let mut sensitive: Vec<String> = Vec::new();
        for token in [
            "openrustbooks:position:",
            "sample.epub",
            "DOMException",
            "quota",
            "QuotaExceededError",
            "Error",
        ] {
            if prune_status.contains(token) {
                sensitive.push(token.to_string());
            }
        }
        let current_position = ctx.evaluate(
            r#"(() => {
  const key = Object.keys(localStorage)
    .find((k) => k.startsWith('openrustbooks:position:sample.epub'));
  return key ? JSON.parse(localStorage.getItem(key)) : null;
})()"#,
        )?;
        let deleted_positive = prune_match
            .as_ref()
            .and_then(|(d, _)| d.parse::<i64>().ok())
            .map(|n| n > 0)
            .unwrap_or(false);
        let remaining_positive = prune_match
            .as_ref()
            .and_then(|(_, r)| r.parse::<i64>().ok())
            .map(|n| n > 0)
            .unwrap_or(false);
        let position_ok = !current_position.is_null()
            && current_position
                .get("chapterIndex")
                .and_then(Json::as_i64)
                == Some(0);
        let condition = prune_notified
            && prune_match.is_some()
            && deleted_positive
            && remaining_positive
            && sensitive.is_empty()
            && position_ok;
        let deleted_detail = prune_match
            .as_ref()
            .map(|(d, _)| d.clone())
            .unwrap_or_else(|| "None".to_string());
        let remaining_detail = prune_match
            .as_ref()
            .map(|(_, r)| r.clone())
            .unwrap_or_else(|| "None".to_string());
        ctx.check(
            "容量超過時の位置削除で削除件数と残件数を通知し現在の本の位置は残る",
            condition,
            &format!(
                "(status={}, deleted={}, remaining={}, sensitive={}, position={})",
                py_repr_str(&prune_status),
                deleted_detail,
                remaining_detail,
                python_list_repr(&sensitive),
                current_position.py_repr()
            ),
        );
        Ok(())
    })();
    let quota_cleanup = ctx.evaluate(
        r#"(() => {
  if (window.__orbQuotaOriginalSetItem) {
    Storage.prototype.setItem = window.__orbQuotaOriginalSetItem;
    delete window.__orbQuotaOriginalSetItem;
  }
  delete window.__orbQuotaFailedOnce;
  Object.keys(localStorage)
    .filter((k) => k.startsWith('openrustbooks:position:e2e-quota-'))
    .forEach((k) => localStorage.removeItem(k));
  return true;
})()"#,
    );
    quota_cleanup?;
    quota_result?;

    // 読書位置のエクスポート・インポート。
    ctx.select_chapter(1)?;
    ctx.wait_until_default(ch2_visible)?;
    sleep_secs(0.4);
    let export_exists = ctx.evaluate("document.querySelector('#reader-export') !== null")?;
    ctx.check_simple("Export ボタンが存在する", export_exists.truthy());
    let import_exists = ctx.evaluate("document.querySelector('#reader-import') !== null")?;
    ctx.check_simple("Import ボタンが存在する", import_exists.truthy());

    let payload = Json::obj(vec![
        (
            "positions",
            Json::obj(vec![(
                "openrustbooks:position:sample.epub:1:1",
                Json::obj(vec![
                    ("chapterIndex", Json::from_i64(0)),
                    ("fragment", Json::Null),
                    ("scrollTop", Json::from_i64(123)),
                    ("savedAt", Json::from_i64(0)),
                ]),
            )]),
        ),
        (
            "settings",
            Json::obj(vec![
                ("fontScale", Json::from_i64(2)),
                ("lineHeight", Json::from_i64(2)),
                ("dark", Json::from_bool(true)),
            ]),
        ),
    ]);
    let import_path = ctx.temp_dir().join("positions.json");
    fs::write(&import_path, payload.to_json())
        .map_err(|e| format!("positions.json を書き込めません: {}", e))?;
    let import_text = fs::read_to_string(&import_path)
        .map_err(|e| format!("positions.json を読み込めません: {}", e))?;
    println!("IMPORT FILE CONTENT: {}", import_text);

    let node_id = c2_query_node_id(ctx, "#reader-import-file")?;
    ctx.check_simple("Import 用のファイル入力が存在する", node_id != 0);
    if node_id != 0 {
        ctx.select_import_file(node_id, &import_path, true)?;
        let imported = ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('件インポートしました')",
            5.0,
        )?;
        let import_status_json =
            ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
        let import_status = import_status_json.py_str();
        ctx.check(
            "インポート後に状態メッセージが出る",
            imported && c2_match_import_status(&import_status),
            &format!("(status={})", py_repr_str(&import_status)),
        );
        ctx.wait_until(
            "localStorage.getItem('openrustbooks:position:sample.epub:1:1') !== null",
            3.0,
        )?;
        let imported_value =
            ctx.evaluate("localStorage.getItem('openrustbooks:position:sample.epub:1:1')")?;
        let settings_restored =
            ctx.evaluate("localStorage.getItem('openrustbooks:settings') !== null")?;
        ctx.check_simple(
            "新形式のインポートで表示設定が復元される",
            settings_restored.truthy(),
        );
        let imported_position_ok =
            !imported_value.is_null() && imported_value.py_str().contains("123");
        ctx.check(
            "インポートで読書位置が取り込まれる",
            imported_position_ok,
            &format!("(value={})", imported_value.py_repr()),
        );
    }

    let bad_path = ctx.temp_dir().join("bad.json");
    fs::write(&bad_path, "{not json")
        .map_err(|e| format!("bad.json を書き込めません: {}", e))?;
    let node_id = c2_query_node_id(ctx, "#reader-import-file")?;
    if node_id != 0 {
        ctx.select_import_file(node_id, &bad_path, true)?;
        ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('JSON の解析に失敗しました')",
            3.0,
        )?;
        let bad_status_json =
            ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
        let bad_status = bad_status_json.py_str();
        let bad_status_ok = bad_status.contains("解析")
            || bad_status.contains("失敗")
            || bad_status.to_lowercase().contains("not");
        ctx.check(
            "不正な JSON ではエラーが表示される",
            bad_status_ok,
            &format!("(status={})", py_repr_str(&bad_status)),
        );
    }

    let settings_still = ctx.evaluate("localStorage.getItem('openrustbooks:settings') !== null")?;
    ctx.check_simple("インポート後も表示設定は残る", settings_still.truthy());

    let old_payload = Json::obj(vec![(
        "openrustbooks:position:sample.epub:9:9",
        Json::obj(vec![
            ("chapterIndex", Json::from_i64(1)),
            ("fragment", Json::Null),
            ("scrollTop", Json::from_i64(9)),
            ("savedAt", Json::from_i64(0)),
        ]),
    )]);
    let old_path = ctx.temp_dir().join("old-positions.json");
    fs::write(&old_path, old_payload.to_json())
        .map_err(|e| format!("old-positions.json を書き込めません: {}", e))?;
    let node_id = c2_query_node_id(ctx, "#reader-import-file")?;
    if node_id != 0 {
        ctx.select_import_file(node_id, &old_path, true)?;
        ctx.wait_until(
            "localStorage.getItem('openrustbooks:position:sample.epub:9:9') !== null",
            3.0,
        )?;
        let old_value =
            ctx.evaluate("localStorage.getItem('openrustbooks:position:sample.epub:9:9')")?;
        let old_value_ok = !old_value.is_null() && old_value.py_str().contains("9");
        ctx.check_simple("旧形式の JSON もインポートできる", old_value_ok);
    }

    let cancel_key_js = js_string("openrustbooks:position:e2e-import-cancel");
    let cancel_payload = Json::obj(vec![(
        "positions",
        Json::obj(vec![(
            "openrustbooks:position:e2e-import-cancel",
            Json::obj(vec![
                ("chapterIndex", Json::from_i64(0)),
                ("fragment", Json::Null),
                ("scrollTop", Json::from_i64(456)),
                ("savedAt", Json::from_i64(1000)),
            ]),
        )]),
    )]);
    let cancel_path = ctx.temp_dir().join("import-cancel.json");
    fs::write(&cancel_path, cancel_payload.to_json())
        .map_err(|e| format!("import-cancel.json を書き込めません: {}", e))?;
    let status_before_cancel_json =
        ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
    let status_before_cancel = status_before_cancel_json.py_str();
    let node_id = c2_query_node_id(ctx, "#reader-import-file")?;
    let cancel_result: Res<()> = (|| -> Res<()> {
        let set_expr = "localStorage.setItem(__KEY__, JSON.stringify({chapterIndex:0, fragment:null, scrollTop:1, savedAt:0}));"
            .replace("__KEY__", &cancel_key_js);
        ctx.evaluate(&set_expr)?;
        let get_expr = format!("localStorage.getItem({})", cancel_key_js);
        let value_before = ctx.evaluate(&get_expr)?;
        if node_id != 0 {
            ctx.select_import_file(node_id, &cancel_path, false)?;
            sleep_secs(0.5);
            let value_after = ctx.evaluate(&get_expr)?;
            let status_after_cancel =
                ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
            let condition = json_equal(&value_after, &value_before)
                && json_equal(&status_after_cancel, &status_before_cancel_json);
            ctx.check(
                "confirm=false ではインポートせず位置キーと status が変わらない",
                condition,
                &format!(
                    "(before={}, after={}, status_before={}, status_after={})",
                    value_before.py_repr(),
                    value_after.py_repr(),
                    py_repr_str(&status_before_cancel),
                    status_after_cancel.py_repr()
                ),
            );
        }
        Ok(())
    })();
    let cancel_cleanup_expr =
        "localStorage.removeItem(__KEY__); if (window.__orbOriginalConfirm) { window.confirm = window.__orbOriginalConfirm; delete window.__orbOriginalConfirm; }"
            .replace("__KEY__", &cancel_key_js);
    let cancel_cleanup = ctx.evaluate(&cancel_cleanup_expr);
    cancel_cleanup?;
    cancel_result?;

    // Landmarks。
    let landmarks_exists = ctx.evaluate("document.querySelector('#reader-landmarks') !== null")?;
    ctx.check_simple("Landmarks ドロップダウンが存在する", landmarks_exists.truthy());
    let landmarks_count =
        ctx.evaluate("document.querySelectorAll('#reader-landmarks option').length")?;
    ctx.check(
        "Landmarks が読み込まれている",
        landmarks_count.as_f64().unwrap_or(0.0) > 1.0,
        &format!("(count={})", landmarks_count.py_str()),
    );

    ctx.evaluate(
        r#"(() => {
  const select = document.querySelector('#reader-landmarks');
  select.value = '0';
  select.dispatchEvent(new Event('change', {bubbles: true}));
})()"#,
    )?;
    let moved = ctx.wait_until(ch2_visible, 5.0)?;
    ctx.check_simple("Landmarks の選択で章が移動する", moved);

    // Page-list。
    let page_input = ctx.evaluate("document.querySelector('#reader-page-input') !== null")?;
    ctx.check_simple("Page 入力が存在する", page_input.truthy());
    let page_go = ctx.evaluate("document.querySelector('#reader-page-go') !== null")?;
    ctx.check_simple("Page 移動ボタンが存在する", page_go.truthy());

    ctx.evaluate("document.querySelector('#reader-page-input').value = '2'")?;
    ctx.evaluate("document.querySelector('#reader-page-go').click()")?;
    let moved = ctx.wait_until(ch2_visible, 5.0)?;
    ctx.check_simple("Page-list の選択で章が移動する", moved);

    ctx.evaluate("document.querySelector('#reader-page-input').value = '999'")?;
    ctx.evaluate("document.querySelector('#reader-page-go').click()")?;
    sleep_secs(0.5);
    let status = ctx
        .evaluate("document.querySelector('.reader-status')?.textContent || ''")?
        .py_str();
    ctx.check_simple(
        "存在しないページ番号では状態メッセージが出る",
        c2_match_missing_page(&status),
    );

    // 履歴一覧。
    let history_exists = ctx.evaluate("document.querySelector('#reader-history') !== null")?;
    ctx.check_simple("履歴一覧が存在する", history_exists.truthy());

    ctx.evaluate(
        "Object.keys(localStorage) .filter((k) => k.startsWith('openrustbooks:history:') || k.startsWith('openrustbooks:position:')) .forEach((k) => localStorage.removeItem(k))",
    )?;
    ctx.reload_reader()?;
    let reopened = ctx.open_sample()?;
    ctx.wait_until_default(ch1_visible)?;
    sleep_secs(0.5);
    let before_count =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    ctx.check(
        "リロード直後の履歴は 1 件",
        json_equal(&before_count, &Json::from_i64(1)),
        &format!(
            "(count={}, reopened={})",
            before_count.py_str(),
            if reopened { "True" } else { "False" }
        ),
    );

    ctx.select_chapter(1)?;
    ctx.wait_until_default(ch2_visible)?;
    sleep_secs(0.5);
    ctx.select_chapter(0)?;
    ctx.wait_until_default(ch1_visible)?;
    sleep_secs(0.5);
    let history_count =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    ctx.check(
        "履歴一覧に 3 件入る",
        json_equal(&history_count, &Json::from_i64(3)),
        &format!("(count={})", history_count.py_str()),
    );

    ctx.evaluate(
        r#"(() => {
  const select = document.querySelector('#reader-history');
  select.value = '0';
  select.dispatchEvent(new Event('change', {bubbles: true}));
})()"#,
    )?;
    sleep_secs(0.5);
    let moved = ctx.wait_until(ch1_visible, 5.0)?;
    ctx.check_simple("履歴一覧から最初のエントリへ移動する", moved);

    // 履歴のエクスポート・インポート。
    ctx.evaluate(
        r#"(() => {
  localStorage.setItem('openrustbooks:history:sample.epub:1:1',
   JSON.stringify({entries: [{chapterIndex: 0, fragment: null, scrollTop: 0},
   {chapterIndex: 1, fragment: null, scrollTop: 10}], index: 1}));
})()"#,
    )?;
    let hist_raw =
        ctx.evaluate("localStorage.getItem('openrustbooks:history:sample.epub:1:1')")?;
    let hist_raw_str = hist_raw.py_str();
    let hist_ok = !hist_raw.is_null()
        && hist_raw_str.contains("entries")
        && hist_raw_str.contains("index");
    ctx.check_simple("エクスポート対象の履歴が保存されている", hist_ok);

    ctx.evaluate("localStorage.removeItem('openrustbooks:history:sample.epub:1:1')")?;
    let hist_payload = Json::obj(vec![
        ("positions", Json::obj(vec![])),
        (
            "settings",
            Json::obj(vec![
                ("fontScale", Json::from_i64(1)),
                ("lineHeight", Json::from_i64(2)),
                ("dark", Json::from_bool(false)),
            ]),
        ),
        (
            "history",
            Json::obj(vec![(
                "openrustbooks:history:sample.epub:1:1",
                Json::obj(vec![
                    (
                        "entries",
                        Json::arr(vec![
                            Json::obj(vec![
                                ("chapterIndex", Json::from_i64(0)),
                                ("fragment", Json::Null),
                                ("scrollTop", Json::from_i64(0)),
                            ]),
                            Json::obj(vec![
                                ("chapterIndex", Json::from_i64(1)),
                                ("fragment", Json::Null),
                                ("scrollTop", Json::from_i64(10)),
                            ]),
                        ]),
                    ),
                    ("index", Json::from_i64(1)),
                ]),
            )]),
        ),
    ]);
    let hist_path = ctx.temp_dir().join("with-history.json");
    fs::write(&hist_path, hist_payload.to_json())
        .map_err(|e| format!("with-history.json を書き込めません: {}", e))?;
    let node_id = c2_query_node_id(ctx, "#reader-import-file")?;
    if node_id != 0 {
        ctx.select_import_file(node_id, &hist_path, true)?;
        ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('件インポートしました')",
            5.0,
        )?;
        let restored =
            ctx.evaluate("localStorage.getItem('openrustbooks:history:sample.epub:1:1')")?;
        let restored_str = restored.py_str();
        let restored_ok = !restored.is_null()
            && restored_str.contains("\"entries\"")
            && restored_str
                .replace(' ', "")
                .contains("\"index\":1");
        ctx.check_simple("新形式のインポートで履歴が復元される", restored_ok);
    }

    // 履歴のクリア。
    let clear_exists =
        ctx.evaluate("document.querySelector('#reader-history-clear') !== null")?;
    ctx.check_simple("履歴クリアボタンが存在する", clear_exists.truthy());

    ctx.select_chapter(1)?;
    ctx.wait_until_default(ch2_visible)?;
    sleep_secs(0.5);
    let before_count =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    ctx.check(
        "クリア前に履歴が 2 件以上",
        before_count.as_f64().unwrap_or(0.0) >= 2.0,
        &format!("(count={})", before_count.py_str()),
    );

    ctx.evaluate("document.querySelector('#reader-history-clear').click()")?;
    sleep_secs(0.3);
    ctx.evaluate("document.querySelector('#reader-delete-confirm').click()")?;
    sleep_secs(0.5);
    let after_count =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    ctx.check(
        "クリア後に履歴が 1 件になる",
        json_equal(&after_count, &Json::from_i64(1)),
        &format!("(count={})", after_count.py_str()),
    );
    let single_entry_saved = ctx.evaluate(
        "(() => Object.keys(localStorage).filter((k) => k.startsWith('openrustbooks:history:')).map((k) => JSON.parse(localStorage.getItem(k))).some((v) => v && v.entries && v.entries.length === 1 && v.index === 0))()",
    )?;
    ctx.check(
        "履歴 1 件が localStorage に保存される",
        single_entry_saved.as_bool() == Some(true),
        &format!("(saved={})", single_entry_saved.py_repr()),
    );
    let back_disabled = ctx.evaluate("document.querySelector('#reader-back')?.disabled")?;
    ctx.check_simple(
        "クリア後に Back ボタンが disabled になる",
        back_disabled.as_bool() == Some(true),
    );
    let text_kept = ctx.evaluate(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
    )?;
    ctx.check_simple(
        "クリア後も表示中の章は変わらない",
        text_kept.as_bool() == Some(true),
    );

    // インポートのマージ。
    ctx.evaluate(
        r#"(() => {
  const now = Date.now();
  localStorage.setItem('openrustbooks:position:merge-test',
   JSON.stringify({chapterIndex: 0, fragment: null, scrollTop: 555, savedAt: now}));
  localStorage.removeItem('openrustbooks:position:merge-new');
})()"#,
    )?;
    let merge_payload = Json::obj(vec![
        (
            "positions",
            Json::obj(vec![
                (
                    "openrustbooks:position:merge-test",
                    Json::obj(vec![
                        ("chapterIndex", Json::from_i64(1)),
                        ("fragment", Json::Null),
                        ("scrollTop", Json::from_i64(111)),
                        ("savedAt", Json::from_i64(1000)),
                    ]),
                ),
                (
                    "openrustbooks:position:merge-new",
                    Json::obj(vec![
                        ("chapterIndex", Json::from_i64(0)),
                        ("fragment", Json::Null),
                        ("scrollTop", Json::from_i64(222)),
                        ("savedAt", Json::from_i64(1000)),
                    ]),
                ),
            ]),
        ),
        (
            "settings",
            Json::obj(vec![
                ("fontScale", Json::from_i64(1)),
                ("lineHeight", Json::from_i64(2)),
                ("dark", Json::from_bool(false)),
            ]),
        ),
    ]);
    let merge_path = ctx.temp_dir().join("merge-positions.json");
    fs::write(&merge_path, merge_payload.to_json())
        .map_err(|e| format!("merge-positions.json を書き込めません: {}", e))?;
    let node_id = c2_query_node_id(ctx, "#reader-import-file")?;
    if node_id != 0 {
        ctx.select_import_file(node_id, &merge_path, true)?;
        ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('件インポートしました')",
            5.0,
        )?;
        let kept =
            ctx.evaluate("JSON.parse(localStorage.getItem('openrustbooks:position:merge-test'))")?;
        let kept_ok = !kept.is_null()
            && kept
                .get("scrollTop")
                .map(|v| json_equal(v, &Json::from_i64(555)))
                .unwrap_or(false);
        ctx.check(
            "既存の savedAt が新しい位置は上書きされない",
            kept_ok,
            &format!("(kept={})", kept.py_repr()),
        );
        let imported_new =
            ctx.evaluate("JSON.parse(localStorage.getItem('openrustbooks:position:merge-new'))")?;
        let new_ok = !imported_new.is_null()
            && imported_new
                .get("scrollTop")
                .map(|v| json_equal(v, &Json::from_i64(222)))
                .unwrap_or(false);
        ctx.check(
            "既存キーが無い位置は取り込まれる",
            new_ok,
            &format!("(new={})", imported_new.py_repr()),
        );
        ctx.evaluate(
            "localStorage.removeItem('openrustbooks:position:merge-test');localStorage.removeItem('openrustbooks:position:merge-new')",
        )?;
    }

    // 現在の設定／履歴が存在する状態で古い・未来のバックアップを流入させても現在値が維持される。
    ctx.evaluate(
        r#"(() => {
  localStorage.setItem('openrustbooks:settings',
   JSON.stringify({fontScale: 4, lineHeight: 0, dark: false, followSystem: false,
     swipeThreshold: 30, verticalScrollThreshold: 10, downscaleImages: true,
     jpegQuality: 50}));
  localStorage.setItem('openrustbooks:history:preserve-test',
   JSON.stringify({entries: [{chapterIndex: 0, fragment: null, scrollTop: 777,
     savedAt: 2000}], index: 0}));
})()"#,
    )?;
    let preserve_payload = Json::obj(vec![
        ("version", Json::from_i64(1)),
        (
            "positions",
            Json::obj(vec![(
                "openrustbooks:position:preserve-test",
                Json::obj(vec![
                    ("chapterIndex", Json::from_i64(0)),
                    ("fragment", Json::Null),
                    ("scrollTop", Json::from_i64(42)),
                    ("savedAt", Json::from_i64(9999999999999)),
                ]),
            )]),
        ),
        (
            "settings",
            Json::obj(vec![
                ("fontScale", Json::from_i64(1)),
                ("lineHeight", Json::from_i64(2)),
                ("dark", Json::from_bool(true)),
                ("followSystem", Json::from_bool(true)),
            ]),
        ),
        (
            "history",
            Json::obj(vec![(
                "openrustbooks:history:preserve-test",
                Json::obj(vec![
                    (
                        "entries",
                        Json::arr(vec![Json::obj(vec![
                            ("chapterIndex", Json::from_i64(1)),
                            ("fragment", Json::Null),
                            ("scrollTop", Json::from_i64(111)),
                            ("savedAt", Json::from_i64(100)),
                        ])]),
                    ),
                    ("index", Json::from_i64(0)),
                ]),
            )]),
        ),
    ]);
    let preserve_path = ctx.temp_dir().join("preserve-current.json");
    fs::write(&preserve_path, preserve_payload.to_json())
        .map_err(|e| format!("preserve-current.json を書き込めません: {}", e))?;
    let node_id = c2_query_node_id(ctx, "#reader-import-file")?;
    if node_id != 0 {
        ctx.select_import_file(node_id, &preserve_path, true)?;
        ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('件インポートしました')",
            5.0,
        )?;
        sleep_secs(1.0);
        let preserved = ctx.evaluate(
            r#"(() => ({
  settings: JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}'),
  history: JSON.parse(localStorage.getItem('openrustbooks:history:preserve-test') || '{}'),
  position: JSON.parse(localStorage.getItem('openrustbooks:position:preserve-test') || '{}')
}))()"#,
        )?;
        let settings = preserved.get("settings");
        let history = preserved.get("history");
        let position = preserved.get("position");
        let num_eq = |obj: Option<&Json>, key: &str, expected: i64| -> bool {
            obj.and_then(|o| o.get(key))
                .map(|v| json_equal(v, &Json::from_i64(expected)))
                .unwrap_or(false)
        };
        let bool_eq = |obj: Option<&Json>, key: &str, expected: bool| -> bool {
            obj.and_then(|o| o.get(key)).and_then(Json::as_bool) == Some(expected)
        };
        let history_entry_scroll = history
            .and_then(|h| h.get("entries"))
            .and_then(|e| e.as_array())
            .and_then(|arr| arr.first())
            .and_then(|first| first.get("scrollTop"))
            .map(|v| json_equal(v, &Json::from_i64(777)))
            .unwrap_or(false);
        let preserved_ok = num_eq(settings, "fontScale", 4)
            && bool_eq(settings, "dark", false)
            && bool_eq(settings, "downscaleImages", true)
            && num_eq(settings, "jpegQuality", 50)
            && history_entry_scroll
            && num_eq(position, "scrollTop", 42);
        ctx.check(
            "現在の設定／履歴がある状態で古い・未来のバックアップを入れても現在値が維持される",
            preserved_ok,
            &format!("(preserved={})", preserved.py_repr()),
        );
        ctx.evaluate(
            "localStorage.removeItem('openrustbooks:history:preserve-test');localStorage.removeItem('openrustbooks:position:preserve-test');localStorage.setItem('openrustbooks:settings', JSON.stringify({fontScale: 1, lineHeight: 1, dark: false, followSystem: false}))",
        )?;
    }

    Ok(())
}
