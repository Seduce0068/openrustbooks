fn checks_7(ctx: &mut Ctx) -> Res<()> {
    fn pyb(value: bool) -> String {
        Json::from_bool(value).py_repr()
    }
    fn or_num(value: &Json, key: &str, default: f64) -> f64 {
        match value.get(key) {
            Some(item) if item.truthy() => item.as_f64().unwrap_or(default),
            _ => default,
        }
    }

    let port = ctx.port;

    // --- モバイル 390×844 タッチ検証ゲート --------------------------------
    // 実機相当のビューポートとタッチ入力で、コンソール例外・横溢れ・本文スクロール・
    // 集中モードの重なり・既定で無効なタップゾーンを検証する。
    ctx.send(
        "Emulation.setDeviceMetricsOverride",
        Json::obj(vec![
            ("width", Json::from_i64(390)),
            ("height", Json::from_i64(844)),
            ("deviceScaleFactor", Json::from_i64(1)),
            ("mobile", Json::from_bool(true)),
            ("screenWidth", Json::from_i64(390)),
            ("screenHeight", Json::from_i64(844)),
        ]),
    )?;
    ctx.send(
        "Emulation.setTouchEmulationEnabled",
        Json::obj(vec![
            ("enabled", Json::from_bool(true)),
            ("maxTouchPoints", Json::from_i64(1)),
        ]),
    )?;
    let mobile_probe_source = r##"(() => {
        window.__orbMobileErrors = [];
        window.__orbMobileCenterClicks = 0;
        const push = (kind, value) => {
            if (window.__orbMobileErrors.length < 50) {
                window.__orbMobileErrors.push(kind + ': ' + String(value));
            }
        };
        window.addEventListener('error', (e) => push('error', e.message || e.error));
        window.addEventListener('unhandledrejection', (e) => push('unhandledrejection', e.reason));
        const originalError = console.error;
        console.error = function (...args) {
            push('console.error', args.map(String).join(' '));
            return originalError.apply(console, args);
        };
    })();"##;
    let mobile_probe = ctx.send(
        "Page.addScriptToEvaluateOnNewDocument",
        Json::obj(vec![("source", Json::str(mobile_probe_source))]),
    )?;
    let mobile_probe_id = mobile_probe
        .get("result")
        .and_then(|r| r.get("identifier"))
        .cloned();

    let result: Res<()> = (|| {
        ctx.evaluate("localStorage.clear()")?;
        let synthetic_wnr_id = "wnr-e2e-synthetic-0001";
        let item_expr = format!(
            "(() => {{ const item = {{ id: {}, title: '合成モバイル作品', author: '合成著者', filename: 'synthetic-mobile.epub', positionKey: 'openrustbooks:position:bookshelf:wnr-e2e-synthetic-0001', favorite: false, tags: [], progressPercent: 0, lastOpenedAt: 0, addedAt: 0, chapterCount: 0 }}; localStorage.setItem('openrustbooks:bookshelf', JSON.stringify([item])); return true; }})()",
            js_string(synthetic_wnr_id)
        );
        ctx.evaluate(&item_expr)?;
        ctx.send(
            "Page.navigate",
            Json::obj(vec![(
                "url",
                Json::owned(format!(
                    "http://127.0.0.1:{}/reader/{}",
                    port, synthetic_wnr_id
                )),
            )]),
        )?;
        let wnr_reader_mounted =
            ctx.wait_until_default("document.querySelector('.reader-container') !== null")?;
        let wnr_header = {
            let value = ctx.evaluate(
                r##"(() => {
                const heading = document.querySelector('#reader-work-title');
                const header = document.querySelector('.reader-page .app-header');
                const style = heading ? getComputedStyle(heading) : null;
                return {
                    text: heading ? heading.textContent.trim() : null,
                    header: header ? header.textContent : '',
                    ellipsis: !!style
                        && style.textOverflow === 'ellipsis'
                        && style.whiteSpace === 'nowrap'
                };
            })()"##,
            )?;
            if value.truthy() {
                value
            } else {
                Json::obj(vec![])
            }
        };
        let wnr_header_text = wnr_header
            .get("header")
            .map(|value| value.py_str())
            .unwrap_or_default();
        ctx.check(
            "リーダー見出しに生の wnr- UUID が露出せず作品タイトルを表示する",
            wnr_reader_mounted
                && wnr_header.as_object().is_some()
                && wnr_header.get_str("text") == Some("合成モバイル作品")
                && !wnr_header_text.contains("wnr-")
                && !wnr_header_text.contains("Reader:")
                && wnr_header.get("ellipsis").and_then(Json::as_bool) == Some(true),
            &format!(
                "(mounted={}, header={})",
                pyb(wnr_reader_mounted),
                wnr_header.py_repr()
            ),
        );
        ctx.send(
            "Page.navigate",
            Json::obj(vec![(
                "url",
                Json::owned(format!("http://127.0.0.1:{}/reader/mobile-e2e", port)),
            )]),
        )?;
        let mobile_reader_mounted =
            ctx.wait_until_default("document.querySelector('.reader-container') !== null")?;
        let mut mobile_opened = false;
        let mut long_loaded = false;
        if mobile_reader_mounted {
            ctx.open_sample()?;
            mobile_opened = ctx.wait_until(
                "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
                10.0,
            )?;
            if mobile_opened {
                ctx.select_chapter(1)?;
                long_loaded = ctx.wait_until(
                    "document.querySelector('.reader-html')?.textContent.includes('filler paragraph 39')",
                    10.0,
                )?;
            }
        }

        let mobile_reading_metrics = {
            let value = ctx.evaluate(
                r##"(() => {
            const content = document.querySelector('.reader-content');
            const extra = document.querySelector('#reader-toolbar-extra');
            const toggle = document.querySelector('#reader-tools-toggle');
            const heading = document.querySelector('#reader-work-title');
            if (!content) return null;
            const rect = content.getBoundingClientRect();
            return {
                height: rect.height,
                width: rect.width,
                viewportHeight: window.innerHeight,
                ratio: window.innerHeight > 0 ? rect.height / window.innerHeight : 0,
                extraDisplay: extra ? getComputedStyle(extra).display : null,
                toolsExpanded: toggle ? toggle.getAttribute('aria-expanded') : null,
                headerTitle: heading ? heading.textContent.trim() : null,
            };
        })()"##,
            )?;
            if value.truthy() {
                value
            } else {
                Json::obj(vec![])
            }
        };
        ctx.check(
            "モバイル通常読書時に本文領域の高さが画面の 60% 以上ある",
            long_loaded
                && mobile_reading_metrics.as_object().is_some()
                && mobile_reading_metrics.get_f64("height", 0.0) >= 500.0
                && mobile_reading_metrics.get_f64("ratio", 0.0) >= 0.60
                && mobile_reading_metrics.get_str("extraDisplay") == Some("none")
                && mobile_reading_metrics.get_str("toolsExpanded") == Some("false")
                && mobile_reading_metrics.get_str("headerTitle") == Some("Sample Book"),
            &format!(
                "(loaded={}, metrics={})",
                pyb(long_loaded),
                mobile_reading_metrics.py_repr()
            ),
        );

        let mobile_overflow = {
            let value = ctx.evaluate(
                r##"(() => {
            const doc = document.documentElement;
            const content = document.querySelector('.reader-content');
            return {
                innerWidth: window.innerWidth,
                docClientWidth: doc ? doc.clientWidth : 0,
                docScrollWidth: doc ? doc.scrollWidth : 0,
                contentFound: !!content,
                contentClientWidth: content ? content.clientWidth : 0,
                contentScrollWidth: content ? content.scrollWidth : 0,
            };
        })()"##,
            )?;
            if value.truthy() {
                value
            } else {
                Json::obj(vec![])
            }
        };

        let mobile_scroll = ctx.evaluate(
            r##"(() => {
            const el = document.querySelector('.reader-content');
            if (!el) return null;
            const max = Math.max(0, el.scrollHeight - el.clientHeight);
            el.scrollTop = 0;
            const before = el.scrollTop;
            el.scrollTop = Math.min(80, max);
            const after = el.scrollTop;
            el.dispatchEvent(new Event('scroll', {bubbles: true}));
            return {
                max,
                before,
                after,
                scrollHeight: el.scrollHeight,
                clientHeight: el.clientHeight,
            };
        })()"##,
        )?;
        let mobile_scrollable = mobile_scroll.as_object().is_some()
            && mobile_scroll.get_f64("scrollHeight", 0.0)
                > mobile_scroll.get_f64("clientHeight", 0.0)
            && mobile_scroll.get_f64("after", 0.0) > 0.0;

        ctx.evaluate(
            r##"(() => {
            const el = document.querySelector('.reader-content');
            if (el) { el.scrollTop = 0; el.scrollLeft = 0; }
        })()"##,
        )?;
        sleep_secs(0.2);
        ctx.evaluate("document.querySelector('#reader-focus-mode')?.click()")?;
        let mobile_focus_on = ctx.wait_until(
            "document.querySelector('.reader-container')?.classList.contains('reader-focus') === true",
            5.0,
        )?;
        ctx.evaluate(
            "new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))",
        )?;
        let mobile_focus_geom = ctx.evaluate(
            r##"(() => {
            const exit = document.querySelector('.reader-focus-exit');
            const root = document.querySelector('.reader-html');
            if (!exit || !root) return null;
            const er = exit.getBoundingClientRect();
            const style = getComputedStyle(exit);
            let fr = null;
            const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
            let node = walker.nextNode();
            while (node) {
                if (node.textContent && node.textContent.trim()) {
                    const range = document.createRange();
                    range.selectNodeContents(node);
                    const rects = Array.from(range.getClientRects())
                        .filter((r) => r.width > 0 && r.height > 0);
                    if (rects.length > 0) {
                        const r = rects[0];
                        fr = {left: r.left, top: r.top, right: r.right, bottom: r.bottom};
                        break;
                    }
                }
                node = walker.nextNode();
            }
            if (!fr && root.firstElementChild) {
                const r = root.firstElementChild.getBoundingClientRect();
                fr = {left: r.left, top: r.top, right: r.right, bottom: r.bottom};
            }
            if (!fr) return null;
            const overlap = !(
                er.right <= fr.left || er.left >= fr.right
                || er.bottom <= fr.top || er.top >= fr.bottom
            );
            return {
                exitVisible: style.display !== 'none' && er.width > 0 && er.height > 0,
                exit: {left: er.left, top: er.top, right: er.right, bottom: er.bottom},
                firstLine: fr,
                overlap,
            };
        })()"##,
        )?;
        ctx.evaluate("document.querySelector('#reader-focus-exit')?.click()")?;
        let mobile_focus_off = ctx.wait_until(
            "document.querySelector('.reader-container')?.classList.contains('reader-focus') !== true",
            5.0,
        )?;

        let mobile_tap_default = {
            let value = ctx.evaluate(
                r##"(() => {
            const raw = JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}');
            const btn = document.querySelector('#reader-tap-zones');
            return {
                stored: Object.prototype.hasOwnProperty.call(raw, 'tapZonesEnabled')
                    ? raw.tapZonesEnabled : null,
                pressed: btn ? btn.getAttribute('aria-pressed') : null,
                text: btn ? btn.textContent.trim() : '',
            };
        })()"##,
            )?;
            if value.truthy() {
                value
            } else {
                Json::obj(vec![])
            }
        };
        let mobile_center = ctx.evaluate(
            r##"(() => {
            const el = document.querySelector('.reader-content');
            if (!el) return null;
            el.addEventListener('click', () => { window.__orbMobileCenterClicks += 1; }, true);
            const r = el.getBoundingClientRect();
            return {x: r.left + r.width / 2, y: r.top + r.height / 2};
        })()"##,
        )?;
        if mobile_center.as_object().is_some() {
            let center_x = mobile_center
                .get("x")
                .and_then(Json::as_f64)
                .unwrap_or(0.0);
            let center_y = mobile_center
                .get("y")
                .and_then(Json::as_f64)
                .unwrap_or(0.0);
            ctx.send(
                "Input.dispatchTouchEvent",
                Json::obj(vec![
                    ("type", Json::str("touchStart")),
                    (
                        "touchPoints",
                        Json::Arr(vec![Json::obj(vec![
                            ("x", Json::from_f64(center_x)),
                            ("y", Json::from_f64(center_y)),
                            ("id", Json::from_i64(1)),
                            ("radiusX", Json::from_i64(1)),
                            ("radiusY", Json::from_i64(1)),
                            ("force", Json::from_i64(1)),
                        ])]),
                    ),
                    ("modifiers", Json::from_i64(0)),
                ]),
            )?;
            ctx.send(
                "Input.dispatchTouchEvent",
                Json::obj(vec![
                    ("type", Json::str("touchEnd")),
                    ("touchPoints", Json::Arr(vec![])),
                    ("modifiers", Json::from_i64(0)),
                ]),
            )?;
            sleep_secs(0.3);
            let center_clicks = ctx.evaluate("window.__orbMobileCenterClicks ?? 0")?;
            if !center_clicks.truthy() {
                let fallback = format!(
                    "(() => {{ const el = document.querySelector('.reader-content'); if (!el) return; el.dispatchEvent(new MouseEvent('click', {{ bubbles: true, cancelable: true, clientX: {}, clientY: {}, view: window, }})); }})()",
                    json_number_literal(center_x),
                    json_number_literal(center_y)
                );
                ctx.evaluate(&fallback)?;
                sleep_secs(0.2);
            }
        }
        let mobile_tap_after = {
            let value = ctx.evaluate(
                r##"(() => ({
            focus: document.querySelector('.reader-container')?.classList.contains('reader-focus') || false,
            ariaPressed: document.querySelector('#reader-focus-mode')?.getAttribute('aria-pressed') ?? null,
        }))()"##,
            )?;
            if value.truthy() {
                value
            } else {
                Json::obj(vec![])
            }
        };
        ctx.evaluate("document.querySelector('#reader-mobile-toc-toggle')?.click()")?;
        let mobile_toc_open = ctx.wait_until(
            "document.querySelector('#reader-mobile-toc-toggle')?.getAttribute('aria-expanded') === 'true' && document.querySelector('#reader-toc-list')?.hidden === false && getComputedStyle(document.querySelector('.reader-sidebar')).display !== 'none'",
            5.0,
        )?;
        let mobile_toc_geom = {
            let value = ctx.evaluate(
                r##"(() => {
            const sidebar = document.querySelector('.reader-sidebar');
            const content = document.querySelector('.reader-content');
            if (!sidebar || !content) return null;
            const style = getComputedStyle(sidebar);
            const cr = content.getBoundingClientRect();
            const link = document.querySelector('.reader-toc-link[data-chapter-index="0"]');
            const lr = link ? link.getBoundingClientRect() : null;
            return {
                position: style.position,
                backgroundColor: style.backgroundColor,
                overflowY: style.overflowY,
                contentHeight: cr.height,
                linkCenter: lr
                    ? {x: lr.left + lr.width / 2, y: lr.top + lr.height / 2}
                    : null,
            };
        })()"##,
            )?;
            if value.truthy() {
                value
            } else {
                Json::obj(vec![])
            }
        };
        let mut mobile_toc_tapped = false;
        if mobile_toc_geom
            .get("linkCenter")
            .and_then(Json::as_object)
            .is_some()
        {
            let link_x = mobile_toc_geom
                .get("linkCenter")
                .and_then(|v| v.get("x"))
                .and_then(Json::as_f64)
                .unwrap_or(0.0);
            let link_y = mobile_toc_geom
                .get("linkCenter")
                .and_then(|v| v.get("y"))
                .and_then(Json::as_f64)
                .unwrap_or(0.0);
            ctx.send(
                "Input.dispatchTouchEvent",
                Json::obj(vec![
                    ("type", Json::str("touchStart")),
                    (
                        "touchPoints",
                        Json::Arr(vec![Json::obj(vec![
                            ("x", Json::from_f64(link_x)),
                            ("y", Json::from_f64(link_y)),
                            ("id", Json::from_i64(1)),
                            ("radiusX", Json::from_i64(1)),
                            ("radiusY", Json::from_i64(1)),
                            ("force", Json::from_i64(1)),
                        ])]),
                    ),
                    ("modifiers", Json::from_i64(0)),
                ]),
            )?;
            ctx.send(
                "Input.dispatchTouchEvent",
                Json::obj(vec![
                    ("type", Json::str("touchEnd")),
                    ("touchPoints", Json::Arr(vec![])),
                    ("modifiers", Json::from_i64(0)),
                ]),
            )?;
            mobile_toc_tapped = ctx.wait_until(
                "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.') && document.querySelector('#reader-chapter-select')?.value === '0'",
                3.0,
            )?;
        }
        if !mobile_toc_tapped {
            ctx.evaluate(
                r##"document.querySelector('.reader-toc-link[data-chapter-index="0"]')?.click()"##,
            )?;
            mobile_toc_tapped = ctx.wait_until(
                "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.') && document.querySelector('#reader-chapter-select')?.value === '0'",
                5.0,
            )?;
        }
        let mobile_toc_auto_closed = ctx.wait_until(
            "document.querySelector('#reader-mobile-toc-toggle')?.getAttribute('aria-expanded') === 'false' && document.querySelector('#reader-toc-list')?.hidden === true && getComputedStyle(document.querySelector('.reader-sidebar')).display === 'none'",
            5.0,
        )?;
        let mobile_after_toc = {
            let value = ctx.evaluate(
                r##"(() => {
            const content = document.querySelector('.reader-content');
            const sidebar = document.querySelector('.reader-sidebar');
            if (!content || !sidebar) return null;
            const rect = content.getBoundingClientRect();
            return {
                height: rect.height,
                width: rect.width,
                sidebarDisplay: getComputedStyle(sidebar).display,
                viewportHeight: window.innerHeight,
            };
        })()"##,
            )?;
            if value.truthy() {
                value
            } else {
                Json::obj(vec![])
            }
        };
        ctx.check(
            "モバイルで目次を開いて章をタップすると目次が自動で閉じる",
            mobile_toc_open && mobile_toc_tapped && mobile_toc_auto_closed,
            &format!(
                "(open={}, tapped={}, closed={}, geom={})",
                pyb(mobile_toc_open),
                pyb(mobile_toc_tapped),
                pyb(mobile_toc_auto_closed),
                mobile_toc_geom.py_repr()
            ),
        );
        let mobile_toc_bg = mobile_toc_geom
            .get("backgroundColor")
            .map(|value| value.py_str())
            .unwrap_or_default();
        let after_viewport_height = match mobile_after_toc.get("viewportHeight") {
            Some(value) if value.truthy() => value.as_f64().unwrap_or(844.0),
            _ => 844.0,
        };
        ctx.check(
            "モバイルで目次を開いても本文エリアが潰れず表示される",
            mobile_toc_open
                && mobile_toc_geom.as_object().is_some()
                && matches!(
                    mobile_toc_geom.get_str("position"),
                    Some("absolute") | Some("fixed")
                )
                && !matches!(
                    mobile_toc_bg.as_str(),
                    "rgba(0, 0, 0, 0)" | "transparent" | ""
                )
                && matches!(
                    mobile_toc_geom.get_str("overflowY"),
                    Some("auto") | Some("scroll")
                )
                && mobile_toc_geom.get_f64("contentHeight", 0.0) >= 500.0
                && mobile_after_toc.as_object().is_some()
                && mobile_after_toc.get_str("sidebarDisplay") == Some("none")
                && mobile_after_toc.get_f64("height", 0.0) >= 500.0
                && mobile_after_toc.get_f64("height", 0.0) >= 0.60 * after_viewport_height,
            &format!(
                "(geom={}, after={})",
                mobile_toc_geom.py_repr(),
                mobile_after_toc.py_repr()
            ),
        );
        let mobile_errors = ctx.evaluate(
            "Array.isArray(window.__orbMobileErrors) ? window.__orbMobileErrors : ['probe missing']",
        )?;
        ctx.check(
            "モバイル 390×844 でコンソールエラー・未処理例外がない",
            mobile_errors.as_array().is_some()
                && mobile_errors
                    .as_array()
                    .map(|items| items.is_empty())
                    .unwrap_or(false),
            &format!("(errors={})", mobile_errors.py_repr()),
        );
        ctx.check(
            "モバイル 390×844 で水平オーバーフローがない",
            mobile_reader_mounted
                && mobile_overflow
                    .get("innerWidth")
                    .map(|value| value.as_f64() == Some(390.0))
                    .unwrap_or(false)
                && mobile_overflow.get_f64("docScrollWidth", 1.0)
                    <= mobile_overflow.get_f64("docClientWidth", 0.0)
                && mobile_overflow
                    .get("contentFound")
                    .and_then(Json::as_bool)
                    == Some(true)
                && mobile_overflow.get_f64("contentScrollWidth", 1.0)
                    <= mobile_overflow.get_f64("contentClientWidth", 0.0),
            &format!(
                "(mounted={}, overflow={})",
                pyb(mobile_reader_mounted),
                mobile_overflow.py_repr()
            ),
        );
        ctx.check(
            "モバイル 390×844 で本文領域がスクロール可能",
            mobile_opened && long_loaded && mobile_scrollable,
            &format!(
                "(opened={}, long={}, scroll={})",
                pyb(mobile_opened),
                pyb(long_loaded),
                mobile_scroll.py_repr()
            ),
        );
        ctx.check(
            "モバイル集中モードで終了ボタンと本文先頭行が重ならない",
            mobile_focus_on
                && mobile_focus_geom.as_object().is_some()
                && mobile_focus_geom.get("exitVisible").and_then(Json::as_bool) == Some(true)
                && mobile_focus_geom.get("overlap").and_then(Json::as_bool) == Some(false),
            &format!(
                "(focus={}, geometry={})",
                pyb(mobile_focus_on),
                mobile_focus_geom.py_repr()
            ),
        );
        let stored_default_ok = match mobile_tap_default.get("stored") {
            None => true,
            Some(Json::Null) => true,
            Some(Json::Bool(false)) => true,
            Some(Json::Num(n)) => *n == 0.0,
            _ => false,
        };
        let tap_text = mobile_tap_default
            .get("text")
            .map(|value| value.py_str())
            .unwrap_or_default();
        ctx.check(
            "モバイルでタップゾーン既定 off かつ中央タップで集中モードにならない",
            mobile_focus_off
                && stored_default_ok
                && mobile_tap_default.get_str("pressed") == Some("false")
                && tap_text.contains("off")
                && mobile_tap_after.get("focus").and_then(Json::as_bool) == Some(false),
            &format!(
                "(tapDefault={}, after={})",
                mobile_tap_default.py_repr(),
                mobile_tap_after.py_repr()
            ),
        );
        Ok(())
    })();
    if let Some(identifier) = mobile_probe_id {
        if identifier.truthy() {
            ctx.send(
                "Page.removeScriptToEvaluateOnNewDocument",
                Json::obj(vec![("identifier", identifier)]),
            )?;
        }
    }
    result?;

    // --- Batch 3 モバイル本棚（本棚ファースト）とハンバーガーメニュー ----------
    ctx.send(
        "Page.navigate",
        Json::obj(vec![(
            "url",
            Json::owned(format!("http://127.0.0.1:{}/", port)),
        )]),
    )?;
    let mobile_home_mounted =
        ctx.wait_until_default("document.querySelector('.home-page') !== null")?;
    let mobile_home_books = ctx.evaluate("document.querySelectorAll('.bookshelf-card').length")?;
    let mobile_bookshelf_state = {
        let value = ctx.evaluate(
            r##"(() => {
        const panel = document.querySelector('#bookshelf-import-panel');
        const toggle = document.querySelector('#bookshelf-import-toggle');
        const card = document.querySelector('.bookshelf-card');
        const rect = card ? card.getBoundingClientRect() : null;
        return {
            panelFound: !!panel,
            panelHidden: panel
                ? (panel.hidden || getComputedStyle(panel).display === 'none')
                : null,
            toggleFound: !!toggle,
            toggleExpanded: toggle ? toggle.getAttribute('aria-expanded') : null,
            toggleText: toggle ? toggle.textContent.trim() : null,
            cardFound: !!card,
            cardTop: rect ? rect.top : null,
            cardBottom: rect ? rect.bottom : null,
            cardWidth: rect ? rect.width : null,
            cardHeight: rect ? rect.height : null,
            innerHeight: window.innerHeight,
            docScrollWidth: document.documentElement.scrollWidth,
            docClientWidth: document.documentElement.clientWidth,
        };
    })()"##,
        )?;
        if value.truthy() {
            value
        } else {
            Json::obj(vec![])
        }
    };
    ctx.evaluate("document.querySelector('#bookshelf-import-toggle')?.click()")?;
    let mobile_import_expanded = ctx.wait_until(
        "document.querySelector('#bookshelf-import-panel')?.hidden === false && document.querySelector('#bookshelf-import-toggle')?.getAttribute('aria-expanded') === 'true'",
        3.0,
    )?;
    ctx.evaluate("document.querySelector('#bookshelf-import-toggle')?.click()")?;
    let mobile_import_collapsed = ctx.wait_until(
        "document.querySelector('#bookshelf-import-panel')?.hidden === true && document.querySelector('#bookshelf-import-toggle')?.getAttribute('aria-expanded') === 'false'",
        3.0,
    )?;
    ctx.check(
        "モバイル本棚は書籍があるときインポート操作を既定で折りたたむ",
        mobile_home_mounted
            && mobile_home_books
                .as_f64()
                .map(|count| count >= 1.0)
                .unwrap_or(false)
            && mobile_bookshelf_state
                .get("panelFound")
                .and_then(Json::as_bool)
                == Some(true)
            && mobile_bookshelf_state
                .get("panelHidden")
                .and_then(Json::as_bool)
                .is_some()
            && mobile_bookshelf_state
                .get("panelHidden")
                .and_then(Json::as_bool)
                == Some(true)
            && mobile_bookshelf_state
                .get("toggleFound")
                .and_then(Json::as_bool)
                == Some(true)
            && mobile_bookshelf_state.get_str("toggleText") == Some("+ 取り込み・追加")
            && mobile_bookshelf_state.get_str("toggleExpanded") == Some("false")
            && mobile_import_expanded
            && mobile_import_collapsed,
        &format!(
            "(books={}, state={}, expanded={}, collapsed={})",
            mobile_home_books.py_repr(),
            mobile_bookshelf_state.py_repr(),
            pyb(mobile_import_expanded),
            pyb(mobile_import_collapsed)
        ),
    );
    ctx.check(
        "モバイル本棚のファーストビューに書籍カードが表示される",
        mobile_home_mounted
            && mobile_bookshelf_state
                .get("cardFound")
                .and_then(Json::as_bool)
                == Some(true)
            && or_num(&mobile_bookshelf_state, "cardWidth", 0.0) > 0.0
            && or_num(&mobile_bookshelf_state, "cardHeight", 0.0) > 0.0
            && or_num(&mobile_bookshelf_state, "cardTop", -1.0) >= 0.0
            && or_num(&mobile_bookshelf_state, "cardTop", 9999.0)
                < or_num(&mobile_bookshelf_state, "innerHeight", 0.0) - 40.0
            && or_num(&mobile_bookshelf_state, "cardBottom", 0.0) > 0.0
            && or_num(&mobile_bookshelf_state, "docScrollWidth", 1.0)
                <= or_num(&mobile_bookshelf_state, "docClientWidth", 0.0),
        &format!("(state={})", mobile_bookshelf_state.py_repr()),
    );

    let mobile_menu_initial = {
        let value = ctx.evaluate(
            r##"(() => {
        const toggle = document.querySelector('#mobile-menu-toggle');
        const drawer = document.querySelector('#mobile-nav-drawer');
        if (!toggle || !drawer) return null;
        const toggleStyle = getComputedStyle(toggle);
        const drawerStyle = getComputedStyle(drawer);
        return {
            toggleVisible: toggleStyle.display !== 'none',
            expanded: toggle.getAttribute('aria-expanded'),
            label: toggle.getAttribute('aria-label'),
            drawerVisible:
                drawerStyle.display !== 'none' && drawerStyle.visibility !== 'hidden',
            links: Array.from(drawer.querySelectorAll('a')).map((a) => ({
                href: a.getAttribute('href'),
                text: a.textContent.trim(),
            })),
        };
    })()"##,
        )?;
        if value.truthy() {
            value
        } else {
            Json::obj(vec![])
        }
    };
    let menu_expected_links = [
        ("/", "ホーム（本棚）"),
        ("/settings", "設定"),
        ("/about", "このアプリについて"),
        ("/reader/sample", "リーダー（サンプル）"),
        ("/editor/sample", "エディター（サンプル）"),
    ];
    let menu_initial_links: Vec<Json> = mobile_menu_initial
        .get("links")
        .and_then(Json::as_array)
        .map(|items| items.to_vec())
        .unwrap_or_default();
    let menu_links_ok = menu_expected_links.iter().all(|(href, text)| {
        menu_initial_links.iter().any(|link| {
            link.as_object().is_some()
                && link.get_str("href") == Some(*href)
                && link.get_str("text") == Some(*text)
        })
    });
    let mut menu_opened = false;
    let mut menu_open_layout = Json::obj(vec![]);
    let mut menu_links_rendered = false;
    let mut menu_close_button_closed = false;
    let mut menu_overlay_closed = false;
    let mut menu_escape_closed = false;
    if mobile_menu_initial.as_object().is_some()
        && mobile_menu_initial
            .get("toggleVisible")
            .map(|value| value.truthy())
            .unwrap_or(false)
    {
        ctx.evaluate("document.querySelector('#mobile-menu-toggle')?.click()")?;
        menu_opened = ctx.wait_until(
            "document.querySelector('#mobile-menu-toggle')?.getAttribute('aria-expanded') === 'true' && getComputedStyle(document.querySelector('#mobile-nav-drawer')).visibility === 'visible'",
            3.0,
        )?;
        menu_open_layout = {
            let value = ctx.evaluate(
                r##"(() => {
            const nav = document.querySelector('#mobile-nav-drawer .mobile-nav-links');
            if (!nav) return null;
            return {
                display: getComputedStyle(nav).display,
                links: Array.from(nav.querySelectorAll('a')).map((a) => {
                    const rect = a.getBoundingClientRect();
                    return {
                        href: a.getAttribute('href'),
                        text: a.textContent.trim(),
                        width: rect.width,
                        height: rect.height,
                    };
                }),
            };
        })()"##,
            )?;
            if value.truthy() {
                value
            } else {
                Json::obj(vec![])
            }
        };
        let menu_layout_display_ok = match menu_open_layout.get("display") {
            None | Some(Json::Null) => false,
            Some(value) => value.as_str() != Some("none"),
        };
        let menu_layout_links: Vec<Json> = menu_open_layout
            .get("links")
            .and_then(Json::as_array)
            .map(|items| items.to_vec())
            .unwrap_or_default();
        menu_links_rendered = menu_open_layout.as_object().is_some()
            && menu_layout_display_ok
            && menu_expected_links.iter().all(|(href, text)| {
                menu_layout_links.iter().any(|link| {
                    link.as_object().is_some()
                        && link.get_str("href") == Some(*href)
                        && link.get_str("text") == Some(*text)
                        && or_num(link, "width", 0.0) > 0.0
                        && or_num(link, "height", 0.0) > 0.0
                })
            });
        ctx.evaluate("document.querySelector('#mobile-menu-close')?.click()")?;
        menu_close_button_closed = ctx.wait_until(
            "document.querySelector('#mobile-menu-toggle')?.getAttribute('aria-expanded') === 'false' && getComputedStyle(document.querySelector('#mobile-nav-drawer')).visibility === 'hidden'",
            3.0,
        )?;
        ctx.evaluate("document.querySelector('#mobile-menu-toggle')?.click()")?;
        ctx.wait_until(
            "document.querySelector('#mobile-menu-toggle')?.getAttribute('aria-expanded') === 'true'",
            3.0,
        )?;
        ctx.evaluate("document.querySelector('#mobile-nav-overlay')?.click()")?;
        menu_overlay_closed = ctx.wait_until(
            "document.querySelector('#mobile-menu-toggle')?.getAttribute('aria-expanded') === 'false' && getComputedStyle(document.querySelector('#mobile-nav-drawer')).visibility === 'hidden'",
            3.0,
        )?;
        ctx.evaluate("document.querySelector('#mobile-menu-toggle')?.click()")?;
        ctx.wait_until(
            "document.querySelector('#mobile-menu-toggle')?.getAttribute('aria-expanded') === 'true'",
            3.0,
        )?;
        key_plain(ctx, "Escape")?;
        menu_escape_closed = ctx.wait_until(
            "document.querySelector('#mobile-menu-toggle')?.getAttribute('aria-expanded') === 'false' && getComputedStyle(document.querySelector('#mobile-nav-drawer')).visibility === 'hidden'",
            3.0,
        )?;
    }
    ctx.check(
        "モバイルでハンバーガーメニューが開閉できる",
        mobile_home_mounted
            && mobile_menu_initial.as_object().is_some()
            && mobile_menu_initial
                .get("toggleVisible")
                .and_then(Json::as_bool)
                == Some(true)
            && mobile_menu_initial.get_str("label") == Some("メニューを開く")
            && mobile_menu_initial.get_str("expanded") == Some("false")
            && mobile_menu_initial
                .get("drawerVisible")
                .and_then(Json::as_bool)
                == Some(false)
            && menu_links_ok
            && menu_opened
            && menu_links_rendered
            && menu_close_button_closed
            && menu_overlay_closed
            && menu_escape_closed,
        &format!(
            "(initial={}, linksOk={}, openLayout={}, linksRendered={}, opened={}, close={}, overlay={}, escape={})",
            mobile_menu_initial.py_repr(),
            pyb(menu_links_ok),
            menu_open_layout.py_repr(),
            pyb(menu_links_rendered),
            pyb(menu_opened),
            pyb(menu_close_button_closed),
            pyb(menu_overlay_closed),
            pyb(menu_escape_closed)
        ),
    );

    // 以降の About チェックへ影響しないよう emulation を戻す。
    ctx.send(
        "Emulation.setTouchEmulationEnabled",
        Json::obj(vec![("enabled", Json::from_bool(false))]),
    )?;
    ctx.send_no_params("Emulation.clearDeviceMetricsOverride")?;

    // About 画面: ライセンスが AGPL-3.0-or-later で、対応形式が「実装済み / 設計段階」に
    // 分けて表示されることを確認する。エディタ画面チェックの直後に遷移する最後の
    // チェックなので、後続の画面状態に影響しない（元の画面へ戻る遷移は不要）。
    ctx.send(
        "Page.navigate",
        Json::obj(vec![(
            "url",
            Json::owned(format!("http://127.0.0.1:{}/about", port)),
        )]),
    )?;
    let about_mounted =
        ctx.wait_until_default("document.querySelector('.about-page') !== null")?;
    let about_lines = ctx.evaluate(
        "Array.from(document.querySelectorAll('.about-page .about-content p')).map((el) => el.textContent.trim())",
    )?;
    let expected_about_lines = [
        "EPUB reading: available",
        "TXT / Markdown / PDF / ZIP: planned",
        "License: AGPL-3.0-or-later",
    ];
    let about_lines_list: Vec<String> = about_lines
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Json::as_str)
                .map(|line| line.to_string())
                .collect()
        })
        .unwrap_or_default();
    let about_expected_ok = expected_about_lines
        .iter()
        .all(|line| about_lines_list.iter().any(|actual| actual.as_str() == *line));
    ctx.check(
        "About 画面に正しいライセンスと対応形式が表示される",
        about_mounted
            && about_lines.as_array().is_some()
            && about_expected_ok
            && !about_lines_list
                .iter()
                .any(|line| line.as_str() == "License: MIT")
            && !about_lines_list
                .iter()
                .any(|line| line.as_str() == "Supports: EPUB, PDF, Markdown, TXT, ZIP"),
        &format!(
            "(mounted={}, lines={})",
            pyb(about_mounted),
            about_lines.py_repr()
        ),
    );
    ctx.check(
        "About に iOS のホーム画面追加手順が表示される",
        about_mounted
            && about_lines.as_array().is_some()
            && about_lines_list.iter().any(|line| {
                line.contains("Safari") && line.contains("ホーム画面に追加")
            }),
        &format!(
            "(mounted={}, lines={})",
            pyb(about_mounted),
            about_lines.py_repr()
        ),
    );

    Ok(())
}
