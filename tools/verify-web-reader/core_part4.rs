fn json_number_literal(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{}", value)
    }
}

fn fetch_json_targets(debug_port: u16) -> Option<Json> {
    let body = http_get(
        debug_port,
        "/json",
        Duration::from_secs_f64(1.0),
    )
    .ok()?;
    let parsed = Json::parse(&body).ok()?;
    if parsed.as_array().is_some() {
        Some(parsed)
    } else {
        None
    }
}

fn snapshot_target_ids(debug_port: u16) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    if let Some(targets) = fetch_json_targets(debug_port) {
        if let Some(items) = targets.as_array() {
            for item in items {
                if let Some(id) = item.get("id").and_then(Json::as_str) {
                    ids.insert(id.to_string());
                }
            }
        }
    }
    ids
}

fn drain_chrome_stderr(
    stderr: impl std::io::Read + Send + 'static,
    browser_ws_queue: mpsc::Sender<String>,
) {
    let reader = BufReader::new(stderr);
    for raw in reader.lines().map_while(Result::ok) {
        if let Some(ws) = extract_browser_ws(&raw) {
            let _ = browser_ws_queue.send(ws);
        }
    }
}

fn extract_browser_ws(line: &str) -> Option<String> {
    let marker = "DevTools listening on ";
    let pos = line.find(marker)?;
    let rest = &line[pos + marker.len()..];
    let token = rest.split_whitespace().next()?;
    let prefix = "ws://";
    if !token.starts_with(prefix) {
        return None;
    }
    let after = &token[prefix.len()..];
    let (_addr, path) = after.split_once('/')?;
    if !path.starts_with("devtools/browser/") {
        return None;
    }
    let id = &path["devtools/browser/".len()..];
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    Some(token.to_string())
}

fn wait_for_browser_ws(
    receiver: &mpsc::Receiver<String>,
    timeout: f64,
    debug_port: u16,
) -> Res<String> {
    let deadline = deadline_after(timeout);
    while Instant::now() < deadline {
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_secs_f64();
        if remaining <= 0.0 {
            break;
        }
        let wait = remaining.min(0.2);
        match receiver.recv_timeout(Duration::from_secs_f64(wait.max(0.001))) {
            Ok(ws) => return Ok(ws),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    Err(format!(
        "起動した Chrome の DevTools listening 行を stderr から取得できませんでした（タイムアウト {}s。デバッグポート {} をバインドできなかった可能性があります）",
        format_float(timeout),
        debug_port
    ))
}

fn parse_ws_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("ws://")
        .ok_or_else(|| format!("WebSocket URL が ws:// で始まりません: {}", url))?;
    let (authority, path) = rest
        .split_once('/')
        .ok_or_else(|| format!("WebSocket URL にパスがありません: {}", url))?;
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>()
                .map_err(|_| format!("WebSocket URL のポートが不正です: {}", url))?,
        ),
        None => (authority.to_string(), 80),
    };
    Ok((host, port, format!("/{}", path)))
}

#[derive(Clone, Debug)]
struct PageTarget {
    id: String,
    url: String,
    ws_url: String,
}

fn select_page_target(
    browser_ws_url: &str,
    known_ids: &BTreeSet<String>,
) -> Res<PageTarget> {
    let ws_base = browser_ws_url
        .rsplit_once("/devtools/browser/")
        .map(|(base, _)| format!("{}/devtools/page/", base))
        .ok_or_else(|| format!("browser WS URL の形式が不正です: {}", browser_ws_url))?;
    let (host, port, path) = parse_ws_url(browser_ws_url)?;
    let ws = WebSocket::connect(&host, port, &path, Duration::from_secs_f64(CDP_RECV_TIMEOUT))
        .map_err(|e| format!("browser WS 接続に失敗しました: {} ({})", e.message, browser_ws_url))?;
    let mut cdp = Cdp::new(ws);
    let deadline = deadline_after(TARGET_SELECT_TIMEOUT);
    while Instant::now() < deadline {
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_secs_f64();
        if remaining <= 0.0 {
            break;
        }
        let response = cdp.send(
            "Target.getTargets",
            Json::obj(vec![]),
            remaining.min(2.0),
        )?;
        let empty = Json::Arr(vec![]);
        let targets = response
            .get("result")
            .and_then(|r| r.get("targetInfos"))
            .and_then(Json::as_array)
            .unwrap_or(&[]);
        let pages: Vec<&Json> = targets
            .iter()
            .filter(|t| t.get("type").and_then(Json::as_str) == Some("page"))
            .collect();
        let _ = empty;
        let fresh: Vec<&Json> = pages
            .iter()
            .copied()
            .filter(|t| {
                t.get("targetId")
                    .and_then(Json::as_str)
                    .map(|id| !known_ids.contains(id))
                    .unwrap_or(false)
            })
            .collect();
        let mut candidates: Vec<&Json> = if !fresh.is_empty() { fresh } else { pages };
        let blanks: Vec<&Json> = candidates
            .iter()
            .copied()
            .filter(|t| t.get("url").and_then(Json::as_str) == Some("about:blank"))
            .collect();
        if !blanks.is_empty() {
            candidates = blanks;
        }
        if candidates.len() > 1 {
            let rendered: Vec<String> = candidates
                .iter()
                .map(|t| {
                    format!(
                        "({}, {})",
                        t.get("targetId").map(|v| v.py_repr()).unwrap_or_else(|| "None".to_string()),
                        t.get("url").map(|v| v.py_repr()).unwrap_or_else(|| "None".to_string())
                    )
                })
                .collect();
            return Err(format!(
                "起動 Chrome の page target が複数見つかり、接続先を一意に決められませんでした（browser={}, candidates=[{}]）",
                browser_ws_url,
                rendered.join(", ")
            ));
        }
        if candidates.len() == 1 {
            let target = candidates[0];
            let id = target
                .get("targetId")
                .and_then(Json::as_str)
                .ok_or_else(|| "page target の targetId がありません".to_string())?
                .to_string();
            let url = target
                .get("url")
                .and_then(Json::as_str)
                .unwrap_or("about:blank")
                .to_string();
            return Ok(PageTarget {
                ws_url: format!("{}{}", ws_base, id),
                id,
                url,
            });
        }
        sleep_secs(0.2);
    }
    Err(format!(
        "起動 Chrome に about:blank の page target が見つかりませんでした（タイムアウト {}s, browser={}）",
        format_float(TARGET_SELECT_TIMEOUT),
        browser_ws_url
    ))
}

fn resolve_default_dist() -> PathBuf {
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut cursor = cwd.as_path();
    loop {
        let candidate = cursor.join("web").join("dist");
        if cursor.join("Cargo.toml").is_file() && candidate.is_dir() {
            return candidate;
        }
        match cursor.parent() {
            Some(parent) => cursor = parent,
            None => break,
        }
    }
    cwd.join("web").join("dist")
}

struct Args {
    dist: PathBuf,
    chrome: String,
    port: u16,
    debug_port: u16,
    self_test: bool,
}

fn usage() -> String {
    "Usage: verify-web-reader.rs [--dist DIST] [--chrome CHROME] [--port PORT] [--debug-port DEBUG_PORT] [--self-test]".to_string()
}

fn parse_args() -> Result<Args, (i32, String)> {
    let mut dist = resolve_default_dist();
    let mut chrome = "google-chrome".to_string();
    let mut port = DEFAULT_PORT;
    let mut debug_port = DEFAULT_DEBUG_PORT;
    let mut self_test = false;
    let mut args = env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dist" => {
                let value = match args.next() {
                    Some(v) => v,
                    None => return Err((2, format!("--dist に値が必要です\n{}", usage()))),
                };
                dist = PathBuf::from(value);
            }
            "--chrome" => {
                chrome = match args.next() {
                    Some(v) => v,
                    None => return Err((2, format!("--chrome に値が必要です\n{}", usage()))),
                };
            }
            "--port" => {
                let value = match args.next() {
                    Some(v) => v,
                    None => return Err((2, format!("--port に値が必要です\n{}", usage()))),
                };
                port = value
                    .parse::<u16>()
                    .map_err(|_| (2, format!("--port が不正です: {}\n{}", value, usage())))?;
            }
            "--debug-port" => {
                let value = match args.next() {
                    Some(v) => v,
                    None => return Err((2, format!("--debug-port に値が必要です\n{}", usage()))),
                };
                debug_port = value
                    .parse::<u16>()
                    .map_err(|_| (2, format!("--debug-port が不正です: {}\n{}", value, usage())))?;
            }
            "-h" | "--help" => return Err((0, usage())),
            "--self-test" => self_test = true,
            other => return Err((2, format!("不明な引数です: {}\n{}", other, usage()))),
        }
    }
    Ok(Args {
        dist,
        chrome,
        port,
        debug_port,
        self_test,
    })
}

fn make_profile_dir() -> Result<PathBuf, String> {
    let base = env::temp_dir();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0..100u32 {
        let dir = base.join(format!("orb-chrome-{}-{}-{}", std::process::id(), stamp, attempt));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("一時プロファイルを作成できません: {}", e)),
        }
    }
    Err("一時プロファイルの作成に失敗しました".to_string())
}

struct Cleanup {
    chrome: Option<Child>,
    profile: Option<PathBuf>,
    sample_dir: Option<PathBuf>,
}

impl Cleanup {
    fn terminate_chrome(&mut self) {
        if let Some(mut child) = self.chrome.take() {
            if let Ok(pid) = child.id().to_string().parse::<i32>() {
                let _ = Command::new("kill")
                    .arg("-TERM")
                    .arg(pid.to_string())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let deadline = deadline_after(10.0);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                        sleep_secs(0.05);
                    }
                    Err(_) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.terminate_chrome();
        if let Some(profile) = self.profile.take() {
            let _ = fs::remove_dir_all(profile);
        }
        if let Some(sample_dir) = self.sample_dir.take() {
            let _ = fs::remove_dir_all(sample_dir);
        }
    }
}

fn run_self_test() -> i32 {
    let mut failures: Vec<String> = Vec::new();
    let sha_hex: String = sha1(b"abc").iter().map(|b| format!("{:02x}", b)).collect();
    if sha_hex != "a9993e364706816aba3e25717850c26c9cd0d89d" {
        failures.push(format!("sha1 mismatch: {}", sha_hex));
    }
    if base64_decode(&base64_encode(b"openrustbooks")).ok().as_deref() != Some(b"openrustbooks".as_slice()) {
        failures.push("base64 roundtrip failed".to_string());
    }
    if crc32(b"123456789") != 0xcbf4_3926 {
        failures.push("crc32 mismatch".to_string());
    }
    if adler32(b"Wikipedia") != 0x11e6_0398 {
        failures.push("adler32 mismatch".to_string());
    }
    let one = png_1x1();
    if one.len() != 70 || !one.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        failures.push("png_1x1 mismatch".to_string());
    }
    let tall = tall_png(4, 3);
    if !tall.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])
        || tall.get(16..24) != Some(&[0, 0, 0, 4, 0, 0, 0, 3][..])
    {
        failures.push("tall_png header mismatch".to_string());
    }
    let zip = build_zip(&[("mimetype", b"application/epub+zip")]);
    if !zip.starts_with(&[0x50, 0x4b, 0x03, 0x04]) {
        failures.push("build_zip signature mismatch".to_string());
    }
    match Json::parse(r#"{"a":1,"b":["x",true]}"#) {
        Ok(value)
            if value.get_i64("a", 0) == 1
                && value
                    .get("b")
                    .and_then(Json::as_array)
                    .is_some_and(|items| items.len() == 2 && items[0].as_str() == Some("x")) => {}
        _ => failures.push("JSON parse mismatch".to_string()),
    }
    if js_string("a\"b") != "\"a\\\"b\"" {
        failures.push("js_string mismatch".to_string());
    }
    if contrast_ratio("#000000", "#ffffff") < 20.9 {
        failures.push("contrast_ratio mismatch".to_string());
    }
    if !scroll_read_expr(READER_CONTENT, "0").contains("scrollTop") {
        failures.push("scroll_read_expr mismatch".to_string());
    }
    if failures.is_empty() {
        println!("verify-web-reader self-test OK");
        0
    } else {
        for failure in failures {
            eprintln!("ERROR: {}", failure);
        }
        1
    }
}

fn run_main() -> i32 {
    let args = match parse_args() {
        Ok(args) => args,
        Err((code, message)) => {
            if code == 0 {
                println!("{}", message);
            } else {
                eprintln!("{}", message);
            }
            return code;
        }
    };
    if args.self_test {
        return run_self_test();
    }
    let dist = match fs::canonicalize(&args.dist) {
        Ok(path) => path,
        Err(_) => args.dist.clone(),
    };
    if !dist.join("index.html").is_file() {
        eprintln!("index.html が見つかりません: {}", dist.display());
        return 2;
    }
    let sample_dir = env::temp_dir().join("openrustbooks-e2e");
    let sample = sample_dir.join("sample.epub");
    let sample2 = sample_dir.join("sample2.epub");
    let regression_epub = sample_dir.join("regression.epub");
    if let Err(err) = build_sample(&sample) {
        eprintln!("{}", err);
        return 1;
    }
    if let Err(err) = fs::create_dir_all(&sample_dir) {
        eprintln!("サンプルディレクトリを作成できません: {}", err);
        return 1;
    }
    let sample2_bytes = build_sample_epub2();
    if let Err(err) = fs::write(&sample2, sample2_bytes) {
        eprintln!("EPUB2 サンプルを書き込めません: {}", err);
        return 1;
    }
    if let Err(err) = HttpServer::start(dist.clone(), args.port) {
        eprintln!("静的配信サーバを起動できません: {}", err);
        return 1;
    }
    let known_ids = snapshot_target_ids(args.debug_port);
    if !known_ids.is_empty() {
        println!(
            "既存 Chrome の target を {} 件検出（ポート {}）。起動 Chrome 自身の browser WS を使って接続先を特定します。",
            known_ids.len(),
            args.debug_port
        );
    }
    let profile = match make_profile_dir() {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("{}", err);
            let _ = fs::remove_dir_all(&sample_dir);
            return 1;
        }
    };
    let mut chrome = match Command::new(&args.chrome)
        .args([
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--disable-dev-shm-usage",
            &format!("--remote-debugging-port={}", args.debug_port),
            &format!("--user-data-dir={}", profile.display()),
            "--window-size=1280,900",
            "about:blank",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            eprintln!("Chrome を起動できません: {}: {}", args.chrome, err);
            let _ = fs::remove_dir_all(&profile);
            let _ = fs::remove_dir_all(&sample_dir);
            return 1;
        }
    };
    let stderr = chrome.stderr.take();
    let (tx, rx) = mpsc::channel::<String>();
    if let Some(stderr) = stderr {
        let _ = thread::Builder::new().spawn(move || drain_chrome_stderr(stderr, tx));
    }
    let mut cleanup = Cleanup {
        chrome: Some(chrome),
        profile: Some(profile),
        sample_dir: Some(sample_dir),
    };
    let result = (|| -> Res<i32> {
        let browser_ws_url = wait_for_browser_ws(&rx, 10.0, args.debug_port)?;
        let target = select_page_target(&browser_ws_url, &known_ids)?;
        println!("接続先 page target: {} ({})", target.id, target.url);
        let (host, port, path) = parse_ws_url(&target.ws_url)?;
        let ws = WebSocket::connect(&host, port, &path, Duration::from_secs_f64(CDP_RECV_TIMEOUT))
            .map_err(|e| format!("page WS 接続に失敗しました: {}", e.message))?;
        let cdp = Cdp::new(ws);
        let mut ctx = Ctx {
            cdp,
            checker: Checker::empty(),
            sample,
            sample2,
            port: args.port,
            regression_epub,
        };
        Ok(run_checks(&mut ctx))
    })();
    cleanup.terminate_chrome();
    match result {
        Ok(code) => code,
        Err(err) => {
            eprintln!("E2E 失敗 (RuntimeError): {}", err);
            1
        }
    }
}

fn run_checks(ctx: &mut Ctx) -> i32 {
    ctx.checker = Checker::new(305);
    match _run_checks(ctx) {
        Ok(code) => code,
        Err(err) => {
            println!("--- CDP エラー: {} ---", err);
            println!("--- startup diagnostics [CDP タイムアウト] ---");
            for line in format_cdp_diagnostics(&mut ctx.cdp) {
                println!("  {}", line);
            }
            println!("--- end startup diagnostics ---");
            let _ = finish(&ctx.checker);
            eprintln!("E2E 失敗 (RuntimeError): {}", err);
            1
        }
    }
}

fn _run_checks(ctx: &mut Ctx) -> Res<i32> {
    ctx.send_no_params("Page.enable")?;
    ctx.send_no_params("Runtime.enable")?;
    ctx.send_no_params("Log.enable")?;
    ctx.send_no_params("Network.enable")?;
    ctx.send_no_params("DOM.enable")?;
    ctx.send(
        "Page.addScriptToEvaluateOnNewDocument",
        Json::obj(vec![("source", Json::str(BOOT_PROBE))]),
    )?;
    ctx.send(
        "Page.addScriptToEvaluateOnNewDocument",
        Json::obj(vec![("source", Json::str(CLS_PROBE))]),
    )?;
    ctx.send(
        "Page.navigate",
        Json::obj(vec![(
            "url",
            Json::owned(format!("http://127.0.0.1:{}/reader/e2e", ctx.port)),
        )]),
    )?;
    let reader_selector = "document.querySelector('.reader-container') !== null";
    let mut mounted = ctx.wait_until_default(reader_selector)?;
    if !mounted {
        ctx.dump_startup_diagnostics("初回マウント待ちタイムアウト");
        ctx.send(
            "Page.reload",
            Json::obj(vec![("ignoreCache", Json::from_bool(true))]),
        )?;
        mounted = ctx.wait_until_default(reader_selector)?;
        if !mounted {
            ctx.dump_startup_diagnostics("リロード後もマウントせず");
        }
    }
    ctx.check_simple("Reader ルートが表示される", mounted);
    if !mounted {
        return Ok(finish(&ctx.checker));
    }
    if let Some(code) = checks_1(ctx)? {
        return Ok(code);
    }
    checks_2(ctx)?;
    checks_3a(ctx)?;
    checks_3b(ctx)?;
    checks_4a(ctx)?;
    checks_4b(ctx)?;
    checks_5a(ctx)?;
    checks_5b(ctx)?;
    checks_6(ctx)?;
    checks_7(ctx)?;
    checks_8(ctx)?;
    checks_9(ctx)?;
    Ok(finish(&ctx.checker))
}
