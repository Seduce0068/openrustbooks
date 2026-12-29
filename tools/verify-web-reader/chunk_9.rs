fn checks_9(ctx: &mut Ctx) -> Res<()> {
    // --- Android 共有 / PWA share_target 回帰ゲート ----------------------------
    // 合成データのみで、PWA share_target の GET クエリとカスタムイベント経由の
    // 自動登録・クエリ除去・別画面からの本棚遷移を検証する。
    ctx.evaluate("localStorage.clear()")?;
    let share_query_target = "https://example.invalid/share-query-e2e";
    let share_query_url = format!(
        "http://127.0.0.1:{}/?share_text=%E5%90%88%E6%88%90%E3%82%BF%E3%82%A4%E3%83%88%E3%83%AB%0Ahttps%3A%2F%2Fexample.invalid%2Fshare-query-e2e%E3%80%8D",
        ctx.port
    );
    ctx.send(
        "Page.navigate",
        Json::obj(vec![("url", Json::owned(share_query_url))]),
    )?;
    let share_query_mounted =
        ctx.wait_until_default("document.querySelector('.home-page') !== null")?;
    let share_query_registered_expr = format!(
        r#"(() => {{ const raw = localStorage.getItem('openrustbooks:bookshelf'); if (!raw) return false; try {{ return JSON.parse(raw).some((item) => item.sourceUrl === {}); }} catch (_) {{ return false; }} }})()"#,
        js_string(share_query_target)
    );
    let share_query_registered = ctx.wait_until(&share_query_registered_expr, 5.0)?;
    let share_query_state = {
        let value = ctx.evaluate(
            r#"(() => {
                const status = document.querySelector('#bookshelf-status');
                return {
                    pathname: location.pathname,
                    search: location.search,
                    status: status ? status.textContent : '',
                    statusState: status ? status.getAttribute('data-state') : null
                };
            })()"#,
        )?;
        if value.truthy() {
            value
        } else {
            Json::obj(vec![])
        }
    };
    let share_query_detail = format!(
        "(mounted={}, registered={}, state={})",
        Json::from_bool(share_query_mounted).py_repr(),
        Json::from_bool(share_query_registered).py_repr(),
        share_query_state.py_repr()
    );
    ctx.check(
        "PWA の share_text クエリから共有 URL を自動登録しクエリを除去する",
        share_query_mounted
            && share_query_registered
            && share_query_state.as_object().is_some()
            && share_query_state.get_str("pathname") == Some("/")
            && share_query_state.get_str("search") == Some("")
            && share_query_state.get_str("statusState") == Some("ok")
            && share_query_state
                .get_str("status")
                .unwrap_or("")
                .contains("ブックマーク"),
        &share_query_detail,
    );

    ctx.evaluate("localStorage.clear()")?;
    ctx.send(
        "Page.navigate",
        Json::obj(vec![(
            "url",
            Json::owned(format!(
                "http://127.0.0.1:{}/reader/share-event-e2e",
                ctx.port
            )),
        )]),
    )?;
    let share_reader_mounted =
        ctx.wait_until_default("document.querySelector('.reader-container') !== null")?;
    let share_event_target = "https://example.invalid/share-event-e2e";
    if share_reader_mounted {
        ctx.evaluate(
            r#"window.dispatchEvent(new CustomEvent('openrustbooks:share-url', { detail: "合成タイトル\nhttps://example.invalid/share-event-e2e。）" }));"#,
        )?;
    }
    let mut share_event_state = Json::obj(vec![]);
    let share_event_navigated_expr = format!(
        r#"(() => {{ if (location.pathname !== '/') return false; const raw = localStorage.getItem('openrustbooks:bookshelf'); if (!raw) return false; try {{ return JSON.parse(raw).some((item) => item.sourceUrl === {}); }} catch (_) {{ return false; }} }})()"#,
        js_string(share_event_target)
    );
    let share_event_navigated = ctx.wait_until(&share_event_navigated_expr, 5.0)?;
    if share_event_navigated {
        let value = ctx.evaluate(
            r#"(() => {
                const status = document.querySelector('#bookshelf-status');
                return {
                    pathname: location.pathname,
                    homeFound: document.querySelector('.home-page') !== null,
                    status: status ? status.textContent : '',
                    statusState: status ? status.getAttribute('data-state') : null
                };
            })()"#,
        )?;
        share_event_state = if value.truthy() {
            value
        } else {
            Json::obj(vec![])
        };
    }
    let share_event_detail = format!(
        "(readerMounted={}, navigated={}, state={})",
        Json::from_bool(share_reader_mounted).py_repr(),
        Json::from_bool(share_event_navigated).py_repr(),
        share_event_state.py_repr()
    );
    ctx.check(
        "openrustbooks:share-url イベントで本棚へ遷移し共有 URL を自動登録する",
        share_reader_mounted
            && share_event_navigated
            && share_event_state.as_object().is_some()
            && share_event_state.get_str("pathname") == Some("/")
            && share_event_state.get("homeFound").and_then(Json::as_bool) == Some(true)
            && share_event_state.get_str("statusState") == Some("ok")
            && share_event_state
                .get_str("status")
                .unwrap_or("")
                .contains("ブックマーク"),
        &share_event_detail,
    );
    ctx.evaluate("localStorage.clear()")?;

    let _ = fs::remove_file(&ctx.regression_epub);
    Ok(())
}
