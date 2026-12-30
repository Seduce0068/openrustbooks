struct Cdp {
    ws: WebSocket,
    counter: i64,
    diagnostic_events: Vec<Json>,
    request_urls: Vec<(String, String)>,
    dropped_diagnostic_events: i64,
}

impl Cdp {
    fn new(ws: WebSocket) -> Self {
        Self {
            ws,
            counter: 0,
            diagnostic_events: Vec::new(),
            request_urls: Vec::new(),
            dropped_diagnostic_events: 0,
        }
    }

    fn record_event(&mut self, message: &Json) {
        let method = message
            .get("method")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        let params = message
            .get("params")
            .cloned()
            .unwrap_or_else(|| Json::obj(vec![]));
        if method == "Network.requestWillBeSent" {
            let request_id = params.get("requestId").and_then(Json::as_str).unwrap_or("");
            let url = params
                .get("request")
                .and_then(|r| r.get("url"))
                .and_then(Json::as_str)
                .unwrap_or("");
            if !request_id.is_empty() {
                if self.request_urls.len() >= MAX_REQUEST_URLS {
                    self.request_urls.remove(0);
                }
                if let Some(pos) = self
                    .request_urls
                    .iter()
                    .position(|(id, _)| id == request_id)
                {
                    self.request_urls[pos].1 = url.to_string();
                } else {
                    self.request_urls
                        .push((request_id.to_string(), url.to_string()));
                }
            }
        }
        if !DIAGNOSTIC_EVENTS.contains(&method.as_str()) {
            return;
        }
        if self.diagnostic_events.len() < MAX_DIAGNOSTIC_EVENTS {
            self.diagnostic_events.push(message.clone());
        } else {
            self.dropped_diagnostic_events += 1;
        }
    }

    fn take_diagnostics(&mut self) -> (Vec<Json>, Vec<(String, String)>, i64) {
        let events = std::mem::take(&mut self.diagnostic_events);
        let urls = std::mem::take(&mut self.request_urls);
        let dropped = self.dropped_diagnostic_events;
        self.dropped_diagnostic_events = 0;
        (events, urls, dropped)
    }

    fn send(&mut self, method: &str, params: Json, timeout: f64) -> Res<Json> {
        self.counter += 1;
        let request_id = self.counter;
        let message = Json::obj(vec![
            ("id", Json::from_i64(request_id)),
            ("method", Json::str(method)),
            ("params", params),
        ]);
        self.ws
            .send_text(&message.to_json())
            .map_err(|e| format!("WebSocket 送信に失敗しました: {}", e.message))?;
        loop {
            let raw = match self.ws.recv_text(Duration::from_secs_f64(timeout.max(0.001))) {
                Ok(text) => text,
                Err(err) if err.timeout => {
                    let preview: Vec<String> = self
                        .diagnostic_events
                        .iter()
                        .take(3)
                        .map(|event| {
                            let method = event
                                .get("method")
                                .and_then(Json::as_str)
                                .unwrap_or("")
                                .to_string();
                            let params = event
                                .get("params")
                                .map(|p| py_str_any(p))
                                .unwrap_or_else(|| "{}".to_string());
                            let preview_text: String = params.chars().take(160).collect();
                            format!("{}: {}", method, preview_text)
                        })
                        .collect();
                    return Err(format!(
                        "CDP 応答タイムアウト: method={}, request_id={}, timeout={}s, buffered_diagnostic_events={}, dropped_diagnostic_events={}, diagnostic_event_preview={}",
                        method,
                        request_id,
                        format_float(timeout),
                        self.diagnostic_events.len(),
                        self.dropped_diagnostic_events,
                        python_list_repr(&preview)
                    ));
                }
                Err(err) => {
                    return Err(format!(
                        "CDP 受信に失敗しました: method={}, request_id={}, error={}",
                        method, request_id, err.message
                    ));
                }
            };
            let parsed = Json::parse(&raw)
                .map_err(|e| format!("CDP メッセージの JSON パースに失敗しました: {}: {}", e, raw.chars().take(200).collect::<String>()))?;
            if parsed.get("id").and_then(Json::as_i64) == Some(request_id) {
                return Ok(parsed);
            }
            if parsed.get("method").is_some() {
                self.record_event(&parsed);
            }
        }
    }

    fn evaluate(&mut self, expression: &str) -> Res<Json> {
        let result = self.send(
            "Runtime.evaluate",
            Json::obj(vec![
                ("expression", Json::str(expression)),
                ("returnByValue", Json::from_bool(true)),
                ("awaitPromise", Json::from_bool(true)),
            ]),
            CDP_RECV_TIMEOUT,
        )?;
        Ok(result
            .get("result")
            .and_then(|r| r.get("result"))
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Json::Null))
    }
}

struct Checker {
    expected: i64,
    failures: Vec<String>,
    passed: i64,
    names: BTreeSet<String>,
}

impl Checker {
    fn empty() -> Self {
        Self {
            expected: 0,
            failures: Vec::new(),
            passed: 0,
            names: BTreeSet::new(),
        }
    }

    fn new(expected: i64) -> Self {
        Self {
            expected,
            failures: Vec::new(),
            passed: 0,
            names: BTreeSet::new(),
        }
    }

    fn check(&mut self, name: &str, condition: bool, detail: &str) {
        if self.names.contains(name) {
            self.failures
                .push(format!("{} (duplicate check name)", name));
            println!("FAIL {} (duplicate check name)", name);
            return;
        }
        self.names.insert(name.to_string());
        if condition {
            self.passed += 1;
            println!("ok   {}", name);
        } else {
            self.failures.push(name.to_string());
            if detail.is_empty() {
                println!("FAIL {}", name);
            } else {
                println!("FAIL {} {}", name, detail);
            }
        }
    }

    fn equal_json(&mut self, name: &str, actual: &Json, expected: &Json) {
        let condition = json_equal(actual, expected);
        let detail = format!(
            "(actual={}, expected={})",
            actual.py_repr(),
            expected.py_repr()
        );
        self.check(name, condition, &detail);
    }

}

struct Ctx {
    cdp: Cdp,
    checker: Checker,
    sample: PathBuf,
    sample2: PathBuf,
    port: u16,
    regression_epub: PathBuf,
}

impl Ctx {
    fn temp_dir(&self) -> PathBuf {
        self.sample.parent().unwrap_or(Path::new(".")).to_path_buf()
    }

    fn send(&mut self, method: &str, params: Json) -> Res<Json> {
        self.cdp.send(method, params, CDP_RECV_TIMEOUT)
    }

    fn send_no_params(&mut self, method: &str) -> Res<Json> {
        self.cdp
            .send(method, Json::obj(vec![]), CDP_RECV_TIMEOUT)
    }

    fn evaluate(&mut self, expression: &str) -> Res<Json> {
        self.cdp.evaluate(expression)
    }

    fn check(&mut self, name: &str, condition: bool, detail: &str) -> bool {
        self.checker.check(name, condition, detail);
        condition
    }

    fn check_simple(&mut self, name: &str, condition: bool) -> bool {
        self.checker.check(name, condition, "");
        condition
    }

    fn equal(&mut self, name: &str, actual: &Json, expected: &Json) {
        self.checker.equal_json(name, actual, expected);
    }

    fn wait_until(&mut self, expression: &str, timeout: f64) -> Res<bool> {
        let deadline = deadline_after(timeout);
        while Instant::now() < deadline {
            if self.evaluate(expression)?.truthy() {
                return Ok(true);
            }
            sleep_secs(0.25);
        }
        Ok(false)
    }

    fn wait_until_default(&mut self, expression: &str) -> Res<bool> {
        self.wait_until(expression, 20.0)
    }

    fn open_sample_file(&mut self, path: &Path) -> Res<bool> {
        let document = self.send(
            "DOM.getDocument",
            Json::obj(vec![("depth", Json::from_i64(-1))]),
        )?;
        let root_id = document
            .get("result")
            .and_then(|r| r.get("root"))
            .and_then(|r| r.get("nodeId"))
            .and_then(Json::as_i64)
            .ok_or_else(|| "DOM.getDocument の root.nodeId を取得できません".to_string())?;
        let node = self.send(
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
        if node_id == 0 {
            return Ok(false);
        }
        self.send(
            "DOM.setFileInputFiles",
            Json::obj(vec![
                ("nodeId", Json::from_i64(node_id)),
                (
                    "files",
                    Json::Arr(vec![Json::str(path.to_string_lossy().as_ref())]),
                ),
            ]),
        )?;
        self.evaluate(
            "document.querySelector('#epub-file').dispatchEvent(new Event('change', {bubbles: true}))",
        )?;
        Ok(true)
    }

    fn open_sample(&mut self) -> Res<bool> {
        let path = self.sample.clone();
        self.open_sample_file(&path)
    }

    fn reload_reader(&mut self) -> Res<bool> {
        self.evaluate("window.__orb_reload_marker = true")?;
        self.send(
            "Page.reload",
            Json::obj(vec![("ignoreCache", Json::from_bool(true))]),
        )?;
        self.wait_until("window.__orb_reload_marker === undefined", 15.0)?;
        self.wait_until("document.readyState === 'complete'", 15.0)?;
        self.wait_until_default("document.querySelector('.reader-container') !== null")
    }

    fn reload_editor(&mut self) -> Res<bool> {
        self.evaluate("window.__orb_reload_marker = true")?;
        self.send(
            "Page.reload",
            Json::obj(vec![("ignoreCache", Json::from_bool(true))]),
        )?;
        self.wait_until("window.__orb_reload_marker === undefined", 15.0)?;
        self.wait_until("document.readyState === 'complete'", 15.0)?;
        self.wait_until_default("document.querySelector('#editor-input') !== null")
    }

    fn saved_position(&mut self) -> Res<Json> {
        self.evaluate(
            "(() => { const key = Object.keys(localStorage).find((k) => k.startsWith('openrustbooks:position:')); if (!key) return null; return JSON.parse(localStorage.getItem(key)); })()",
        )
    }

    fn set_sample_position(&mut self, payload: &str) -> Res<()> {
        sleep_secs(0.4);
        let expression = format!(
            "(() => {{ const keys = Object.keys(localStorage); const key = keys.find((k) => k.startsWith('openrustbooks:position:sample.epub')) ?? keys.find((k) => k.startsWith('openrustbooks:position:')); if (!key) return false; const value = JSON.stringify({payload}); localStorage.setItem(key, value); return localStorage.getItem(key) === value; }})()",
            payload = payload
        );
        for _ in 0..5 {
            if self.evaluate(&expression)?.truthy() {
                return Ok(());
            }
            sleep_secs(0.2);
        }
        Ok(())
    }

    fn select_chapter(&mut self, index: i64) -> Res<()> {
        let expression = format!(
            "(() => {{ const select = document.querySelector('#reader-chapter-select'); select.value = '{}'; select.dispatchEvent(new Event('change', {{bubbles: true}})); }})()",
            index
        );
        self.evaluate(&expression)?;
        Ok(())
    }

    fn wait_saved(
        &mut self,
        predicate: impl Fn(&Json) -> bool,
        timeout: f64,
    ) -> Res<Option<Json>> {
        let deadline = deadline_after(timeout);
        while Instant::now() < deadline {
            let saved = self.saved_position()?;
            if !saved.is_null() && predicate(&saved) {
                return Ok(Some(saved));
            }
            sleep_secs(0.1);
        }
        Ok(None)
    }

    fn select_import_file(&mut self, node_id: i64, path: &Path, confirm: bool) -> Res<()> {
        let confirm_js = if confirm { "true" } else { "false" };
        let setup = format!(
            "window.__orbOriginalConfirm = window.confirm; window.confirm = () => {};",
            confirm_js
        );
        self.evaluate(&setup)?;
        let result: Res<()> = (|| {
            self.send(
                "DOM.setFileInputFiles",
                Json::obj(vec![
                    ("nodeId", Json::from_i64(node_id)),
                    (
                        "files",
                        Json::Arr(vec![Json::str(path.to_string_lossy().as_ref())]),
                    ),
                ]),
            )?;
            self.evaluate(
                "document.querySelector('#reader-import-file').dispatchEvent(new Event('change', {bubbles: true}))",
            )?;
            Ok(())
        })();
        let cleanup = self.evaluate(
            "window.confirm = window.__orbOriginalConfirm; delete window.__orbOriginalConfirm;",
        );
        if let Err(err) = cleanup {
            return Err(err);
        }
        result
    }

    fn wait_swipe_done(&mut self, needle: &str, baseline: i64, timeout: f64) -> Res<bool> {
        let expression = format!(
            "(window.__orbSwipeDone ?? 0) > {} && document.querySelector('.reader-html')?.textContent.includes({})",
            baseline,
            js_string(needle)
        );
        self.wait_until(&expression, timeout)
    }

    fn wait_swipe_ignored(
        &mut self,
        needle: &str,
        baseline: i64,
        settle: f64,
        timeout: f64,
    ) -> Res<bool> {
        if !self.wait_swipe_done(needle, baseline, timeout)? {
            return Ok(false);
        }
        let expr = format!(
            "document.querySelector('.reader-html')?.textContent.includes({})",
            js_string(needle)
        );
        let deadline = deadline_after(settle);
        while Instant::now() < deadline {
            if !self.evaluate(&expr)?.truthy() {
                return Ok(false);
            }
            sleep_secs(0.05);
        }
        Ok(true)
    }

    fn dump_startup_diagnostics(&mut self, label: &str) {
        println!("--- startup diagnostics [{}] ---", label);
        for line in format_cdp_diagnostics(&mut self.cdp) {
            println!("  {}", line);
        }
        let state = match self.evaluate(BOOT_STATE) {
            Ok(value) => value,
            Err(exc) => {
                println!("  page state error: {}", exc);
                Json::Null
            }
        };
        if state.as_object().is_some() {
            for key in [
                "url",
                "readyState",
                "bodyChildren",
                "hasReader",
                "rustStartedAt",
                "rustMountedAt",
                "errors",
                "events",
                "bodySnippet",
            ] {
                let value = state.get(key).cloned().unwrap_or(Json::Null);
                println!("  page.{}: {}", key, value.py_repr());
            }
        } else {
            println!("  page state unavailable: {}", state.py_repr());
        }
        println!("--- end startup diagnostics ---");
    }
}

fn format_cdp_diagnostics(cdp: &mut Cdp) -> Vec<String> {
    let (events, urls, dropped) = cdp.take_diagnostics();
    let mut lines: Vec<String> = Vec::new();
    for event in &events {
        let method = event.get("method").and_then(Json::as_str).unwrap_or("");
        let empty = Json::obj(vec![]);
        let params = event.get("params").unwrap_or(&empty);
        match method {
            "Runtime.consoleAPICalled" => {
                let args_values = params
                    .get("args")
                    .and_then(Json::as_array)
                    .unwrap_or(&[]);
                let args: Vec<String> = args_values
                    .iter()
                    .map(|arg| {
                        if let Some(value) = arg.get("value") {
                            py_str_any(value)
                        } else if let Some(desc) = arg.get("description").and_then(Json::as_str) {
                            desc.to_string()
                        } else {
                            String::new()
                        }
                    })
                    .collect();
                let ty = params.get("type").and_then(Json::as_str).unwrap_or("log");
                lines.push(format!("console.{}: {}", ty, args.join(", ")));
            }
            "Runtime.exceptionThrown" => {
                let detail = params
                    .get("exceptionDetails")
                    .cloned()
                    .unwrap_or_else(|| Json::obj(vec![]));
                let description = detail
                    .get("exception")
                    .and_then(|e| e.get("description"))
                    .and_then(Json::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| detail.get("text").and_then(Json::as_str))
                    .unwrap_or("");
                lines.push(format!("pageerror: {}", description));
            }
            "Log.entryAdded" => {
                let entry = params
                    .get("entry")
                    .cloned()
                    .unwrap_or_else(|| Json::obj(vec![]));
                let level = entry.get("level").and_then(Json::as_str).unwrap_or("");
                let text = entry.get("text").and_then(Json::as_str).unwrap_or("");
                let url = entry.get("url").and_then(Json::as_str).unwrap_or("");
                lines.push(format!("log.{}: {} ({})", level, text, url));
            }
            "Network.loadingFailed" => {
                let request_id = params.get("requestId").and_then(Json::as_str).unwrap_or("");
                let url = urls
                    .iter()
                    .find(|(id, _)| id == request_id)
                    .map(|(_, url)| url.as_str())
                    .unwrap_or("?");
                let error_text = params.get("errorText").and_then(Json::as_str).unwrap_or("");
                let ty = params.get("type").and_then(Json::as_str).unwrap_or("");
                lines.push(format!(
                    "requestfailed: {} {} type={}",
                    url, error_text, ty
                ));
            }
            "Page.domContentEventFired" | "Page.loadEventFired" => {
                lines.push(method.to_string());
            }
            _ => {}
        }
    }
    if dropped != 0 {
        lines.push(format!("... {} CDP diagnostic events dropped", dropped));
    }
    lines
}

fn finish(checker: &Checker) -> i32 {
    println!();
    let executed = checker.passed + checker.failures.len() as i64;
    println!(
        "passed: {}, failed: {}",
        checker.passed,
        checker.failures.len()
    );
    if !checker.failures.is_empty() {
        println!("failures: {}", python_list_repr(&checker.failures));
    }
    if executed != checker.expected {
        println!(
            "expected {} checks, but executed {}",
            checker.expected, executed
        );
        return 1;
    }
    if !checker.failures.is_empty() {
        return 1;
    }
    println!("all checks passed");
    0
}
