fn checks_6(ctx: &mut Ctx) -> Res<()> {
    let port = ctx.port;
    let sample2 = ctx.sample2.clone();
    let temp_dir = ctx.temp_dir();

    // --- 不正 EPUB のエラーサニタイズ ---------------------------------------
    ctx.send(
        "Page.navigate",
        Json::obj(vec![(
            "url",
            Json::Str(format!("http://127.0.0.1:{}/reader/e2e", port)),
        )]),
    )?;
    let reader_ready = ctx.wait_until("document.querySelector('#epub-file') !== null", 10.0)?;
    let broken_epub = temp_dir.join("broken.epub");
    fs::write(&broken_epub, b"not a valid epub").map_err(|e| {
        format!(
            "broken EPUB を書き込めません: {}: {}",
            broken_epub.display(),
            e
        )
    })?;
    let mut fixed_status = false;
    let mut reader_error_status = Json::str("");
    let mut reader_error_logs = Json::str("[]");
    if reader_ready {
        ctx.evaluate(
            r#"(() => {
          window.__orbReaderOriginalConsoleError = console.error;
          window.__orbReaderErrors = [];
          console.error = function (...args) {
            window.__orbReaderErrors.push(args.map(String).join(' '));
            return window.__orbReaderOriginalConsoleError.apply(console, args);
          };
          return true;
        })()"#,
        )?;
        let result: Res<()> = (|| {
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
                    ("selector", Json::str("#epub-file")),
                ]),
            )?;
            let node_id = node
                .get("result")
                .and_then(|r| r.get("nodeId"))
                .and_then(Json::as_i64)
                .unwrap_or(0);
            if node_id != 0 {
                ctx.send(
                    "DOM.setFileInputFiles",
                    Json::obj(vec![
                        ("nodeId", Json::from_i64(node_id)),
                        (
                            "files",
                            Json::arr(vec![Json::Str(
                                broken_epub.to_string_lossy().into_owned(),
                            )]),
                        ),
                    ]),
                )?;
                ctx.evaluate(
                    "document.querySelector('#epub-file').dispatchEvent(new Event('change', {bubbles: true}))",
                )?;
                fixed_status = ctx.wait_until(
                    "document.querySelector('.reader-status')?.textContent === 'EPUB を開けませんでした。形式が未対応かファイルが破損している可能性があります。'",
                    10.0,
                )?;
            }
            reader_error_status =
                ctx.evaluate("document.querySelector('.reader-status')?.textContent ?? ''")?;
            reader_error_logs =
                ctx.evaluate("JSON.stringify(window.__orbReaderErrors ?? [])")?;
            Ok(())
        })();
        let cleanup = ctx.evaluate(
            r#"(() => {
              if (window.__orbReaderOriginalConsoleError) {
                console.error = window.__orbReaderOriginalConsoleError;
                delete window.__orbReaderOriginalConsoleError;
              }
              delete window.__orbReaderErrors;
              return true;
            })()"#,
        );
        cleanup?;
        result?;
    }
    let mut sample_restored = false;
    if reader_ready {
        let _ = ctx.open_sample()?;
        sample_restored = ctx.wait_until(
            "document.querySelector('.reader-html')?.textContent.includes('Hello from chapter one.')",
            10.0,
        )?;
    }
    let combined = format!(
        "{} {}",
        reader_error_status.py_str(),
        reader_error_logs.py_str()
    );
    let needles = [
        "Err(",
        "JsValue",
        "CoreError",
        "ZipError",
        "DocumentNotFound",
        "broken.epub",
        "not a valid epub",
    ];
    let mut leak_order: Option<(usize, usize)> = None;
    for (order, needle) in needles.iter().enumerate() {
        if let Some(pos) = combined.find(needle) {
            let replace = match leak_order {
                Some((best_pos, best_order)) => {
                    pos < best_pos || (pos == best_pos && order < best_order)
                }
                None => true,
            };
            if replace {
                leak_order = Some((pos, order));
            }
        }
    }
    let leak_text = leak_order.map(|(_, order)| needles[order]);
    let leak_repr = match leak_text {
        Some(text) => Json::str(text).py_repr(),
        None => "None".to_string(),
    };
    ctx.check(
        "不正 EPUB は固定文言のみ通知しサンプル EPUB は通常どおり表示される",
        reader_ready
            && fixed_status
            && reader_error_logs
                .py_str()
                .contains("openrustbooks: EPUB open failed")
            && leak_text.is_none()
            && sample_restored,
        &format!(
            "(status={}, console={}, leak={}, restored={})",
            reader_error_status.py_repr(),
            reader_error_logs.py_repr(),
            leak_repr,
            sample_restored
        ),
    );

    // --- EPUB2（OPF 2.0 + NCX）---------------------------------------------
    ctx.evaluate("localStorage.clear()")?;
    let opened_epub2 = ctx.open_sample_file(&sample2)?;
    let epub2_ready = if opened_epub2 {
        ctx.wait_until(
            "document.querySelector('.reader-html')?.textContent.includes('Hello from EPUB2 chapter one.')",
            10.0,
        )?
    } else {
        false
    };
    let ncx_labels = ctx.evaluate(
        "Array.from(document.querySelectorAll('#reader-chapter-select option')).map((option) => option.textContent)",
    )?;
    let expected_labels = Json::arr(vec![
        Json::str("NCX Chapter One"),
        Json::str("NCX Chapter Two"),
    ]);
    ctx.check(
        "EPUB2 NCX の目次が 2 件読み込まれる",
        epub2_ready && json_equal(&ncx_labels, &expected_labels),
        &format!("(opened={}, labels={})", opened_epub2, ncx_labels.py_repr()),
    );

    ctx.select_chapter(1)?;
    let ncx_moved = ctx.wait_until(
        "document.querySelector('.reader-html')?.textContent.includes('Second EPUB2 chapter text.')",
        5.0,
    )?;
    let ncx_index = ctx.evaluate("document.querySelector('#reader-chapter-select')?.value")?;
    let ncx_title = ctx.evaluate("document.querySelector('.reader-chapter-title')?.textContent")?;
    ctx.check(
        "NCX の項目選択で第 2 章へ移動する",
        ncx_moved
            && ncx_index.as_str() == Some("1")
            && ncx_title.as_str() == Some("NCX Chapter Two"),
        &format!(
            "(moved={}, index={}, title={})",
            ncx_moved,
            ncx_index.py_repr(),
            ncx_title.py_repr()
        ),
    );

    // --- 連続スクロールと縦書き横位置復元 -----------------------------------
    let continuous_epub = temp_dir.join("continuous.epub");
    fs::write(&continuous_epub, build_sample_continuous(10)).map_err(|e| {
        format!(
            "連続スクロール EPUB を書き込めません: {}: {}",
            continuous_epub.display(),
            e
        )
    })?;
    ctx.evaluate("localStorage.clear()")?;
    let _ = ctx.reload_reader()?;
    let cont_default = ctx.evaluate(
        r#"(() => { const btn = document.querySelector('#reader-continuous-scroll'); return btn ? { pressed: btn.getAttribute('aria-pressed'), label: btn.textContent.trim() } : null;})()"#,
    )?;
    let cont_label = cont_default
        .get("label")
        .map(|v| v.py_str())
        .unwrap_or_default();
    ctx.check(
        "連続スクロールは既定でオフでラベルが表示される",
        cont_default.as_object().is_some()
            && cont_default.get("pressed").and_then(Json::as_str) == Some("false")
            && cont_label.contains("連続スクロール"),
        &format!("(state={})", cont_default.py_repr()),
    );

    ctx.evaluate("document.querySelector('#reader-continuous-scroll')?.click()")?;
    let cont_saved = ctx.wait_until(
        "JSON.parse(localStorage.getItem('openrustbooks:settings') || '{}').continuousScroll === true",
        5.0,
    )?;
    let _ = ctx.reload_reader()?;
    let cont_restored_pressed = ctx.evaluate(
        "document.querySelector('#reader-continuous-scroll')?.getAttribute('aria-pressed')",
    )?;
    ctx.check(
        "連続スクロール ON が設定に保存されリロード後も維持される",
        cont_saved && cont_restored_pressed.as_str() == Some("true"),
        &format!(
            "(saved={}, pressed={})",
            cont_saved,
            cont_restored_pressed.py_repr()
        ),
    );

    let opened_cont = ctx.open_sample_file(&continuous_epub)?;
    let cont_ready = if opened_cont {
        ctx.wait_until(
            "document.querySelector('.reader-html')?.textContent.includes('Continuous chapter 1 body.')",
            10.0,
        )?
    } else {
        false
    };
    sleep_secs(0.4);
    ctx.evaluate(
        "(() => { const el = document.querySelector('.reader-content'); if (!el) return; el.scrollTop = Math.max(0, el.scrollHeight - el.clientHeight); el.dispatchEvent(new Event('scroll')); })()",
    )?;
    let first_appended = if cont_ready {
        ctx.wait_until(
            r#"document.querySelector('.reader-continuous-section[data-continuous-chapter="1"]') !== null"#,
            5.0,
        )?
    } else {
        false
    };
    let first_heading = ctx.evaluate(
        r#"document.querySelector('.reader-continuous-section[data-continuous-chapter="1"] .reader-continuous-heading')?.textContent ?? ''"#,
    )?;
    ctx.check(
        "連続スクロールで末尾到達時に見出し付きで次の章が連結される",
        first_appended && first_heading.as_str() == Some("Continuous Chapter 2"),
        &format!(
            "(appended={}, heading={})",
            first_appended,
            first_heading.py_repr()
        ),
    );

    for _ in 0..12 {
        ctx.evaluate(
            "(() => { const el = document.querySelector('.reader-content'); if (!el) return; el.scrollTop = Math.max(0, el.scrollHeight - el.clientHeight); el.dispatchEvent(new Event('scroll')); })()",
        )?;
        sleep_secs(0.1);
    }
    let connected_indices = ctx.evaluate(
        "Array.from(document.querySelectorAll('.reader-continuous-section')).map((el) => Number(el.getAttribute('data-continuous-chapter')))",
    )?;
    let expected_connected = Json::arr((1..=7).map(Json::from_i64).collect());
    ctx.check(
        "連続スクロールは同時連結上限 8 章で自動連結が止まる",
        json_equal(&connected_indices, &expected_connected),
        &format!("(connected={})", connected_indices.py_repr()),
    );

    ctx.evaluate(
        r#"(() => {
            const el = document.querySelector('.reader-content');
            const sec = document.querySelector('.reader-continuous-section[data-continuous-chapter="1"]');
            if (!el || !sec) return;
            const delta = sec.getBoundingClientRect().top - el.getBoundingClientRect().top;
            el.scrollTop = Math.max(0, Math.round(el.scrollTop + delta + 180));
            el.dispatchEvent(new Event('scroll'));
        })()"#,
    )?;
    let active_updated = ctx.wait_until(
        "document.querySelector('#reader-chapter-select')?.value === '1' && document.querySelector('.reader-chapter-title')?.textContent === 'Continuous Chapter 2'",
        5.0,
    )?;
    let cont_progress = ctx.evaluate(
        "Number(document.querySelector('#reader-progress-bar')?.getAttribute('aria-valuenow') ?? '0')",
    )?;
    let cont_saved_pos = ctx.wait_saved(
        |pos| {
            pos.get("chapterIndex").and_then(Json::as_i64) == Some(1)
                && pos.get("scrollTop").and_then(Json::as_f64).unwrap_or(0.0) > 0.0
        },
        5.0,
    )?;
    let progress_ok = cont_progress.as_f64().map(|v| v > 0.0).unwrap_or(false);
    let saved_repr = match &cont_saved_pos {
        Some(v) => v.py_repr(),
        None => "None".to_string(),
    };
    ctx.check(
        "連続スクロール中のスクロールで表示中章・進捗・保存位置が更新される",
        active_updated && progress_ok && cont_saved_pos.is_some(),
        &format!(
            "(updated={}, progress={}, saved={})",
            active_updated,
            cont_progress.py_repr(),
            saved_repr
        ),
    );

    ctx.evaluate("document.querySelector('#reader-continuous-scroll')?.click()")?;
    let off_reset = ctx.wait_until(
        "document.querySelectorAll('.reader-continuous-section').length === 0",
        5.0,
    )?;
    let chapter_after_off =
        ctx.evaluate("document.querySelector('#reader-chapter-select')?.value")?;
    ctx.check(
        "連続スクロール OFF で連結が解除され表示中章が維持される",
        off_reset && chapter_after_off.as_str() == Some("1"),
        &format!(
            "(reset={}, chapter={})",
            off_reset,
            chapter_after_off.py_repr()
        ),
    );

    ctx.evaluate("document.querySelector('#reader-continuous-scroll')?.click()")?;
    sleep_secs(0.4);
    ctx.evaluate(
        "(() => { const el = document.querySelector('.reader-content'); if (!el) return; el.scrollTop = Math.max(0, el.scrollHeight - el.clientHeight); el.dispatchEvent(new Event('scroll')); })()",
    )?;
    let reconnected = ctx.wait_until(
        "document.querySelectorAll('.reader-continuous-section').length >= 1",
        5.0,
    )?;
    let before_nav_value =
        ctx.evaluate("document.querySelector('#reader-chapter-select')?.value ?? '0'")?;
    let before_nav_chapter = before_nav_value
        .as_i64()
        .or_else(|| {
            before_nav_value
                .as_str()
                .and_then(|s| s.trim().parse::<i64>().ok())
        })
        .unwrap_or(0);
    ctx.evaluate("document.body.focus()")?;
    ctx.evaluate(
        "window.dispatchEvent(new KeyboardEvent('keydown', { key: ']', bubbles: true, cancelable: true }))",
    )?;
    let nav_expression = format!(
        "document.querySelectorAll('.reader-continuous-section').length === 0 && document.querySelector('#reader-chapter-select')?.value === '{}'",
        before_nav_chapter + 1
    );
    let nav_reset = if reconnected {
        ctx.wait_until(&nav_expression, 5.0)?
    } else {
        false
    };
    ctx.check(
        "明示的な章移動で連続スクロールの連結がリセットされる",
        nav_reset,
        &format!("(reconnected={}, reset={})", reconnected, nav_reset),
    );

    ctx.evaluate("document.querySelector('#reader-writing-mode')?.click()")?;
    let vertical_on = ctx.wait_until(
        "document.querySelector('.reader-container')?.classList.contains('reader-vertical') === true",
        5.0,
    )?;
    sleep_secs(0.4);
    ctx.evaluate(
        "(() => { const el = document.querySelector('.reader-content'); if (!el) return; const max = Math.max(0, el.scrollWidth - el.clientWidth); el.scrollLeft = -max; if (el.scrollLeft === 0 && max > 0) el.scrollLeft = max; el.dispatchEvent(new Event('scroll')); })()",
    )?;
    let vertical_connected = if vertical_on {
        ctx.wait_until(
            "document.querySelectorAll('.reader-continuous-section').length >= 1",
            5.0,
        )?
    } else {
        false
    };
    ctx.check(
        "縦書きモードでも連続スクロールで次の章が連結される",
        vertical_connected,
        &format!(
            "(vertical={}, connected={})",
            vertical_on, vertical_connected
        ),
    );

    ctx.evaluate("document.querySelector('#reader-continuous-scroll')?.click()")?;
    let _ = ctx.wait_until(
        "document.querySelectorAll('.reader-continuous-section').length === 0",
        5.0,
    )?;
    sleep_secs(0.4);
    let target_scroll_left = ctx.evaluate(
        "(() => { const el = document.querySelector('.reader-content'); if (!el) return 0; const max = Math.max(0, el.scrollWidth - el.clientWidth); const step = Math.min(300, Math.floor(max / 2)); if (step <= 0) return 0; el.scrollLeft = -step; if (el.scrollLeft === 0) el.scrollLeft = step; el.dispatchEvent(new Event('scroll')); return el.scrollLeft; })()",
    )?;
    let vertical_saved = match target_scroll_left.as_f64() {
        Some(v) if v != 0.0 => {
            let target_int = v as i64;
            ctx.wait_saved(
                |pos| pos.get("scrollLeft").and_then(Json::as_i64) == Some(target_int),
                5.0,
            )?
            .is_some()
        }
        _ => false,
    };
    let _ = ctx.reload_reader()?;
    let reopened_vertical = ctx.open_sample_file(&continuous_epub)?;
    let target_or_zero = target_scroll_left
        .as_f64()
        .filter(|v| *v != 0.0)
        .map(|v| v as i64)
        .unwrap_or(0);
    let restore_expression = format!(
        "Math.abs((document.querySelector('.reader-content')?.scrollLeft ?? 0) - {}) <= 2",
        target_or_zero
    );
    let restored_vertical_scroll = if reopened_vertical {
        ctx.wait_until(&restore_expression, 10.0)?
    } else {
        false
    };
    ctx.check(
        "縦書きモードの横スクロール位置が保存されリロード後に復元される",
        vertical_saved && restored_vertical_scroll,
        &format!(
            "(target={}, saved={}, restored={})",
            target_scroll_left.py_repr(),
            vertical_saved,
            restored_vertical_scroll
        ),
    );
    ctx.evaluate("localStorage.clear()")?;
    let _ = fs::remove_file(&continuous_epub);

    // --- PWA / 小画面対応（REQ-011）----------------------------------------
    ctx.send(
        "Page.navigate",
        Json::obj(vec![(
            "url",
            Json::Str(format!("http://127.0.0.1:{}/", port)),
        )]),
    )?;
    let home_mounted = ctx.wait_until_default("document.querySelector('.home-page') !== null")?;
    ctx.check("PWA のホーム画面が表示される", home_mounted, "");

    let manifest_href = ctx.evaluate(
        r#"document.querySelector('link[rel="manifest"]')?.getAttribute('href') ?? ''"#,
    )?;
    ctx.check(
        "Web app manifest への link が設定される",
        manifest_href
            .as_str()
            .map(|s| s.contains("manifest.webmanifest"))
            .unwrap_or(false),
        &format!("(href={})", manifest_href.py_repr()),
    );

    let theme_color = ctx.evaluate(
        r#"document.querySelector('meta[name="theme-color"]')?.getAttribute('content') ?? ''"#,
    )?;
    ctx.check(
        "theme-color メタタグが設定される",
        theme_color.truthy(),
        &format!("(content={})", theme_color.py_repr()),
    );

    let sw_registered = ctx.wait_until(
        "navigator.serviceWorker?.getRegistration('/').then((r) => !!r)",
        10.0,
    )?;
    ctx.check("service worker が登録される", sw_registered, "");

    let install_state = ctx.evaluate(
        r#"(() => {
            const button = document.querySelector('#pwa-install');
            const supported = typeof Navigator.prototype.install === 'function';
            return { found: !!button, hidden: button ? button.hidden : null, supported };
        })()"#,
    )?;
    let install_supported_truthy = install_state
        .get("supported")
        .map(|v| v.truthy())
        .unwrap_or(false);
    let install_hidden_ok = match install_state.get("hidden").and_then(Json::as_bool) {
        Some(hidden) => hidden == !install_supported_truthy,
        None => false,
    };
    let install_ok = install_state.as_object().is_some()
        && install_state.get("found").and_then(Json::as_bool) == Some(true)
        && install_hidden_ok;
    ctx.check(
        "Web Install API 非対応ではインストールボタンが隠れる",
        install_ok,
        &format!("(state={})", install_state.py_repr()),
    );

    ctx.send(
        "Emulation.setDeviceMetricsOverride",
        Json::obj(vec![
            ("width", Json::from_i64(320)),
            ("height", Json::from_i64(640)),
            ("deviceScaleFactor", Json::from_i64(1)),
            ("mobile", Json::from_bool(true)),
            ("screenWidth", Json::from_i64(320)),
            ("screenHeight", Json::from_i64(640)),
        ]),
    )?;
    ctx.send(
        "Emulation.setTouchEmulationEnabled",
        Json::obj(vec![
            ("enabled", Json::from_bool(true)),
            ("maxTouchPoints", Json::from_i64(1)),
        ]),
    )?;
    ctx.evaluate(
        "new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))",
    )?;
    let inner_width = ctx.evaluate("window.innerWidth")?;
    let scroll_width = ctx.evaluate("document.documentElement.scrollWidth")?;
    let no_hscroll = match (inner_width.as_f64(), scroll_width.as_f64()) {
        (Some(iw), Some(sw)) => iw == 320.0 && sw <= iw,
        _ => false,
    };
    ctx.check(
        "320px 幅で横スクロールしない",
        no_hscroll,
        &format!(
            "(innerWidth={}, scrollWidth={})",
            inner_width.py_repr(),
            scroll_width.py_repr()
        ),
    );

    let coarse_pointer = ctx.evaluate("matchMedia('(pointer: coarse)').matches")?;
    let target_size = ctx.evaluate(
        "getComputedStyle(document.documentElement).getPropertyValue('--target-size').trim()",
    )?;
    let control_selector = concat!(
        "button, .btn, a:not(.reader-html a, .document-content a, .preview a), ",
        "select, textarea, input, [role=\"button\"], ",
        "label:has(input[type=\"checkbox\"], input[type=\"radio\"]), label[for]"
    );
    let controls_expression = r##"(() => {
            const sized = (control) => {
                const style = getComputedStyle(control);
                const block = parseFloat(style.minBlockSize);
                const inline = parseFloat(style.minInlineSize);
                if (control.classList.contains('bookshelf-tag-remove')) {
                    // タグ削除 × は 44×44 まで膨らませず、24px 以上 36px 以下に収める。
                    return Number.isFinite(block) && Number.isFinite(inline)
                        && block >= 24 && inline >= 24 && block <= 36 && inline <= 36;
                }
                return Number.isFinite(block) && Number.isFinite(inline)
                    && block >= 44 && inline >= 44;
            };
            const controls = Array.from(document.querySelectorAll(__SELECTOR__));
            const realOk = controls.length > 0 && controls.every(sized);
            // 現在の画面に label / checkbox / radio / select が無くても、
            // CSS ルールがそれらへ効くことを一時的なプローブで確認する。
            const probe = document.createElement('div');
            probe.innerHTML = '<a href="#probe">a</a>'
                + '<label for="probe-cb">checkbox</label>'
                + '<input id="probe-cb" type="checkbox">'
                + '<label for="probe-rb">radio</label>'
                + '<input id="probe-rb" type="radio">'
                + '<select><option>o</option></select>';
            document.body.appendChild(probe);
            const probeControls = Array.from(probe.querySelectorAll('a, label, input, select'));
            const probeOk = probeControls.length === 6 && probeControls.every(sized);
            probe.remove();
            return realOk && probeOk;
        })()"##
        .replace("__SELECTOR__", &js_string(control_selector));
    let controls_sized = ctx.evaluate(&controls_expression)?;
    ctx.check(
        "coarse pointer で操作領域が 44px 以上",
        coarse_pointer.as_bool() == Some(true)
            && target_size.as_str() == Some("44px")
            && controls_sized.as_bool() == Some(true),
        &format!(
            "(coarse={}, targetSize={}, controls={})",
            coarse_pointer.py_repr(),
            target_size.py_repr(),
            controls_sized.py_repr()
        ),
    );

    let safe_area_expr = r#"(() => {
        const header = document.querySelector('.app-header');
        if (!header) return false;
        const style = getComputedStyle(header);
        let declaresSafeArea = false;
        for (const sheet of document.styleSheets) {
            let rules;
            try { rules = sheet.cssRules; } catch { continue; }
            for (const rule of rules) {
                if (rule.cssText && rule.cssText.includes('env(safe-area-inset')) {
                    declaresSafeArea = true;
                    break;
                }
            }
            if (declaresSafeArea) break;
        }
        return declaresSafeArea
            && parseFloat(style.paddingLeft) >= 16
            && parseFloat(style.paddingTop) >= 4
            && parseFloat(style.paddingBottom) >= 4;
    })()"#;

    ctx.send(
        "Page.navigate",
        Json::obj(vec![(
            "url",
            Json::Str(format!("http://127.0.0.1:{}/reader/e2e", port)),
        )]),
    )?;
    let reader_mobile_mounted =
        ctx.wait_until_default("document.querySelector('.reader-container') !== null")?;
    let reader_inner = ctx.evaluate("window.innerWidth")?;
    let reader_scroll = ctx.evaluate("document.documentElement.scrollWidth")?;
    let reader_safe = ctx.evaluate(safe_area_expr)?;
    let reader_mobile_ok = reader_mobile_mounted
        && match (reader_inner.as_f64(), reader_scroll.as_f64()) {
            (Some(iw), Some(sw)) => iw == 320.0 && sw <= iw,
            _ => false,
        }
        && reader_safe.as_bool() == Some(true);
    ctx.check(
        "320px 幅で reader も横スクロールせず safe-area が適用される",
        reader_mobile_ok,
        &format!(
            "(mounted={}, innerWidth={}, scrollWidth={}, safeArea={})",
            reader_mobile_mounted,
            reader_inner.py_repr(),
            reader_scroll.py_repr(),
            reader_safe.py_repr()
        ),
    );

    ctx.send(
        "Page.navigate",
        Json::obj(vec![(
            "url",
            Json::Str(format!("http://127.0.0.1:{}/editor/e2e", port)),
        )]),
    )?;
    let editor_mobile_mounted =
        ctx.wait_until_default("document.querySelector('.editor-container') !== null")?;
    let editor_inner = ctx.evaluate("window.innerWidth")?;
    let editor_scroll = ctx.evaluate("document.documentElement.scrollWidth")?;
    let editor_safe = ctx.evaluate(safe_area_expr)?;
    let editor_mobile_ok = editor_mobile_mounted
        && match (editor_inner.as_f64(), editor_scroll.as_f64()) {
            (Some(iw), Some(sw)) => iw == 320.0 && sw <= iw,
            _ => false,
        }
        && editor_safe.as_bool() == Some(true);
    ctx.check(
        "320px 幅で editor も横スクロールせず safe-area が適用される",
        editor_mobile_ok,
        &format!(
            "(mounted={}, innerWidth={}, scrollWidth={}, safeArea={})",
            editor_mobile_mounted,
            editor_inner.py_repr(),
            editor_scroll.py_repr(),
            editor_safe.py_repr()
        ),
    );

    Ok(())
}
