// Minimal std-only HTTP GET, static HTTP server, and RFC 6455 WebSocket client.

fn __net_find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn __net_is_timeout_kind(kind: std::io::ErrorKind) -> bool {
    matches!(
        kind,
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

fn __net_ws_io_error(err: &std::io::Error, context: &str) -> WsError {
    WsError {
        timeout: __net_is_timeout_kind(err.kind()),
        message: format!("{context}: {err}"),
    }
}

fn __net_remaining_until(deadline: std::time::Instant) -> Result<std::time::Duration, WsError> {
    let now = std::time::Instant::now();
    match deadline.checked_duration_since(now) {
        Some(d) if !d.is_zero() => Ok(d),
        _ => Err(WsError {
            timeout: true,
            message: "websocket operation timed out".to_string(),
        }),
    }
}

// ---- HTTP GET -------------------------------------------------------------

struct __NetHttpReader {
    stream: std::net::TcpStream,
    buf: Vec<u8>,
    pos: usize,
}

impl __NetHttpReader {
    fn available(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn compact(&mut self) {
        if self.pos == 0 {
            return;
        }
        if self.pos >= self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        } else if self.pos >= 8192 {
            let remaining = self.buf.len() - self.pos;
            self.buf.copy_within(self.pos.., 0);
            self.buf.truncate(remaining);
            self.pos = 0;
        }
    }

    fn read_more(&mut self) -> Result<bool, String> {
        use std::io::Read;
        self.compact();
        let mut tmp = [0u8; 8192];
        loop {
            match self.stream.read(&mut tmp) {
                Ok(0) => return Ok(false),
                Ok(n) => {
                    self.buf.extend_from_slice(&tmp[..n]);
                    return Ok(true);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("read HTTP response failed: {e}")),
            }
        }
    }

    fn fill_until(&mut self, needed: usize) -> Result<(), String> {
        while self.available() < needed {
            if !self.read_more()? {
                return Err("unexpected end of HTTP response body".to_string());
            }
        }
        Ok(())
    }

    fn read_exact_into(&mut self, n: usize, out: &mut Vec<u8>) -> Result<(), String> {
        self.fill_until(n)?;
        out.extend_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(())
    }

    fn read_line(&mut self) -> Result<String, String> {
        loop {
            if let Some(rel) = __net_find_subslice(&self.buf[self.pos..], b"\r\n") {
                let line = std::str::from_utf8(&self.buf[self.pos..self.pos + rel])
                    .map_err(|_| "HTTP chunk line is not valid UTF-8".to_string())?
                    .to_string();
                self.pos += rel + 2;
                return Ok(line);
            }
            if self.available() > 64 * 1024 {
                return Err("HTTP chunk line too long".to_string());
            }
            if !self.read_more()? {
                return Err("unexpected end of HTTP chunked response".to_string());
            }
        }
    }

    fn read_to_eof(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        out.extend_from_slice(&self.buf[self.pos..]);
        self.pos = self.buf.len();
        while self.read_more()? {
            out.extend_from_slice(&self.buf[self.pos..]);
            self.pos = self.buf.len();
        }
        Ok(())
    }
}

pub fn http_get(
    port: u16,
    path: &str,
    timeout: std::time::Duration,
) -> Result<String, String> {
    use std::io::{Read, Write};

    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = std::net::TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("HTTP connect to 127.0.0.1:{port} failed: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("set HTTP read timeout failed: {e}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("set HTTP write timeout failed: {e}"))?;

    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("HTTP write failed: {e}"))?;

    let mut buf = Vec::new();
    let header_end = loop {
        if let Some(pos) = __net_find_subslice(&buf, b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            return Err("HTTP response headers too large".to_string());
        }
        let mut chunk = [0u8; 4096];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => {
                    return Err("HTTP connection closed before response headers".to_string())
                }
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("read HTTP response headers failed: {e}")),
            }
        }
    };

    let head = std::str::from_utf8(&buf[..header_end])
        .map_err(|_| "HTTP response headers are not valid UTF-8".to_string())?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut status_parts = status_line.split_whitespace();
    let version = status_parts.next().unwrap_or("");
    let status_code = status_parts
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("invalid HTTP status line: {status_line:?}"))?;
    if !version.starts_with("HTTP/") {
        return Err(format!("invalid HTTP status line: {status_line:?}"));
    }
    if !(200..=299).contains(&status_code) {
        return Err(format!("HTTP request {path} failed with status: {status_line}"));
    }

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                content_length = Some(
                    value
                        .parse::<usize>()
                        .map_err(|_| format!("invalid Content-Length: {value:?}"))?,
                );
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                if value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("chunked"))
                {
                    chunked = true;
                }
            }
        }
    }

    let mut reader = __NetHttpReader {
        stream,
        buf,
        pos: header_end + 4,
    };
    let mut body = Vec::new();
    if chunked {
        loop {
            let line = reader.read_line()?;
            let size_token = line.split(';').next().unwrap_or("").trim();
            if size_token.is_empty() {
                return Err("invalid HTTP chunk size line".to_string());
            }
            let size = usize::from_str_radix(size_token, 16)
                .map_err(|_| format!("invalid HTTP chunk size: {size_token:?}"))?;
            if size == 0 {
                loop {
                    let trailer = reader.read_line()?;
                    if trailer.is_empty() {
                        break;
                    }
                }
                break;
            }
            reader.read_exact_into(size, &mut body)?;
            let mut crlf = Vec::with_capacity(2);
            reader.read_exact_into(2, &mut crlf)?;
            if crlf.as_slice() != b"\r\n" {
                return Err("missing CRLF after HTTP chunk".to_string());
            }
        }
    } else if let Some(len) = content_length {
        reader.read_exact_into(len, &mut body)?;
    } else {
        reader.read_to_eof(&mut body)?;
    }

    String::from_utf8(body).map_err(|e| format!("HTTP response body is not valid UTF-8: {e}"))
}

// ---- Static HTTP server ---------------------------------------------------

pub struct HttpServer {
    _private: (),
}

impl HttpServer {
    pub fn start(
        dist_dir: std::path::PathBuf,
        port: u16,
    ) -> Result<HttpServer, String> {
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
            .map_err(|e| format!("failed to bind 127.0.0.1:{port}: {e}"))?;
        std::thread::spawn(move || {
            for incoming in listener.incoming() {
                match incoming {
                    Ok(stream) => {
                        let dist = dist_dir.clone();
                        std::thread::spawn(move || {
                            HttpServer::handle_connection(stream, dist);
                        });
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
        });
        Ok(HttpServer { _private: () })
    }

    fn handle_connection(mut stream: std::net::TcpStream, dist_dir: std::path::PathBuf) {
        use std::io::Read;

        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(5)));

        let mut req = Vec::new();
        let header_end = loop {
            if let Some(pos) = __net_find_subslice(&req, b"\r\n\r\n") {
                break pos;
            }
            if req.len() > 32 * 1024 {
                return;
            }
            let mut chunk = [0u8; 4096];
            match stream.read(&mut chunk) {
                Ok(0) => return,
                Ok(n) => req.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            }
        };

        let head = match std::str::from_utf8(&req[..header_end]) {
            Ok(text) => text,
            Err(_) => {
                HttpServer::send_plain(&mut stream, "400 Bad Request", "Bad Request\n", false);
                return;
            }
        };
        let request_line = head.split("\r\n").next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next();
        let target = parts.next();
        let version = parts.next();
        let (method, target, version) = match (method, target, version) {
            (Some(m), Some(t), Some(v)) => (m, t, v),
            _ => {
                HttpServer::send_plain(&mut stream, "400 Bad Request", "Bad Request\n", false);
                return;
            }
        };
        if !version.starts_with("HTTP/") {
            HttpServer::send_plain(&mut stream, "400 Bad Request", "Bad Request\n", false);
            return;
        }
        let head_only = match method {
            "GET" => false,
            "HEAD" => true,
            _ => {
                HttpServer::send_plain(
                    &mut stream,
                    "405 Method Not Allowed",
                    "Method Not Allowed\n",
                    false,
                );
                return;
            }
        };

        if !target.starts_with('/') {
            HttpServer::send_plain(&mut stream, "400 Bad Request", "Bad Request\n", head_only);
            return;
        }
        let raw_path = target.split('?').next().unwrap_or("");
        let decoded = match HttpServer::percent_decode(raw_path) {
            Some(path) => path,
            None => {
                HttpServer::send_plain(&mut stream, "400 Bad Request", "Bad Request\n", head_only);
                return;
            }
        };
        if decoded.contains('\0') {
            HttpServer::send_plain(&mut stream, "400 Bad Request", "Bad Request\n", head_only);
            return;
        }

        let mut components: Vec<&str> = Vec::new();
        for component in decoded.split('/') {
            match component {
                "" | "." => {}
                ".." => {
                    HttpServer::send_plain(
                        &mut stream,
                        "403 Forbidden",
                        "Forbidden\n",
                        head_only,
                    );
                    return;
                }
                other => components.push(other),
            }
        }
        let basename = components.last().copied().unwrap_or("");
        let rel = if components.is_empty() {
            "index.html".to_string()
        } else {
            components.join("/")
        };
        let candidate = dist_dir.join(&rel);

        let mut chosen: Option<(std::path::PathBuf, Vec<u8>)> = None;
        if let Ok(meta) = std::fs::metadata(&candidate) {
            if meta.is_file() {
                match std::fs::read(&candidate) {
                    Ok(bytes) => chosen = Some((candidate, bytes)),
                    Err(_) => {
                        HttpServer::send_plain(
                            &mut stream,
                            "500 Internal Server Error",
                            "Internal Server Error\n",
                            head_only,
                        );
                        return;
                    }
                }
            }
        }
        if chosen.is_none() && !basename.contains('.') {
            let index_path = dist_dir.join("index.html");
            if std::fs::metadata(&index_path)
                .map(|meta| meta.is_file())
                .unwrap_or(false)
            {
                match std::fs::read(&index_path) {
                    Ok(bytes) => chosen = Some((index_path, bytes)),
                    Err(_) => {
                        HttpServer::send_plain(
                            &mut stream,
                            "500 Internal Server Error",
                            "Internal Server Error\n",
                            head_only,
                        );
                        return;
                    }
                }
            }
        }

        match chosen {
            Some((path, body)) => {
                let content_type = HttpServer::content_type(&path);
                let _ = HttpServer::write_response(
                    &mut stream,
                    "200 OK",
                    content_type,
                    &body,
                    head_only,
                );
            }
            None => {
                HttpServer::send_plain(&mut stream, "404 Not Found", "Not Found\n", head_only);
            }
        }
    }

    fn percent_decode(input: &str) -> Option<String> {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                if i + 2 >= bytes.len() {
                    return None;
                }
                let hi = __net_hex_value(bytes[i + 1])?;
                let lo = __net_hex_value(bytes[i + 2])?;
                out.push((hi << 4) | lo);
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8(out).ok()
    }

    fn content_type(path: &std::path::Path) -> &'static str {
        let ext = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "html" | "htm" => "text/html; charset=utf-8",
            "js" | "mjs" => "text/javascript; charset=utf-8",
            "wasm" => "application/wasm",
            "css" => "text/css; charset=utf-8",
            "json" => "application/json",
            "webmanifest" => "application/manifest+json",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "ico" => "image/x-icon",
            _ => "application/octet-stream",
        }
    }

    fn send_plain(
        stream: &mut std::net::TcpStream,
        status: &str,
        body: &str,
        head_only: bool,
    ) {
        let _ = HttpServer::write_response(
            stream,
            status,
            "text/plain; charset=utf-8",
            body.as_bytes(),
            head_only,
        );
    }

    fn write_response(
        stream: &mut std::net::TcpStream,
        status: &str,
        content_type: &str,
        body: &[u8],
        head_only: bool,
    ) -> std::io::Result<()> {
        use std::io::Write;
        let header = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(header.as_bytes())?;
        if !head_only {
            stream.write_all(body)?;
        }
        stream.flush()
    }
}
