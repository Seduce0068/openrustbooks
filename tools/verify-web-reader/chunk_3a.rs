fn c3_json_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.ends_with(".json") {
                    out.push(path);
                }
            }
        }
    }
    out.sort();
    out
}

fn c3_has_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 16 {
        return false;
    }
    (0..=b.len() - 16).any(|start| {
        let pat = &b[start..start + 16];
        pat[0..4].iter().all(|c| c.is_ascii_digit())
            && pat[4] == b'-'
            && pat[5..7].iter().all(|c| c.is_ascii_digit())
            && pat[7] == b'-'
            && pat[8..10].iter().all(|c| c.is_ascii_digit())
            && pat[10] == b' '
            && pat[11..13].iter().all(|c| c.is_ascii_digit())
            && pat[13] == b':'
            && pat[14..16].iter().all(|c| c.is_ascii_digit())
    })
}

fn c3_truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn c3_opt_repr(v: Option<&Json>) -> String {
    match v {
        Some(x) => x.py_repr(),
        None => "None".to_string(),
    }
}

fn c3_take_digits(b: &[u8], i: &mut usize, n: usize) -> bool {
    if *i + n > b.len() {
        return false;
    }
    if !b[*i..*i + n].iter().all(|c| c.is_ascii_digit()) {
        return false;
    }
    *i += n;
    true
}

fn c3_export_filename_ok(name: &str) -> bool {
    let rest = match name.strip_prefix("openrustbooks-") {
        Some(r) => r,
        None => return false,
    };
    let b = rest.as_bytes();
    let mut i = 0usize;
    if !c3_take_digits(b, &mut i, 8) {
        return false;
    }
    if i >= b.len() || b[i] != b'-' {
        return false;
    }
    i += 1;
    if !c3_take_digits(b, &mut i, 6) {
        return false;
    }
    if i >= b.len() || (b[i] != b'+' && b[i] != b'-') {
        return false;
    }
    i += 1;
    if !c3_take_digits(b, &mut i, 4) {
        return false;
    }
    if i + 2 <= b.len() && &b[i..i + 2] == b" (" {
        i += 2;
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return false;
        }
        if i >= b.len() || b[i] != b')' {
            return false;
        }
        i += 1;
    }
    &b[i..] == b".json"
}

fn checks_3a(ctx: &mut Ctx) -> Res<()> {
    // OS のカラースキーム追従。
    let auto_exists = ctx.evaluate("document.querySelector('#reader-theme-auto') !== null")?;
    ctx.check_simple("カラースキーム追従ボタンが存在する", auto_exists.truthy());
    // エミュレーションで OS をダークにする。
    ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![(
            "features",
            Json::arr(vec![Json::obj(vec![
                ("name", Json::str("prefers-color-scheme")),
                ("value", Json::str("dark")),
            ])]),
        )]),
    )?;
    ctx.evaluate("document.querySelector('#reader-theme-auto').click()")?;
    sleep_secs(0.5);
    let auto_pressed = ctx.evaluate(
        "document.querySelector('#reader-theme-auto')?.getAttribute('aria-pressed')",
    )?;
    ctx.check_simple(
        "追従ボタンが押下状態になる",
        auto_pressed.as_str() == Some("true"),
    );
    let follows_dark = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark') === true",
    )?;
    ctx.check_simple(
        "OS がダークなら追従してダーク表示になる",
        follows_dark.truthy(),
    );

    // 設定が保存される。
    let saved_follow = ctx.evaluate(
        "(() => { const s = JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}'); return s.followSystem === true; })()",
    )?;
    ctx.check_simple("追従の選択が保存される", saved_follow.truthy());

    // OS をライトに切り替えるとリアルタイムで追従する。
    ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![(
            "features",
            Json::arr(vec![Json::obj(vec![
                ("name", Json::str("prefers-color-scheme")),
                ("value", Json::str("light")),
            ])]),
        )]),
    )?;
    sleep_secs(0.5);
    let follows_light = ctx.evaluate(
        "document.querySelector('.reader-container')?.classList.contains('reader-dark') === false",
    )?;
    ctx.check_simple(
        "OS がライトなら追従してライト表示になる",
        follows_light.truthy(),
    );

    // 手動トグルで追従が解除される。
    ctx.evaluate("document.querySelector('#reader-theme').click()")?;
    sleep_secs(0.5);
    let manual_pressed = ctx.evaluate(
        "document.querySelector('#reader-theme-auto')?.getAttribute('aria-pressed')",
    )?;
    ctx.check_simple(
        "手動切替で追従が解除される",
        manual_pressed.as_str() == Some("false"),
    );

    // エミュレーションを戻す。
    ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![("features", Json::Arr(vec![]))]),
    )?;

    // 本文画像は非同期デコードを指定し、loading="lazy" は付けない。
    ctx.select_chapter(1)?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Part two text.')",
    )?;
    sleep_secs(0.8);
    let decoding_attrs = ctx.evaluate(
        "Array.from(document.querySelectorAll('.reader-html img[src]')).map((img) => img.getAttribute('decoding'))",
    )?;
    let decoding_list = decoding_attrs
        .as_array()
        .map(|items| items.to_vec())
        .unwrap_or_default();
    let decoding_ok = !decoding_list.is_empty()
        && decoding_list.iter().all(|attr| attr.as_str() == Some("async"));
    ctx.check(
        "本文画像に decoding=\"async\" が付いている",
        decoding_ok,
        &format!("(attrs={})", decoding_attrs.py_repr()),
    );
    let lazy_attrs = ctx.evaluate(
        "Array.from(document.querySelectorAll('.reader-html img[src]')).map((img) => img.getAttribute('loading'))",
    )?;
    let lazy_list = lazy_attrs
        .as_array()
        .map(|items| items.to_vec())
        .unwrap_or_default();
    let lazy_ok = lazy_list.iter().all(|attr| attr.is_null());
    ctx.check(
        "本文画像に loading=\"lazy\" は付いていない",
        lazy_ok,
        &format!("(attrs={})", lazy_attrs.py_repr()),
    );

    // 履歴エントリの個別削除。
    ctx.select_chapter(0)?;
    ctx.wait_until_default(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    sleep_secs(0.5);
    let before_delete_json =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    let before_delete = before_delete_json.as_i64().unwrap_or(0);
    ctx.check(
        "削除前に履歴が 2 件以上",
        before_delete >= 2,
        &format!("(count={})", before_delete),
    );

    ctx.evaluate("document.querySelector('#reader-history-delete').click()")?;
    sleep_secs(0.3);
    ctx.evaluate("document.querySelector('#reader-delete-confirm').click()")?;
    sleep_secs(0.5);
    let after_delete_json =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    let after_delete = after_delete_json.as_i64().unwrap_or(0);
    ctx.check(
        "個別削除で履歴が 1 件減る",
        after_delete == before_delete - 1,
        &format!("(before={}, after={})", before_delete, after_delete),
    );
    let text_kept = ctx.evaluate(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
    )?;
    ctx.check_simple(
        "個別削除後も表示中の章は変わらない",
        text_kept.as_bool() == Some(true),
    );

    // 履歴が 1 件になるまで削除を繰り返し、disabled を確認する。
    for _ in 0..5 {
        let count_json = ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
        let count = count_json.as_i64().unwrap_or(0);
        if count <= 1 {
            break;
        }
        ctx.evaluate("document.querySelector('#reader-history-delete').click()")?;
        sleep_secs(0.2);
        ctx.evaluate("document.querySelector('#reader-delete-confirm').click()")?;
        sleep_secs(0.3);
    }
    let final_count_json =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    let final_count = final_count_json.as_i64().unwrap_or(0);
    ctx.check(
        "履歴が 1 件まで減らせる",
        final_count == 1,
        &format!("(count={})", final_count),
    );
    let delete_disabled =
        ctx.evaluate("document.querySelector('#reader-history-delete')?.disabled")?;
    ctx.check_simple(
        "履歴が 1 件のとき削除ボタンが disabled になる",
        delete_disabled.as_bool() == Some(true),
    );

    // 削除確認ダイアログ：キャンセルでは何も消えない。
    // 履歴を 3 件にする。
    ctx.select_chapter(1)?;
    sleep_secs(0.5);
    ctx.select_chapter(0)?;
    sleep_secs(0.5);
    let before_cancel_json =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    let before_cancel = before_cancel_json.as_i64().unwrap_or(0);
    ctx.evaluate("document.querySelector('#reader-history-delete').click()")?;
    sleep_secs(0.3);
    let dialog_open = ctx.evaluate("document.querySelector('#reader-delete-dialog')?.open === true")?;
    ctx.check_simple(
        "削除ボタンで確認ダイアログが開く",
        dialog_open.as_bool() == Some(true),
    );
    // 安全な操作（Cancel）にフォーカスが当たる（誤って Delete を押さないように）。
    let focused_cancel = ctx.evaluate("document.activeElement?.textContent === 'Cancel'")?;
    ctx.check_simple(
        "確認ダイアログで Cancel にフォーカスが当たる",
        focused_cancel.as_bool() == Some(true),
    );
    ctx.evaluate(
        "Array.from(document.querySelectorAll('#reader-delete-dialog button')).find((b) => b.textContent.includes('Cancel')).click()",
    )?;
    sleep_secs(0.3);
    let after_cancel_json =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    let after_cancel = after_cancel_json.as_i64().unwrap_or(0);
    ctx.check(
        "キャンセルすると履歴件数が変わらない",
        after_cancel == before_cancel,
        &format!("(before={}, after={})", before_cancel, after_cancel),
    );

    // Esc でもキャンセルとして扱われ、履歴は変わらない。
    ctx.evaluate("document.querySelector('#reader-history-delete').click()")?;
    sleep_secs(0.2);
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyDown")),
            ("key", Json::str("Escape")),
            ("code", Json::str("Escape")),
            ("windowsVirtualKeyCode", Json::from_i64(27)),
        ]),
    )?;
    ctx.send(
        "Input.dispatchKeyEvent",
        Json::obj(vec![
            ("type", Json::str("keyUp")),
            ("key", Json::str("Escape")),
            ("code", Json::str("Escape")),
            ("windowsVirtualKeyCode", Json::from_i64(27)),
        ]),
    )?;
    sleep_secs(0.3);
    let dialog_closed =
        ctx.evaluate("document.querySelector('#reader-delete-dialog')?.open === false")?;
    ctx.check_simple(
        "Esc で確認ダイアログが閉じる",
        dialog_closed.as_bool() == Some(true),
    );
    let after_esc_json = ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    let after_esc = after_esc_json.as_i64().unwrap_or(0);
    ctx.check(
        "Esc では履歴件数が変わらない",
        after_esc == before_cancel,
        &format!("(before={}, after={})", before_cancel, after_esc),
    );

    // 確認ボタンで削除が実行される（個別削除テストで確認済みだが、
    // ダイアログ経由であることを明示的に確認する）。
    ctx.evaluate("document.querySelector('#reader-history-delete').click()")?;
    sleep_secs(0.2);
    ctx.evaluate("document.querySelector('#reader-delete-confirm').click()")?;
    sleep_secs(0.4);
    let after_confirm_json =
        ctx.evaluate("document.querySelectorAll('#reader-history option').length")?;
    let after_confirm = after_confirm_json.as_i64().unwrap_or(0);
    ctx.check(
        "確認ダイアログで削除が実行される",
        after_confirm == before_cancel - 1,
        &format!("(before={}, after={})", before_cancel, after_confirm),
    );

    // エクスポート形式のバージョニング。
    // version: 1 は取り込める。
    ctx.evaluate("localStorage.removeItem('openrustbooks:position:version-test')")?;
    let version_payload = Json::obj(vec![
        ("version", Json::from_i64(1)),
        (
            "positions",
            Json::obj(vec![(
                "openrustbooks:position:version-test",
                Json::obj(vec![
                    ("chapterIndex", Json::from_i64(0)),
                    ("fragment", Json::Null),
                    ("scrollTop", Json::from_i64(77)),
                    ("savedAt", Json::from_i64(1000)),
                ]),
            )]),
        ),
        (
            "settings",
            Json::obj(vec![
                ("fontScale", Json::from_i64(1)),
                ("lineHeight", Json::from_i64(2)),
                ("dark", Json::from_bool(false)),
            ]),
        ),
        ("history", Json::obj(vec![])),
    ]);
    let version_path = ctx.temp_dir().join("version-1.json");
    fs::write(&version_path, version_payload.to_json())
        .map_err(|e| format!("{} への書き込みに失敗しました: {}", version_path.display(), e))?;
    let document = ctx.send(
        "DOM.getDocument",
        Json::obj(vec![("depth", Json::from_i64(-1))]),
    )?;
    let root_id = document
        .get("result")
        .and_then(|r| r.get("root"))
        .and_then(|r| r.get("nodeId"))
        .and_then(Json::as_i64)
        .unwrap_or(0);
    let node = ctx.send(
        "DOM.querySelector",
        Json::obj(vec![
            ("nodeId", Json::from_i64(root_id)),
            ("selector", Json::str("#reader-import-file")),
        ]),
    )?;
    let node_id = node
        .get("result")
        .and_then(|r| r.get("nodeId"))
        .and_then(Json::as_i64)
        .unwrap_or(0);
    if node_id != 0 {
        ctx.select_import_file(node_id, &version_path, true)?;
        let _ = ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('件インポートしました')",
            5.0,
        )?;
        let imported_v1 =
            ctx.evaluate("JSON.parse(localStorage.getItem('openrustbooks:position:version-test'))")?;
        ctx.check(
            "version: 1 の JSON がインポートできる",
            !imported_v1.is_null()
                && imported_v1
                    .get("scrollTop")
                    .and_then(Json::as_i64)
                    == Some(77),
            &format!("(imported={})", imported_v1.py_repr()),
        );
    }

    // 未知のバージョンは拒否され、既存データが壊れない。
    ctx.evaluate(
        "localStorage.setItem('openrustbooks:position:version-test', JSON.stringify({chapterIndex: 0, fragment: null, scrollTop: 999, savedAt: 9999}))",
    )?;
    let unknown_payload = Json::obj(vec![
        ("version", Json::from_i64(999)),
        ("positions", Json::obj(vec![])),
        ("settings", Json::obj(vec![])),
        ("history", Json::obj(vec![])),
    ]);
    let unknown_path = ctx.temp_dir().join("version-unknown.json");
    fs::write(&unknown_path, unknown_payload.to_json())
        .map_err(|e| format!("{} への書き込みに失敗しました: {}", unknown_path.display(), e))?;
    let node = ctx.send(
        "DOM.querySelector",
        Json::obj(vec![
            ("nodeId", Json::from_i64(root_id)),
            ("selector", Json::str("#reader-import-file")),
        ]),
    )?;
    let node_id = node
        .get("result")
        .and_then(|r| r.get("nodeId"))
        .and_then(Json::as_i64)
        .unwrap_or(0);
    if node_id != 0 {
        ctx.select_import_file(node_id, &unknown_path, true)?;
        let _ = ctx.wait_until(
            "document.querySelector('.reader-status')?.textContent.includes('未対応')",
            5.0,
        )?;
        let kept_v1 =
            ctx.evaluate("JSON.parse(localStorage.getItem('openrustbooks:position:version-test'))")?;
        ctx.check(
            "未知のバージョンは拒否され既存データが壊れない",
            !kept_v1.is_null()
                && kept_v1.get("scrollTop").and_then(Json::as_i64) == Some(999),
            &format!("(kept={})", kept_v1.py_repr()),
        );
        ctx.evaluate("localStorage.removeItem('openrustbooks:position:version-test')")?;
    }

    // 初回起動の追従デフォルト。設定キーが無く OS がダークなら有効になる。
    ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![(
            "features",
            Json::arr(vec![Json::obj(vec![
                ("name", Json::str("prefers-color-scheme")),
                ("value", Json::str("dark")),
            ])]),
        )]),
    )?;
    ctx.evaluate("localStorage.removeItem('openrustbooks:settings')")?;
    ctx.reload_reader()?;
    sleep_secs(0.5);
    // 初回デフォルトは localStorage に保存されず UI 状態だけに反映される。
    let initial_follow = ctx.evaluate(
        "document.querySelector('#reader-theme-auto')?.getAttribute('aria-pressed')",
    )?;
    ctx.check(
        "初回起動で OS がダークなら追従が有効になる",
        initial_follow.as_str() == Some("true"),
        &format!("(aria-pressed={})", initial_follow.py_repr()),
    );

    // 設定キーが存在し followSystem が無い場合は、従来どおり追従しない。
    ctx.evaluate(
        "localStorage.setItem('openrustbooks:settings', JSON.stringify({fontScale: 1, lineHeight: 2, dark: false}))",
    )?;
    ctx.reload_reader()?;
    sleep_secs(0.5);
    let legacy_follow = ctx.evaluate(
        "document.querySelector('#reader-theme-auto')?.getAttribute('aria-pressed')",
    )?;
    ctx.check(
        "既存設定に followSystem が無い場合は追従しない（後方互換）",
        legacy_follow.as_str() == Some("false"),
        &format!("(aria-pressed={})", legacy_follow.py_repr()),
    );
    ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![("features", Json::Arr(vec![]))]),
    )?;

    // 強制カラーモード（Windows ハイコントラスト）でも表示と操作ができる。
    ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![(
            "features",
            Json::arr(vec![Json::obj(vec![
                ("name", Json::str("forced-colors")),
                ("value", Json::str("active")),
            ])]),
        )]),
    )?;
    sleep_secs(0.3);
    let forced_active = ctx.evaluate("window.matchMedia('(forced-colors: active)').matches")?;
    ctx.check_simple(
        "強制カラーモードが有効になる",
        forced_active.as_bool() == Some(true),
    );
    let visible = ctx.evaluate(
        "(() => { const el = document.querySelector('#reader-theme'); if (!el) return false; const st = getComputedStyle(el); return st.borderTopWidth !== '0px' && st.visibility !== 'hidden'; })()",
    )?;
    ctx.check_simple(
        "強制カラーモードでもボタンの境界が残る",
        visible.as_bool() == Some(true),
    );
    // 直前のテストでリロードしているため、EPUB を開き直す。
    let _ = ctx.open_sample()?;
    let _ = ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        10.0,
    )?;
    sleep_secs(0.5);
    ctx.select_chapter(1)?;
    let moved = ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Second chapter text.')",
        5.0,
    )?;
    ctx.check_simple("強制カラーモードでも章移動ができる", moved);
    ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![("features", Json::Arr(vec![]))]),
    )?;

    Ok(())
}
