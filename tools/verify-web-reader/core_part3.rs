fn scroll_axis_js(target: &str) -> String {
    format!(
        "(() => {{ const wm = getComputedStyle({target}).writingMode; return (wm.includes('vertical') || wm.includes('sideways')) ? 'scrollLeft' : 'scrollTop'; }})()",
        target = target
    )
}

fn scroll_axis_expr(target: &str) -> String {
    format!(
        "(() => {{ const el = {target}; if (!el || el.nodeType !== 1) return 'scrollTop'; return {axis}; }})()",
        target = target,
        axis = scroll_axis_js("el")
    )
}

fn scroll_read_expr(target: &str, missing: &str) -> String {
    format!(
        "(() => {{ const el = {target}; if (!el) return {missing}; return el[{axis}] ?? {missing}; }})()",
        target = target,
        missing = missing,
        axis = scroll_axis_js("el")
    )
}

fn scroll_set_expr(value: &str, target: &str) -> String {
    format!(
        "(() => {{ const el = {target}; if (!el) return null; el[{axis}] = {value}; return true; }})()",
        target = target,
        value = value,
        axis = scroll_axis_js("el")
    )
}

fn scroll_offset_expr(marker: &str, container: &str) -> String {
    format!(
        "(() => {{ const el = {marker}; return el[{axis} === 'scrollTop' ? 'offsetTop' : 'offsetLeft']; }})()",
        marker = marker,
        axis = scroll_axis_js(container)
    )
}

fn scroll_delta_expr(marker: &str, container: &str) -> String {
    let axis = scroll_axis_js(container);
    format!(
        "(() => {{ const a = {marker}; const b = {container}; return {axis} === 'scrollTop' ? a.getBoundingClientRect().top - b.getBoundingClientRect().top : a.getBoundingClientRect().left - b.getBoundingClientRect().left; }})()",
        marker = marker,
        container = container,
        axis = axis
    )
}

fn contrast_ratio(fg: &str, bg: &str) -> f64 {
    fn parse_rgb(value: &str) -> Option<(u8, u8, u8)> {
        let text = value.trim();
        if let Some(rest) = text.strip_prefix('#') {
            let mut digits = rest.to_string();
            if digits.len() == 3 {
                digits = digits.chars().flat_map(|c| [c, c]).collect();
            }
            if digits.len() != 6 {
                return None;
            }
            let r = u8::from_str_radix(&digits[0..2], 16).ok()?;
            let g = u8::from_str_radix(&digits[2..4], 16).ok()?;
            let b = u8::from_str_radix(&digits[4..6], 16).ok()?;
            return Some((r, g, b));
        }
        let lowered = text.to_ascii_lowercase();
        let rest = if lowered.starts_with("rgba(") {
            &text[5..]
        } else if lowered.starts_with("rgb(") {
            &text[4..]
        } else {
            return None;
        };
        let mut parts: Vec<u8> = Vec::new();
        let chars: Vec<char> = rest.chars().collect();
        let mut i = 0usize;
        while parts.len() < 3 {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if start == i {
                return None;
            }
            let number: String = chars[start..i].iter().collect();
            let parsed: u32 = number.parse().ok()?;
            if parsed > 255 {
                return None;
            }
            parts.push(parsed as u8);
            if parts.len() < 3 {
                let mut consumed = 0usize;
                while i < chars.len() && !chars[i].is_ascii_digit() {
                    i += 1;
                    consumed += 1;
                }
                if consumed == 0 {
                    return None;
                }
            }
        }
        Some((parts[0], parts[1], parts[2]))
    }

    fn luminance(value: &str) -> Option<f64> {
        fn channel(byte: u8) -> f64 {
            let c = byte as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        let (r, g, b) = parse_rgb(value)?;
        Some(0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b))
    }

    let a = match luminance(fg) {
        Some(v) => v,
        None => return 0.0,
    };
    let b = match luminance(bg) {
        Some(v) => v,
        None => return 0.0,
    };
    let high = a.max(b);
    let low = a.min(b);
    (high + 0.05) / (low + 0.05)
}

fn key(ctx: &mut Ctx, key_name: &str, alt: bool, ctrl: bool) -> Res<()> {
    let expression = format!(
        "(() => {{ const event = new KeyboardEvent('keydown', {{ key: {}, bubbles: true, cancelable: true, altKey: {}, ctrlKey: {}, metaKey: false }}); window.dispatchEvent(event); }})()",
        js_string(key_name),
        if alt { "true" } else { "false" },
        if ctrl { "true" } else { "false" }
    );
    ctx.evaluate(&expression)?;
    sleep_secs(0.3);
    Ok(())
}

fn key_plain(ctx: &mut Ctx, key_name: &str) -> Res<()> {
    key(ctx, key_name, false, false)
}

fn swipe(ctx: &mut Ctx, dx: i64, dy: i64, touches: i64) -> Res<()> {
    let expression = format!(
        "(() => {{ const dx = {dx}; const dy = {dy}; const nTouches = {touches}; const target = document.querySelector('.reader-content'); const rect = target.getBoundingClientRect(); const startX = rect.left + rect.width / 2; const startY = rect.top + rect.height / 2; const makeTouch = (x, y, id) => new Touch({{ identifier: id, target, clientX: x, clientY: y, pageX: x, pageY: y }}); const startTouches = []; for (let i = 0; i < nTouches; i += 1) startTouches.push(makeTouch(startX + i * 5, startY + i * 5, i)); target.dispatchEvent(new TouchEvent('touchstart', {{ touches: startTouches, targetTouches: startTouches, changedTouches: startTouches, bubbles: true, cancelable: true }})); const endTouches = [makeTouch(startX + dx, startY + dy, 0)]; target.dispatchEvent(new TouchEvent('touchend', {{ touches: [], targetTouches: [], changedTouches: endTouches, bubbles: true, cancelable: true }})); window.__orbSwipeDone = (window.__orbSwipeDone ?? 0) + 1; }})()",
        dx = dx,
        dy = dy,
        touches = touches
    );
    ctx.evaluate(&expression)?;
    Ok(())
}

fn set_media(ctx: &mut Ctx, features: &[(&str, &str)]) -> Res<()> {
    let feature_values: Vec<Json> = features
        .iter()
        .map(|(name, value)| {
            Json::obj(vec![
                ("name", Json::str(name)),
                ("value", Json::str(value)),
            ])
        })
        .collect();
    ctx.send(
        "Emulation.setEmulatedMedia",
        Json::obj(vec![("features", Json::Arr(feature_values))]),
    )?;
    sleep_secs(0.3);
    Ok(())
}

fn contrast_state(ctx: &mut Ctx) -> Res<Json> {
    ctx.evaluate(
        "(() => { const cs = getComputedStyle(document.documentElement); const g = (n) => cs.getPropertyValue(n).trim(); return { matches: window.matchMedia('(prefers-contrast: more)').matches, bg: g('--color-bg'), border: g('--color-border'), muted: g('--color-muted') }; })()",
    )
}

fn set_regression_viewport(ctx: &mut Ctx, width: i64, height: i64, mobile: bool) -> Res<()> {
    let landscape = width > height;
    let params = Json::obj(vec![
        ("width", Json::from_i64(width)),
        ("height", Json::from_i64(height)),
        ("deviceScaleFactor", Json::from_i64(1)),
        ("mobile", Json::from_bool(mobile)),
        ("screenWidth", Json::from_i64(width)),
        ("screenHeight", Json::from_i64(height)),
        (
            "screenOrientation",
            Json::obj(vec![
                (
                    "type",
                    Json::str(if landscape {
                        "landscapePrimary"
                    } else {
                        "portraitPrimary"
                    }),
                ),
                ("angle", Json::from_i64(if landscape { 90 } else { 0 })),
            ]),
        ),
    ]);
    ctx.send("Emulation.setDeviceMetricsOverride", params)?;
    ctx.send(
        "Emulation.setTouchEmulationEnabled",
        Json::obj(vec![
            ("enabled", Json::from_bool(mobile)),
            ("maxTouchPoints", Json::from_i64(if mobile { 5 } else { 1 })),
        ]),
    )?;
    ctx.evaluate("new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))")?;
    sleep_secs(0.12);
    Ok(())
}

fn regression_dispatch_touch_swipe(
    ctx: &mut Ctx,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    steps: i64,
    settle: f64,
) -> Res<()> {
    let start_point = Json::obj(vec![
        ("x", Json::from_f64(x1)),
        ("y", Json::from_f64(y1)),
        ("id", Json::from_i64(1)),
        ("radiusX", Json::from_i64(4)),
        ("radiusY", Json::from_i64(4)),
        ("force", Json::from_i64(1)),
    ]);
    ctx.send(
        "Input.dispatchTouchEvent",
        Json::obj(vec![
            ("type", Json::str("touchStart")),
            ("touchPoints", Json::Arr(vec![start_point])),
            ("modifiers", Json::from_i64(0)),
        ]),
    )?;
    for step in 1..=steps {
        sleep_secs(0.012);
        let ratio = step as f64 / steps as f64;
        let point = Json::obj(vec![
            ("x", Json::from_f64(x1 + (x2 - x1) * ratio)),
            ("y", Json::from_f64(y1 + (y2 - y1) * ratio)),
            ("id", Json::from_i64(1)),
            ("radiusX", Json::from_i64(4)),
            ("radiusY", Json::from_i64(4)),
            ("force", Json::from_i64(1)),
        ]);
        ctx.send(
            "Input.dispatchTouchEvent",
            Json::obj(vec![
                ("type", Json::str("touchMove")),
                ("touchPoints", Json::Arr(vec![point])),
                ("modifiers", Json::from_i64(0)),
            ]),
        )?;
    }
    sleep_secs(0.01);
    ctx.send(
        "Input.dispatchTouchEvent",
        Json::obj(vec![
            ("type", Json::str("touchEnd")),
            ("touchPoints", Json::Arr(vec![])),
            ("modifiers", Json::from_i64(0)),
        ]),
    )?;
    sleep_secs(settle);
    Ok(())
}

fn open_wide(ctx: &mut Ctx, wide_epub: &Path) -> Res<()> {
    let doc = ctx.send(
        "DOM.getDocument",
        Json::obj(vec![("depth", Json::from_i64(-1))]),
    )?;
    let fresh_root = doc
        .get("result")
        .and_then(|r| r.get("root"))
        .and_then(|r| r.get("nodeId"))
        .and_then(Json::as_i64)
        .unwrap_or(0);
    let node = ctx.send(
        "DOM.querySelector",
        Json::obj(vec![
            ("nodeId", Json::from_i64(fresh_root)),
            ("selector", Json::str("#epub-file")),
        ]),
    )?;
    let node_id = node
        .get("result")
        .and_then(|r| r.get("nodeId"))
        .and_then(Json::as_i64)
        .unwrap_or(0);
    if node_id == 0 {
        return Ok(());
    }
    ctx.send(
        "DOM.setFileInputFiles",
        Json::obj(vec![
            ("nodeId", Json::from_i64(node_id)),
            (
                "files",
                Json::Arr(vec![Json::str(wide_epub.to_string_lossy().as_ref())]),
            ),
        ]),
    )?;
    ctx.evaluate(
        "document.querySelector('#epub-file').dispatchEvent(new Event('change', {bubbles: true}))",
    )?;
    ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
        10.0,
    )?;
    ctx.select_chapter(1)?;
    ctx.wait_until(
        "document.querySelector('#wide')?.naturalWidth > 0",
        10.0,
    )?;
    sleep_secs(1.0);
    Ok(())
}

fn focus_overlap_at(ctx: &mut Ctx, frac: f64) -> Res<Json> {
    let expr = r#"(async () => {
            const content = document.querySelector('.reader-content');
            const exit = document.querySelector('.reader-focus-exit');
            const root = document.querySelector('.reader-html');
            if (!content || !exit || !root) return null;
            const max = Math.max(0, content.scrollHeight - content.clientHeight);
            content.scrollTop = Math.round(max * __FRAC__);
            await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
            const er = exit.getBoundingClientRect();
            const style = getComputedStyle(exit);
            const vw = innerWidth;
            const vh = innerHeight;
            let overlaps = 0;
            const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
            let node = walker.nextNode();
            while (node) {
                if ((node.textContent || '').trim()) {
                    const range = document.createRange();
                    range.selectNodeContents(node);
                    for (const r of Array.from(range.getClientRects())) {
                        if (r.width <= 0 || r.height <= 0) continue;
                        if (r.bottom <= 0 || r.top >= vh || r.right <= 0 || r.left >= vw) continue;
                        const w = Math.max(0, Math.min(er.right, r.right) - Math.max(er.left, r.left));
                        const h = Math.max(0, Math.min(er.bottom, r.bottom) - Math.max(er.top, r.top));
                        if (w * h > 1) overlaps += 1;
                    }
                }
                node = walker.nextNode();
            }
            return {
                position: style.position,
                display: style.display,
                exitVisible: style.display !== 'none' && er.width > 0 && er.height > 0,
                overlaps,
                scrollTop: content.scrollTop,
                max,
            };
        })()"#
        .replace("__FRAC__", &json_number_literal(frac))
        .to_string();
    let value = ctx.evaluate(&expr)?;
    if value.is_null() {
        Ok(Json::obj(vec![]))
    } else {
        Ok(value)
    }
}
