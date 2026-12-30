fn checks_8(ctx: &mut Ctx) -> Res<()> {
    // --- 敵対的 UI 見切れ・スクロール回帰ゲート ------------------------------
    // 合成データのみを使い、横画面・縦書き・モバイルヘッダー・集中モード・
    // デスクトップ本文高さ＆目次単一スクロールを実測する。
    let regression_epub = ctx.regression_epub.clone();
    fs::write(&regression_epub, build_sample_regression())
        .map_err(|e| format!("regression.epub を書き込めません: {}", e))?;
    let pyb = |b: bool| if b { "True" } else { "False" };

    let _ = ctx.evaluate("localStorage.clear()")?;
    set_regression_viewport(ctx, 1280, 900, false)?;
    let port = ctx.port;
    ctx.send(
        "Page.navigate",
        Json::obj(vec![(
            "url",
            Json::owned(format!(
                "http://127.0.0.1:{}/reader/regression-e2e",
                port
            )),
        )]),
    )?;
    let regression_mounted = ctx.wait_until_default(
        "document.querySelector('.reader-container') !== null",
    )?;
    let regression_opened = if regression_mounted {
        ctx.open_sample_file(&regression_epub)?
    } else {
        false
    };
    let regression_ready = if regression_opened {
        ctx.wait_until(
            "document.querySelector('.reader-html')?.textContent.includes('PARA-001') && document.querySelectorAll('#reader-chapter-select option').length === 30",
            15.0,
        )?
    } else {
        false
    };
    sleep_secs(0.5);

    let desktop_metrics = {
        let v = ctx.evaluate(
            r#"(() => {
        const content = document.querySelector('.reader-content');
        const container = document.querySelector('.reader-container');
        if (!content || !container) return null;
        const r = content.getBoundingClientRect();
        const cr = container.getBoundingClientRect();
        return {
            height: r.height,
            visibleHeight: Math.max(0, Math.min(r.bottom, innerHeight) - Math.max(r.top, 0)),
            containerInViewport: cr.top >= -1 && cr.bottom <= innerHeight + 1,
            innerHeight: innerHeight,
        };
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    ctx.check(
        "デスクトップ 1280×900 で本文高さが 520px 以上ある",
        regression_ready
            && desktop_metrics.as_object().is_some()
            && desktop_metrics.get_f64("height", 0.0) >= 520.0
            && desktop_metrics.get_bool("containerInViewport", false),
        &format!(
            "(ready={}, metrics={})",
            pyb(regression_ready),
            desktop_metrics.py_repr()
        ),
    );

    let _ = ctx.evaluate("document.querySelector('#reader-toc-toggle')?.click()")?;
    let toc_open_regression = ctx.wait_until(
        "document.querySelector('#reader-toc-list')?.hidden === false && getComputedStyle(document.querySelector('.reader-sidebar')).display !== 'none'",
        4.0,
    )?;
    sleep_secs(0.2);
    let toc_before = {
        let v = ctx.evaluate(
            r#"(() => {
        const list = document.querySelector('#reader-toc-list');
        const sidebar = document.querySelector('.reader-sidebar');
        if (!list || !sidebar) return null;
        const lr = list.getBoundingClientRect();
        return {
            links: document.querySelectorAll('.reader-toc-link').length,
            sidebarOverflowY: getComputedStyle(sidebar).overflowY,
            sidebarScrollHeight: sidebar.scrollHeight,
            sidebarClientHeight: sidebar.clientHeight,
            sidebarScrollTop: sidebar.scrollTop,
            listScrollHeight: list.scrollHeight,
            listClientHeight: list.clientHeight,
            listScrollTop: list.scrollTop,
            center: {x: lr.left + lr.width / 2, y: lr.top + lr.height / 2},
        };
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    if toc_before.get("center").and_then(Json::as_object).is_some() {
        let center = toc_before.get("center").unwrap();
        let x = center.get("x").cloned().unwrap_or(Json::Null);
        let y = center.get("y").cloned().unwrap_or(Json::Null);
        ctx.send(
            "Input.dispatchMouseEvent",
            Json::obj(vec![
                ("type", Json::str("mouseWheel")),
                ("x", x),
                ("y", y),
                ("deltaX", Json::from_i64(0)),
                ("deltaY", Json::from_i64(600)),
                ("modifiers", Json::from_i64(0)),
                ("pointerType", Json::str("mouse")),
            ]),
        )?;
        sleep_secs(0.25);
    }
    let toc_after = {
        let v = ctx.evaluate(
            r#"(() => {
        const list = document.querySelector('#reader-toc-list');
        const sidebar = document.querySelector('.reader-sidebar');
        if (!list || !sidebar) return null;
        return {
            sidebarScrollTop: sidebar.scrollTop,
            listScrollTop: list.scrollTop,
        };
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    ctx.check(
        "デスクトップ目次が単一スクロール（外側は固定・内側リストのみスクロール）で動作する",
        toc_open_regression
            && toc_before.get("links").and_then(Json::as_f64) == Some(30.0)
            && toc_before.get_str("sidebarOverflowY") == Some("hidden")
            && toc_before.get_f64("sidebarScrollHeight", 0.0)
                <= toc_before.get_f64("sidebarClientHeight", 0.0) + 2.0
            && toc_before.get_f64("listScrollHeight", 0.0)
                > toc_before.get_f64("listClientHeight", 0.0) + 2.0
            && toc_after.get_f64("listScrollTop", 0.0)
                > toc_before.get_f64("listScrollTop", 0.0) + 1.0
            && toc_after.get("sidebarScrollTop").and_then(Json::as_f64) == Some(0.0),
        &format!(
            "(open={}, before={}, after={})",
            pyb(toc_open_regression),
            toc_before.py_repr(),
            toc_after.py_repr()
        ),
    );
    let _ = ctx.evaluate("document.querySelector('#reader-toc-toggle')?.click()")?;

    set_regression_viewport(ctx, 844, 390, true)?;
    let _ = ctx.evaluate(
        r#"(() => {
        const c = document.querySelector('.reader-content');
        if (c) { c.scrollTop = 0; c.scrollLeft = 0; c.dispatchEvent(new Event('scroll', {bubbles: true})); }
    })()"#,
    )?;
    sleep_secs(0.3);
    let landscape_metrics = {
        let v = ctx.evaluate(
            r#"(() => {
        const content = document.querySelector('.reader-content');
        const container = document.querySelector('.reader-container');
        if (!content || !container) return null;
        const r = content.getBoundingClientRect();
        const cr = container.getBoundingClientRect();
        return {
            visibleHeight: Math.max(0, Math.min(r.bottom, innerHeight) - Math.max(r.top, 0)),
            containerInViewport: cr.top >= -1 && cr.bottom <= innerHeight + 1,
            toolbarExtraDisplay: getComputedStyle(document.querySelector('#reader-toolbar-extra')).display,
            innerHeight: innerHeight,
        };
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    ctx.check(
        "横画面 844×390 で本文可視高さが 180px 以上ある",
        landscape_metrics.as_object().is_some()
            && landscape_metrics.get_f64("visibleHeight", 0.0) >= 180.0
            && landscape_metrics.get_bool("containerInViewport", false)
            && landscape_metrics.get_str("toolbarExtraDisplay") == Some("none"),
        &format!("(metrics={})", landscape_metrics.py_repr()),
    );

    let mut landscape_bottom = Json::obj(vec![]);
    for _ in 0..120 {
        let state = ctx.evaluate(
            r#"(() => {
            const c = document.querySelector('.reader-content');
            if (!c) return null;
            const r = c.getBoundingClientRect();
            const left = Math.max(0, r.left);
            const right = Math.min(innerWidth, r.right);
            const top = Math.max(0, r.top);
            const bottom = Math.min(innerHeight, r.bottom);
            return {
                scrollTop: c.scrollTop,
                maxTop: Math.max(0, c.scrollHeight - c.clientHeight),
                left, right, top, bottom,
            };
        })()"#,
        )?;
        if state.as_object().is_none()
            || state.get_f64("right", 0.0) - state.get_f64("left", 0.0) < 8.0
        {
            landscape_bottom = if state.truthy() {
                state
            } else {
                Json::obj(vec![])
            };
            break;
        }
        let top = state.get_f64("top", 0.0);
        let bottom = state.get_f64("bottom", 0.0);
        if bottom - top < 8.0 {
            landscape_bottom = state;
            break;
        }
        let scroll_top = state.get_f64("scrollTop", 0.0);
        let max_top = state.get_f64("maxTop", 0.0);
        if scroll_top >= max_top - 2.0 {
            landscape_bottom = state;
            break;
        }
        let span = (bottom - top - 8.0).min((30.0_f64).max((bottom - top) * 0.7));
        let cx = (state.get_f64("left", 0.0) + state.get_f64("right", 0.0)) / 2.0;
        let cy = (top + bottom) / 2.0;
        regression_dispatch_touch_swipe(
            ctx,
            cx,
            (bottom - 4.0).min(cy + span / 2.0),
            cx,
            (top + 4.0).max(cy - span / 2.0),
            5,
            0.08,
        )?;
    }
    sleep_secs(0.15);
    let landscape_end = {
        let v = ctx.evaluate(
            r#"(() => {
        const c = document.querySelector('.reader-content');
        if (!c) return null;
        const cr = c.getBoundingClientRect();
        const marker = document.querySelector('#marker-060');
        const para = document.querySelector('#p-060');
        const fully = (el) => {
            if (!el) return false;
            const r = el.getBoundingClientRect();
            return r.top >= Math.max(cr.top, 0) - 1 && r.bottom <= Math.min(cr.bottom, innerHeight) + 1
                && r.left >= Math.max(cr.left, 0) - 1 && r.right <= Math.min(cr.right, innerWidth) + 1;
        };
        return {
            scrollTop: c.scrollTop,
            maxTop: Math.max(0, c.scrollHeight - c.clientHeight),
            marker060Visible: fully(marker),
            paragraph060Visible: fully(para),
        };
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    ctx.check(
        "横画面 844×390 で実スクロールにより末尾 PARA-060 に到達できる",
        landscape_end.as_object().is_some()
            && landscape_end.get_f64("maxTop", 0.0) > 1.0
            && landscape_end.get_f64("scrollTop", 0.0)
                >= landscape_end.get_f64("maxTop", 0.0) - 2.0
            && landscape_end.get_bool("marker060Visible", false)
            && landscape_end.get_bool("paragraph060Visible", false),
        &format!(
            "(end={}, loop={})",
            landscape_end.py_repr(),
            landscape_bottom.py_repr()
        ),
    );

    set_regression_viewport(ctx, 390, 844, true)?;
    let _ = ctx.evaluate("document.querySelector('#reader-writing-mode')?.click()")?;
    let vertical_toggled = ctx.wait_until(
        "document.querySelector('.reader-container')?.classList.contains('reader-vertical') === true",
        4.0,
    )?;
    sleep_secs(0.25);
    let _ = ctx.reload_reader()?;
    let _ = ctx.open_sample_file(&regression_epub)?;
    let vertical_loaded = ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('PARA-001')",
        15.0,
    )?;
    sleep_secs(0.5);
    let vertical_initial = {
        let v = ctx.evaluate(
            r#"(() => {
        const c = document.querySelector('.reader-content');
        const marker = document.querySelector('#marker-001');
        const para = document.querySelector('#p-001');
        if (!c || !marker || !para) return null;
        const cr = c.getBoundingClientRect();
        const fully = (el) => {
            const r = el.getBoundingClientRect();
            return r.left >= Math.max(cr.left, 0) - 1 && r.right <= Math.min(cr.right, innerWidth) + 1
                && r.top >= Math.max(cr.top, 0) - 1 && r.bottom <= Math.min(cr.bottom, innerHeight) + 1;
        };
        return {
            verticalClass: document.querySelector('.reader-container')?.classList.contains('reader-vertical') === true,
            writingMode: getComputedStyle(c).writingMode,
            scrollLeft: c.scrollLeft,
            maxAbs: Math.max(0, c.scrollWidth - c.clientWidth),
            markerVisible: fully(marker),
            paragraphVisible: fully(para),
        };
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    ctx.check(
        "縦書き初期表示で冒頭 PARA-001 が右端に完全表示される",
        vertical_toggled
            && vertical_loaded
            && vertical_initial.get_bool("verticalClass", false)
            && vertical_initial
                .get_str("writingMode")
                .map_or(false, |s| s.contains("vertical"))
            && vertical_initial.get("scrollLeft").and_then(Json::as_f64) == Some(0.0)
            && vertical_initial.get_f64("maxAbs", 0.0) > 2.0
            && vertical_initial.get_bool("markerVisible", false)
            && vertical_initial.get_bool("paragraphVisible", false),
        &format!(
            "(toggled={}, loaded={}, initial={})",
            pyb(vertical_toggled),
            pyb(vertical_loaded),
            vertical_initial.py_repr()
        ),
    );

    let vertical_wheel_before = {
        let v = ctx.evaluate(
            r#"(() => {
        const c = document.querySelector('.reader-content');
        if (!c) return null;
        const r = c.getBoundingClientRect();
        return {
            scrollLeft: c.scrollLeft,
            scrollTop: c.scrollTop,
            x: (Math.max(0, r.left) + Math.min(innerWidth, r.right)) / 2,
            y: (Math.max(0, r.top) + Math.min(innerHeight, r.bottom)) / 2,
        };
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    if vertical_wheel_before.as_object().is_some() {
        let x = vertical_wheel_before
            .get("x")
            .cloned()
            .unwrap_or(Json::Null);
        let y = vertical_wheel_before
            .get("y")
            .cloned()
            .unwrap_or(Json::Null);
        ctx.send(
            "Input.dispatchMouseEvent",
            Json::obj(vec![
                ("type", Json::str("mouseWheel")),
                ("x", x),
                ("y", y),
                ("deltaX", Json::from_i64(0)),
                ("deltaY", Json::from_i64(400)),
                ("modifiers", Json::from_i64(0)),
                ("pointerType", Json::str("mouse")),
            ]),
        )?;
        sleep_secs(0.25);
    }
    let vertical_wheel_after = {
        let v = ctx.evaluate(
            r#"(() => {
        const c = document.querySelector('.reader-content');
        if (!c) return null;
        return {scrollLeft: c.scrollLeft, scrollTop: c.scrollTop};
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    ctx.check(
        "縦書きで縦ホイール（deltaY）が読み進め方向（右→左）へ横スクロールする",
        vertical_wheel_before.as_object().is_some()
            && vertical_wheel_after.as_object().is_some()
            && vertical_wheel_after.get_f64("scrollLeft", 0.0)
                <= vertical_wheel_before.get_f64("scrollLeft", 0.0) - 2.0
            && (vertical_wheel_after.get_f64("scrollLeft", 0.0)
                - vertical_wheel_before.get_f64("scrollLeft", 0.0))
                .abs()
                > 1.0
            && vertical_wheel_after.get_f64("scrollTop", 0.0).abs() <= 1.0,
        &format!(
            "(before={}, after={})",
            vertical_wheel_before.py_repr(),
            vertical_wheel_after.py_repr()
        ),
    );

    let vertical_touch_before = {
        let v = ctx.evaluate(
            r#"(() => {
        const c = document.querySelector('.reader-content');
        if (!c) return null;
        const max = Math.max(0, c.scrollWidth - c.clientWidth);
        c.scrollLeft = -Math.min(max / 2, 400);
        if (c.scrollLeft > 0) c.scrollLeft = -Math.min(max / 2, 400);
        c.dispatchEvent(new Event('scroll', {bubbles: true}));
        const r = c.getBoundingClientRect();
        const left = Math.max(0, r.left);
        const right = Math.min(innerWidth, r.right);
        const top = Math.max(0, r.top);
        const bottom = Math.min(innerHeight, r.bottom);
        return {
            chapter: document.querySelector('#reader-chapter-select')?.value ?? null,
            scrollLeft: c.scrollLeft,
            maxAbs: max,
            left, right, top, bottom,
        };
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    sleep_secs(0.15);
    if vertical_touch_before.as_object().is_some()
        && vertical_touch_before.get_f64("right", 0.0)
            - vertical_touch_before.get_f64("left", 0.0)
            >= 16.0
    {
        let width = vertical_touch_before.get_f64("right", 0.0)
            - vertical_touch_before.get_f64("left", 0.0);
        let center_x =
            (vertical_touch_before.get_f64("left", 0.0) + vertical_touch_before.get_f64("right", 0.0))
                / 2.0;
        let center_y =
            (vertical_touch_before.get_f64("top", 0.0) + vertical_touch_before.get_f64("bottom", 0.0))
                / 2.0;
        let span_x = (width - 12.0).min(70.0_f64.max(width * 0.45));
        regression_dispatch_touch_swipe(
            ctx,
            center_x + span_x / 2.0,
            center_y,
            center_x - span_x / 2.0,
            center_y,
            5,
            0.25,
        )?;
    }
    let vertical_touch_after = {
        let v = ctx.evaluate(
            r#"(() => {
        const c = document.querySelector('.reader-content');
        return {
            chapter: document.querySelector('#reader-chapter-select')?.value ?? null,
            scrollLeft: c ? c.scrollLeft : null,
            hasPara001: document.querySelector('.reader-html')?.textContent.includes('PARA-001') || false,
        };
    })()"#,
        )?;
        if v.truthy() {
            v
        } else {
            Json::obj(vec![])
        }
    };
    ctx.check(
        "縦書きで横スワイプが章移動せずネイティブ横スクロールに委ねる",
        vertical_touch_before.as_object().is_some()
            && vertical_touch_before.get_f64("maxAbs", 0.0) > 2.0
            && vertical_touch_before.get_str("chapter") == Some("0")
            && vertical_touch_after.get_str("chapter") == Some("0")
            && vertical_touch_after.get_bool("hasPara001", false)
            && (vertical_touch_after.get_f64("scrollLeft", 0.0)
                - vertical_touch_before.get_f64("scrollLeft", 0.0))
                .abs()
                > 1.0,
        &format!(
            "(before={}, after={})",
            vertical_touch_before.py_repr(),
            vertical_touch_after.py_repr()
        ),
    );

    let _ = ctx.evaluate("document.querySelector('#reader-writing-mode')?.click()")?;
    let _ = ctx.wait_until(
        "document.querySelector('.reader-container')?.classList.contains('reader-vertical') !== true",
        4.0,
    )?;
    let _ = ctx.reload_reader()?;
    let _ = ctx.open_sample_file(&regression_epub)?;
    let focus_ready = ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('PARA-001')",
        15.0,
    )?;
    sleep_secs(0.4);
    let _ = ctx.evaluate("document.querySelector('#reader-focus-mode')?.click()")?;
    let focus_on = ctx.wait_until(
        "document.querySelector('.reader-container')?.classList.contains('reader-focus') === true",
        4.0,
    )?;
    sleep_secs(0.25);

    let focus_positions = vec![
        focus_overlap_at(ctx, 0.0)?,
        focus_overlap_at(ctx, 0.5)?,
        focus_overlap_at(ctx, 1.0)?,
    ];
    let _ = ctx.evaluate("document.querySelector('#reader-focus-exit')?.click()")?;
    let focus_off = ctx.wait_until(
        "document.querySelector('.reader-container')?.classList.contains('reader-focus') !== true",
        4.0,
    )?;
    ctx.check(
        "集中モード終了ボタンが冒頭・中間・末尾の本文テキストと重ならない",
        focus_ready
            && focus_on
            && focus_off
            && focus_positions.iter().all(|item| {
                item.as_object().is_some()
                    && item
                        .get_str("position")
                        .map_or(true, |p| p != "fixed")
                    && item.get_bool("exitVisible", false)
                    && item.get_i64("overlaps", 1) == 0
            }),
        &format!(
            "(ready={}, on={}, off={}, positions={})",
            pyb(focus_ready),
            pyb(focus_on),
            pyb(focus_off),
            {
                let positions = Json::Arr(focus_positions.clone());
                positions.py_repr()
            }
        ),
    );

    let mut header_overflows: std::collections::BTreeMap<String, Json> =
        std::collections::BTreeMap::new();
    for (width, height) in [(320, 568), (360, 640), (390, 844), (768, 1024), (844, 390)] {
        set_regression_viewport(ctx, width, height, true)?;
        let v = ctx.evaluate(
            r#"(() => {
            const header = document.querySelector('.app-header');
            if (!header) return {error: 'no-header'};
            const hr = header.getBoundingClientRect();
            const isVisible = (el) => {
                if (el.closest('[hidden]')) return false;
                if (el.closest('#mobile-nav-drawer') || el.closest('#mobile-nav-overlay')) return false;
                const cs = getComputedStyle(el);
                if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) return false;
                if (cs.position === 'fixed' || cs.position === 'absolute') return false;
                const r = el.getBoundingClientRect();
                return r.width > 1.5 && r.height > 1.5;
            };
            const ownText = (el) => {
                let text = '';
                for (const node of el.childNodes) if (node.nodeType === 3) text += node.textContent || '';
                return text.replace(/\s+/g, ' ').trim();
            };
            const overflowing = [];
            for (const el of Array.from(header.querySelectorAll('*'))) {
                if (!isVisible(el)) continue;
                const control = el.matches('button, a, nav, h1, h2, h3, input, select');
                const textBearing = ownText(el) !== ''
                    || (el.matches('button, a, input, select') && ((el.textContent || '').trim() !== '' || el.getAttribute('aria-label')));
                if (!control && !textBearing) continue;
                const r = el.getBoundingClientRect();
                const over = Math.max(
                    hr.left - r.left,
                    r.right - hr.right,
                    hr.top - r.top,
                    r.bottom - hr.bottom,
                );
                if (over > 0.5) overflowing.push(el.id || el.className || el.tagName);
            }
            if (header.scrollWidth > header.clientWidth + 1) overflowing.push('header-scroll-width');
            const toggle = document.querySelector('#mobile-menu-toggle');
            const tr = toggle ? toggle.getBoundingClientRect() : null;
            return {
                overflowCount: overflowing.length,
                overflowing: overflowing.slice(0, 4),
                headerHeight: hr.height,
                toggleWidth: tr ? tr.width : 0,
                toggleHeight: tr ? tr.height : 0,
            };
        })()"#,
        )?;
        header_overflows.insert(
            format!("{}x{}", width, height),
            if v.truthy() { v } else { Json::obj(vec![]) },
        );
    }
    ctx.check(
        "モバイルヘッダー内の操作要素が 320/360/390/768/横画面でヘッダー外へはみ出さない",
        header_overflows.values().all(|item| {
            item.as_object().is_some()
                && item.get("overflowCount").and_then(Json::as_f64) == Some(0.0)
                && item.get_f64("headerHeight", 0.0) >= 56.0
                && item.get_f64("toggleWidth", 0.0) >= 44.0
                && item.get_f64("toggleHeight", 0.0) >= 44.0
        }),
        &format!(
            "(overflows={})",
            Json::Obj(header_overflows).py_repr()
        ),
    );

    Ok(())
}
