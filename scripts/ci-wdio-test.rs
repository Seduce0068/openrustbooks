#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

use std::env;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn repo_root() -> PathBuf {
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("Cargo.toml").exists() {
        return cwd;
    }
    if let Some(parent) = cwd.parent() {
        if parent.join("Cargo.toml").exists() {
            return parent.to_path_buf();
        }
    }
    cwd
}

fn command_exists(cmd: &str) -> bool {
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let p = dir.join(cmd);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(&p) {
                    if meta.is_file() && (meta.permissions().mode() & 0o111 != 0) {
                        return true;
                    }
                }
            }
            #[cfg(not(unix))]
            {
                if p.is_file() {
                    return true;
                }
            }
        }
    }
    false
}

fn check_lock_clean(root: &std::path::Path, label: &str, files: &[&str]) -> bool {
    // git diff --exit-code HEAD -- files
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(root).arg("diff").arg("--exit-code").arg("HEAD").arg("--");
    for f in files {
        cmd.arg(f);
    }
    match cmd.status() {
        Ok(s) if s.success() => true,
        _ => {
            eprintln!("wdio: {} has uncommitted changes vs HEAD", label);
            // print diff
            let mut c2 = Command::new("git");
            c2.arg("-C").arg(root).arg("diff").arg("HEAD").arg("--");
            for f in files {
                c2.arg(f);
            }
            let _ = c2.status();
            false
        }
    }
}

#[allow(unused_assignments)]
fn main() -> ExitCode {
    let root = repo_root();
    let web_port: u16 = 1420;

    // required commands
    for cmd in ["cargo", "trunk", "curl", "npm", "node", "ss", "setsid", "git", "ps"] {
        if !command_exists(cmd) {
            eprintln!("wdio: required command not found: {}", cmd);
            return ExitCode::from(1);
        }
    }

    let _ = std::env::set_current_dir(&root);

    // check locks clean
    if !check_lock_clean(&root, "Cargo.lock", &["Cargo.lock"]) {
        return ExitCode::from(1);
    }
    if !check_lock_clean(&root, "package-lock.json", &["package-lock.json"]) {
        return ExitCode::from(1);
    }

    println!("wdio: checking npm dependency tree (npm ls --depth=0)");
    let status = Command::new("npm").args(["ls", "--depth=0"]).status();
    match status {
        Ok(s) if s.success() => {}
        _ => {
            eprintln!("wdio: npm dependencies are inconsistent; run 'npm ci' first");
            return ExitCode::from(1);
        }
    }

    // check port free before build
    let listeners = match Command::new("ss")
        .args(["-H", "-ltn", &format!("sport = :{}", web_port)])
        .output()
    {
        Ok(o) => o,
        Err(_) => {
            eprintln!("wdio: failed to inspect port {}", web_port);
            return ExitCode::from(1);
        }
    };
    let lstr = String::from_utf8_lossy(&listeners.stdout);
    if !lstr.trim().is_empty() {
        eprintln!("wdio: port {} is already in use (before build); refusing to start trunk", web_port);
        eprintln!("{}", lstr);
        return ExitCode::from(1);
    }

    println!("wdio: building debug desktop binary with wdio feature (--locked)");
    let status = Command::new("cargo")
        .args(["build", "-p", "openrustbooks-desktop", "--features", "wdio", "--locked"])
        .status();
    match status {
        Ok(s) if s.success() => {}
        _ => return ExitCode::from(1),
    }

    if !check_lock_clean(&root, "Cargo.lock (after build)", &["Cargo.lock"]) {
        return ExitCode::from(1);
    }
    if !check_lock_clean(&root, "package-lock.json (after build)", &["package-lock.json"]) {
        return ExitCode::from(1);
    }

    // port free before trunk
    let listeners = match Command::new("ss")
        .args(["-H", "-ltn", &format!("sport = :{}", web_port)])
        .output()
    {
        Ok(o) => o,
        Err(_) => {
            eprintln!("wdio: failed to inspect port {}", web_port);
            return ExitCode::from(1);
        }
    };
    let lstr = String::from_utf8_lossy(&listeners.stdout);
    if !lstr.trim().is_empty() {
        eprintln!("wdio: port {} is already in use (before trunk start); refusing to start trunk", web_port);
        eprintln!("{}", lstr);
        return ExitCode::from(1);
    }

    let tmp_dir = std::env::temp_dir().join(format!("wdio-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let trunk_log = tmp_dir.join("trunk.log");
    let trunk_pgid_file = tmp_dir.join("trunk.pgid");

    println!("wdio: starting trunk dev server on port {}", web_port);

    // launch setsid bash -c '...' _ pgidfile root/web port
    let script = format!(
        "echo \"$$\" > \"{}\"\ncd \"{}\"\nexec trunk serve --port \"{}\" --locked --offline",
        trunk_pgid_file.display(),
        root.join("web").display(),
        web_port
    );
    let child = Command::new("setsid")
        .arg("bash")
        .arg("-c")
        .arg(&script)
        .stdout(std::fs::File::create(&trunk_log).unwrap_or_else(|_| {
            // fallback /dev/null
            std::fs::File::create("/dev/null").unwrap()
        }))
        .stderr(std::process::Stdio::null())
        .spawn();
    // Actually redirect both stdout/stderr to trunk_log
    // Redo properly:
    let _ = child;
    let log_file = std::fs::OpenOptions::new().create(true).append(true).open(&trunk_log).unwrap();
    let child = Command::new("setsid")
        .arg("bash")
        .arg("-c")
        .arg(&script)
        .stdout(log_file.try_clone().unwrap())
        .stderr(log_file)
        .spawn();

    let mut trunk_launcher_pid: Option<u32> = None;
    let trunk_pgid: String;
    match child {
        Ok(c) => {
            trunk_launcher_pid = Some(c.id());
            // don't wait now
        }
        Err(e) => {
            eprintln!("wdio: failed to start trunk: {}", e);
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return ExitCode::from(1);
        }
    }

    // wait for pgid file
    let mut pgid = String::new();
    for _ in 0..50 {
        if let Ok(content) = std::fs::read_to_string(&trunk_pgid_file) {
            if !content.trim().is_empty() {
                pgid = content.chars().filter(|c| c.is_ascii_digit()).collect();
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if pgid.is_empty() {
        eprintln!("wdio: could not determine trunk process group");
        // cleanup launcher
        if let Some(pid) = trunk_launcher_pid {
            let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
        }
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return ExitCode::from(1);
    }
    trunk_pgid = pgid;

    // ready loop
    let mut ready = false;
    for _ in 0..60 {
        // curl
        let curl_ok = Command::new("curl")
            .args(["--max-time", "5", "-fsS", "-o", "/dev/null", &format!("http://localhost:{}/", web_port)])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        // listener belongs to trunk: ss pids, check pgid
        let mut belongs = true;
        let ss_result = Command::new("ss")
            .args(["-H", "-ltnp", &format!("sport = :{}", web_port)])
            .output();
        let (ss_ok, ss_str_owned) = match &ss_result {
            Ok(o) => (true, String::from_utf8_lossy(&o.stdout).to_string()),
            Err(_) => (false, String::new()),
        };
        let ss_str = ss_str_owned.as_str();
        let _ = ss_ok;
        let pids: Vec<String> = ss_str
            .split_whitespace()
            .filter_map(|tok| {
                if let Some(rest) = tok.strip_prefix("pid=") {
                    // rest may have trailing comma
                    Some(rest.trim_end_matches(',').to_string())
                } else {
                    None
                }
            })
            .collect();
        // Actually ss output format: users:(("...",pid=123,fd=...)) ; grep -o 'pid=[0-9]*'
        // Let's re-extract with a simpler scan
        let mut pids2: Vec<String> = Vec::new();
        let mut i = 0;
        let bytes = ss_str.as_bytes();
        while i < bytes.len() {
            if bytes[i..].starts_with(b"pid=") {
                let start = i + 4;
                let mut end = start;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                pids2.push(String::from_utf8_lossy(&bytes[start..end]).to_string());
                i = end;
            } else {
                i += 1;
            }
        }
        let pids = if pids2.is_empty() { pids } else { pids2 };

        if curl_ok && !pids.is_empty() {
            belongs = true;
            for pid in &pids {
                let pgid_out = Command::new("ps")
                    .args(["-o", "pgid=", "-p", pid])
                    .output();
                let pg = match pgid_out {
                    Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
                    Err(_) => String::new(),
                };
                if pg.is_empty() || pg != trunk_pgid {
                    belongs = false;
                    break;
                }
            }
        } else {
            belongs = false;
        }

        if curl_ok && belongs {
            ready = true;
            break;
        }

        // check trunk process group alive
        let alive = Command::new("kill")
            .args(["-0", &format!("-{}", trunk_pgid)])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !alive {
            eprintln!("wdio: trunk serve terminated before becoming ready");
            // cleanup
            cleanup(&trunk_pgid, &trunk_launcher_pid, &trunk_log, &tmp_dir, true);
            return ExitCode::from(1);
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }

    if !ready {
        eprintln!("wdio: trunk serve did not become ready");
        cleanup(&trunk_pgid, &trunk_launcher_pid, &trunk_log, &tmp_dir, true);
        return ExitCode::from(1);
    }

    // lock clean after trunk serve
    if !check_lock_clean(&root, "Cargo.lock (after trunk serve)", &["Cargo.lock"]) {
        cleanup(&trunk_pgid, &trunk_launcher_pid, &trunk_log, &tmp_dir, true);
        return ExitCode::from(1);
    }
    if !check_lock_clean(&root, "package-lock.json (after trunk serve)", &["package-lock.json"]) {
        cleanup(&trunk_pgid, &trunk_launcher_pid, &trunk_log, &tmp_dir, true);
        return ExitCode::from(1);
    }

    // env
    env::set_var("GDK_BACKEND", env::var("GDK_BACKEND").unwrap_or_else(|_| "x11".to_string()));
    if env::var("DISPLAY").unwrap_or_default().is_empty() {
        eprintln!("wdio: DISPLAY must be set (e.g. :1 or an Xvfb display)");
        cleanup(&trunk_pgid, &trunk_launcher_pid, &trunk_log, &tmp_dir, true);
        return ExitCode::from(1);
    }

    println!("wdio: running WebdriverIO specs");
    let wdio_status = Command::new("npm").args(["run", "test:wdio"]).status();
    let wdio_rc = wdio_status.map(|s| s.code().unwrap_or(1)).unwrap_or(1);

    // lock clean before cleanup
    let _ = check_lock_clean(&root, "Cargo.lock (before cleanup)", &["Cargo.lock"]);
    let _ = check_lock_clean(&root, "package-lock.json (before cleanup)", &["package-lock.json"]);

    cleanup(&trunk_pgid, &trunk_launcher_pid, &trunk_log, &tmp_dir, wdio_rc != 0);

    if wdio_rc == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(wdio_rc as u8)
    }
}

fn cleanup(pgid: &str, launcher_pid: &Option<u32>, trunk_log: &std::path::Path, tmp_dir: &std::path::Path, show_log: bool) {
    if show_log && trunk_log.exists() {
        if let Ok(meta) = std::fs::metadata(trunk_log) {
            if meta.len() > 0 {
                eprintln!("wdio: trunk log ({}):", trunk_log.display());
                if let Ok(content) = std::fs::read_to_string(trunk_log) {
                    eprintln!("{}", content);
                }
            }
        }
    }
    // kill process group
    if !pgid.is_empty() {
        let _ = Command::new("kill").args(["-TERM", &format!("-{}", pgid)]).status();
        std::thread::sleep(std::time::Duration::from_secs(1));
        // check alive
        let alive = Command::new("kill").args(["-0", &format!("-{}", pgid)]).status().map(|s| s.success()).unwrap_or(false);
        if alive {
            let _ = Command::new("kill").args(["-KILL", &format!("-{}", pgid)]).status();
        }
    }
    if let Some(pid) = launcher_pid {
        let alive = Command::new("kill").args(["-0", &pid.to_string()]).status().map(|s| s.success()).unwrap_or(false);
        if alive {
            let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
            std::thread::sleep(std::time::Duration::from_millis(200));
            let alive = Command::new("kill").args(["-0", &pid.to_string()]).status().map(|s| s.success()).unwrap_or(false);
            if alive {
                let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).status();
            }
        }
        let _ = Command::new("wait").arg(pid.to_string()).status();
    }
    let _ = std::fs::remove_dir_all(tmp_dir);
}
