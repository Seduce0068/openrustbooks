fn __net_hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ---- WebSocket client -----------------------------------------------------

#[derive(Debug)]
pub struct WsError {
    pub timeout: bool,
    pub message: String,
}

impl std::fmt::Display for WsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for WsError {}

struct __NetWsFrame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

pub struct WebSocket {
    stream: std::net::TcpStream,
    read_buf: Vec<u8>,
    read_pos: usize,
    mask_counter: u64,
}

impl WebSocket {
    pub fn connect(
        host: &str,
        port: u16,
        path: &str,
        timeout: std::time::Duration,
    ) -> Result<WebSocket, WsError> {
        use std::io::{Read, Write};
        use std::net::ToSocketAddrs;

        let deadline = std::time::Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| WsError {
                timeout: false,
                message: "websocket timeout duration overflow".to_string(),
            })?;
        let addrs = (host, port).to_socket_addrs().map_err(|e| WsError {
            timeout: false,
            message: format!("resolve websocket host {host}:{port}: {e}"),
        })?;

        let mut stream_opt: Option<std::net::TcpStream> = None;
        let mut last_err: Option<std::io::Error> = None;
        for addr in addrs {
            let remaining = match __net_remaining_until(deadline) {
                Ok(d) => d,
                Err(_) => break,
            };
            match std::net::TcpStream::connect_timeout(&addr, remaining) {
                Ok(stream) => {
                    stream_opt = Some(stream);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }

        let mut stream = match stream_opt {
            Some(stream) => stream,
            None => {
                let expired = __net_remaining_until(deadline).is_err();
                let timed_out = last_err
                    .as_ref()
                    .map(|e| __net_is_timeout_kind(e.kind()))
                    .unwrap_or(expired);
                let message = match last_err {
                    Some(e) => format!("connect websocket {host}:{port} failed: {e}"),
                    None if expired => format!("connect websocket {host}:{port} timed out"),
                    None => format!("connect websocket {host}:{port} failed: no address"),
                };
                return Err(WsError { timeout: timed_out, message });
            }
        };
        let _ = stream.set_nodelay(true);

        const WS_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
        const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

        let request_path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        let request = format!(
            "GET {request_path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {WS_KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        let remaining = __net_remaining_until(deadline)?;
        stream
            .set_write_timeout(Some(remaining))
            .map_err(|e| __net_ws_io_error(&e, "set websocket write timeout"))?;
        stream
            .write_all(request.as_bytes())
            .map_err(|e| __net_ws_io_error(&e, "websocket handshake write"))?;

        let mut buf = Vec::new();
        let header_end = loop {
            if let Some(pos) = __net_find_subslice(&buf, b"\r\n\r\n") {
                break pos;
            }
            if buf.len() > 64 * 1024 {
                return Err(WsError {
                    timeout: false,
                    message: "websocket handshake headers too large".to_string(),
                });
            }
            let remaining = __net_remaining_until(deadline)?;
            stream
                .set_read_timeout(Some(remaining))
                .map_err(|e| __net_ws_io_error(&e, "set websocket read timeout"))?;
            let mut tmp = [0u8; 4096];
            match stream.read(&mut tmp) {
                Ok(0) => {
                    return Err(WsError {
                        timeout: false,
                        message: "websocket handshake connection closed".to_string(),
                    })
                }
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(__net_ws_io_error(&e, "websocket handshake read")),
            }
        };

        let head = std::str::from_utf8(&buf[..header_end]).map_err(|_| WsError {
            timeout: false,
            message: "websocket handshake response headers are not valid UTF-8".to_string(),
        })?;
        let mut lines = head.split("\r\n");
        let status_line = lines.next().unwrap_or("");
        let mut status_parts = status_line.split_whitespace();
        let version = status_parts.next().unwrap_or("");
        let status_code = status_parts.next();
        if !version.starts_with("HTTP/") || status_code != Some("101") {
            return Err(WsError {
                timeout: false,
                message: format!("websocket handshake failed: {status_line}"),
            });
        }

        let mut accept: Option<&str> = None;
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("sec-websocket-accept") {
                    accept = Some(value.trim());
                }
            }
        }
        let mut accept_input = Vec::with_capacity(WS_KEY.len() + WS_GUID.len());
        accept_input.extend_from_slice(WS_KEY.as_bytes());
        accept_input.extend_from_slice(WS_GUID.as_bytes());
        let expected_accept = base64_encode(&sha1(&accept_input));
        match accept {
            Some(actual) if actual == expected_accept => {}
            Some(actual) => {
                return Err(WsError {
                    timeout: false,
                    message: format!(
                        "websocket handshake bad Sec-WebSocket-Accept: {actual:?} (expected {expected_accept:?})"
                    ),
                })
            }
            None => {
                return Err(WsError {
                    timeout: false,
                    message: "websocket handshake missing Sec-WebSocket-Accept".to_string(),
                })
            }
        }

        let leftover = buf[header_end + 4..].to_vec();
        Ok(WebSocket {
            stream,
            read_buf: leftover,
            read_pos: 0,
            mask_counter: 1,
        })
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), WsError> {
        let deadline = std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(30))
            .ok_or_else(|| WsError {
                timeout: false,
                message: "websocket send timeout duration overflow".to_string(),
            })?;
        self.write_frame(1, text.as_bytes(), deadline)
    }

    pub fn recv_text(&mut self, timeout: std::time::Duration) -> Result<String, WsError> {
        let deadline = std::time::Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| WsError {
                timeout: false,
                message: "websocket recv timeout duration overflow".to_string(),
            })?;

        const MAX_MESSAGE: usize = 256 * 1024 * 1024;
        let mut message = Vec::new();
        let mut fragmented = false;
        loop {
            let frame = self.read_frame(deadline)?;
            match frame.opcode {
                0x1 => {
                    if fragmented {
                        return Err(WsError {
                            timeout: false,
                            message: "websocket protocol error: text frame during fragmented message"
                                .to_string(),
                        });
                    }
                    if message
                        .len()
                        .checked_add(frame.payload.len())
                        .map_or(true, |total| total > MAX_MESSAGE)
                    {
                        return Err(WsError {
                            timeout: false,
                            message: "websocket message too large".to_string(),
                        });
                    }
                    message.extend_from_slice(&frame.payload);
                    if frame.fin {
                        break;
                    }
                    fragmented = true;
                }
                0x0 => {
                    if !fragmented {
                        return Err(WsError {
                            timeout: false,
                            message: "websocket protocol error: unexpected continuation frame"
                                .to_string(),
                        });
                    }
                    if message
                        .len()
                        .checked_add(frame.payload.len())
                        .map_or(true, |total| total > MAX_MESSAGE)
                    {
                        return Err(WsError {
                            timeout: false,
                            message: "websocket message too large".to_string(),
                        });
                    }
                    message.extend_from_slice(&frame.payload);
                    if frame.fin {
                        break;
                    }
                }
                0x2 => {
                    return Err(WsError {
                        timeout: false,
                        message: "websocket protocol error: unexpected binary frame".to_string(),
                    })
                }
                0x8 => {
                    return Err(WsError {
                        timeout: false,
                        message: "websocket closed by peer".to_string(),
                    })
                }
                0x9 => {
                    self.write_frame(0xA, &frame.payload, deadline)?;
                }
                0xA => {}
                _ => {
                    return Err(WsError {
                        timeout: false,
                        message: format!(
                            "websocket protocol error: unsupported opcode {}",
                            frame.opcode
                        ),
                    })
                }
            }
        }

        String::from_utf8(message).map_err(|e| WsError {
            timeout: false,
            message: format!("websocket text message is not valid UTF-8: {e}"),
        })
    }

    fn next_mask(&mut self) -> [u8; 4] {
        let x = self.mask_counter;
        self.mask_counter = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        [
            (x as u8) ^ 0x37,
            ((x >> 8) as u8) ^ 0xfa,
            ((x >> 16) as u8) ^ 0x21,
            ((x >> 24) as u8) ^ 0x3d,
        ]
    }

    fn write_frame(
        &mut self,
        opcode: u8,
        payload: &[u8],
        deadline: std::time::Instant,
    ) -> Result<(), WsError> {
        use std::io::Write;

        let mut frame = Vec::with_capacity(14 + payload.len());
        frame.push(0x80 | (opcode & 0x0f));
        let len = payload.len();
        if len <= 125 {
            frame.push(0x80 | len as u8);
        } else if len <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = self.next_mask();
        frame.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() {
            frame.push(*b ^ mask[i & 3]);
        }

        let remaining = __net_remaining_until(deadline)?;
        self.stream
            .set_write_timeout(Some(remaining))
            .map_err(|e| __net_ws_io_error(&e, "set websocket write timeout"))?;
        self.stream
            .write_all(&frame)
            .map_err(|e| __net_ws_io_error(&e, "websocket write"))
    }

    fn read_exact_buffered(
        &mut self,
        n: usize,
        deadline: std::time::Instant,
    ) -> Result<Vec<u8>, WsError> {
        use std::io::Read;

        if n == 0 {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(n);
        let available = self.read_buf.len().saturating_sub(self.read_pos);
        let take = available.min(n);
        if take > 0 {
            out.extend_from_slice(&self.read_buf[self.read_pos..self.read_pos + take]);
            self.read_pos += take;
            if self.read_pos >= self.read_buf.len() {
                self.read_buf.clear();
                self.read_pos = 0;
            } else if self.read_pos >= 4096 {
                self.read_buf.drain(..self.read_pos);
                self.read_pos = 0;
            }
        }

        while out.len() < n {
            let remaining = __net_remaining_until(deadline)?;
            self.stream
                .set_read_timeout(Some(remaining))
                .map_err(|e| __net_ws_io_error(&e, "set websocket read timeout"))?;
            let need = n - out.len();
            let mut tmp = [0u8; 8192];
            match self.stream.read(&mut tmp) {
                Ok(0) => {
                    return Err(WsError {
                        timeout: false,
                        message: "websocket connection closed".to_string(),
                    })
                }
                Ok(k) => {
                    let use_now = k.min(need);
                    out.extend_from_slice(&tmp[..use_now]);
                    if use_now < k {
                        self.read_buf.clear();
                        self.read_buf.extend_from_slice(&tmp[use_now..k]);
                        self.read_pos = 0;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(__net_ws_io_error(&e, "websocket read")),
            }
        }
        Ok(out)
    }

    fn read_frame(&mut self, deadline: std::time::Instant) -> Result<__NetWsFrame, WsError> {
        let header = self.read_exact_buffered(2, deadline)?;
        let b0 = header[0];
        let b1 = header[1];
        let fin = (b0 & 0x80) != 0;
        if (b0 & 0x70) != 0 {
            return Err(WsError {
                timeout: false,
                message: "websocket protocol error: reserved bits set".to_string(),
            });
        }
        let opcode = b0 & 0x0f;
        let masked = (b1 & 0x80) != 0;
        let len_code = b1 & 0x7f;
        let len: usize = match len_code {
            126 => {
                let ext = self.read_exact_buffered(2, deadline)?;
                u16::from_be_bytes([ext[0], ext[1]]) as usize
            }
            127 => {
                let ext = self.read_exact_buffered(8, deadline)?;
                let value = u64::from_be_bytes([
                    ext[0], ext[1], ext[2], ext[3], ext[4], ext[5], ext[6], ext[7],
                ]);
                if value & 0x8000_0000_0000_0000 != 0 {
                    return Err(WsError {
                        timeout: false,
                        message: "websocket protocol error: invalid 64-bit length".to_string(),
                    });
                }
                usize::try_from(value).map_err(|_| WsError {
                    timeout: false,
                    message: "websocket frame payload length too large".to_string(),
                })?
            }
            other => other as usize,
        };

        match opcode {
            0 | 1 | 2 | 8 | 9 | 10 => {}
            _ => {
                return Err(WsError {
                    timeout: false,
                    message: format!("websocket protocol error: reserved opcode {opcode}"),
                })
            }
        }
        if opcode >= 8 && (!fin || len > 125) {
            return Err(WsError {
                timeout: false,
                message: "websocket protocol error: invalid control frame".to_string(),
            });
        }
        const MAX_FRAME: usize = 256 * 1024 * 1024;
        if len > MAX_FRAME {
            return Err(WsError {
                timeout: false,
                message: "websocket frame payload too large".to_string(),
            });
        }

        let mask = if masked {
            let bytes = self.read_exact_buffered(4, deadline)?;
            Some([bytes[0], bytes[1], bytes[2], bytes[3]])
        } else {
            None
        };
        let mut payload = self.read_exact_buffered(len, deadline)?;
        if let Some(mask) = mask {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[i & 3];
            }
        }
        Ok(__NetWsFrame {
            fin,
            opcode,
            payload,
        })
    }
}

#[cfg(test)]
mod net_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    fn __net_test_free_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        port
    }

    fn __net_test_temp_dist(tag: &str) -> std::path::PathBuf {
        let counter = std::sync::atomic::AtomicU64::new(1);
        let n = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-net-{tag}-{}-{n}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn __net_test_read_headers(stream: &mut TcpStream) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buf = Vec::new();
        loop {
            if __net_find_subslice(&buf, b"\r\n\r\n").is_some() {
                break;
            }
            if buf.len() > 65536 {
                panic!("test HTTP headers too large");
            }
            let mut tmp = [0u8; 1024];
            let n = stream.read(&mut tmp).unwrap();
            assert!(n > 0, "unexpected EOF while reading test HTTP headers");
            buf.extend_from_slice(&tmp[..n]);
        }
        String::from_utf8(buf).unwrap()
    }

    fn __net_test_raw_http(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut out = Vec::new();
        stream.read_to_end(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn __net_test_ws_handshake(stream: &mut TcpStream) {
        let req = __net_test_read_headers(stream);
        assert!(req.starts_with("GET /devtools/browser/test HTTP/1.1\r\n"));
        assert!(req.contains("Upgrade: websocket\r\n"));
        assert!(req.contains("Connection: Upgrade\r\n"));
        assert!(req.contains("Sec-WebSocket-Version: 13\r\n"));
        assert!(req.contains("Sec-WebSocket-Key: "));
        let key = req
            .split("\r\n")
            .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
            .unwrap()
            .trim();
        let mut raw = Vec::new();
        raw.extend_from_slice(key.as_bytes());
        raw.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
        let accept = base64_encode(&sha1(&raw));
        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        stream.write_all(response.as_bytes()).unwrap();
    }

    fn __net_test_read_client_frame(stream: &mut TcpStream) -> (u8, bool, Vec<u8>) {
        fn exact(stream: &mut TcpStream, n: usize) -> Vec<u8> {
            let mut out = vec![0u8; n];
            stream.read_exact(&mut out).unwrap();
            out
        }
        let h = exact(stream, 2);
        let fin = (h[0] & 0x80) != 0;
        let opcode = h[0] & 0x0f;
        let masked = (h[1] & 0x80) != 0;
        let len = match h[1] & 0x7f {
            126 => {
                let e = exact(stream, 2);
                u16::from_be_bytes([e[0], e[1]]) as usize
            }
            127 => {
                let e = exact(stream, 8);
                u64::from_be_bytes([e[0], e[1], e[2], e[3], e[4], e[5], e[6], e[7]]) as usize
            }
            other => other as usize,
        };
        assert!(masked, "client WebSocket frame must be masked");
        let mask = exact(stream, 4);
        let mut payload = exact(stream, len);
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
        (opcode, fin, payload)
    }

    fn __net_test_write_server_frame(
        stream: &mut TcpStream,
        fin: bool,
        opcode: u8,
        payload: &[u8],
    ) {
        let mut frame = Vec::new();
        frame.push((if fin { 0x80 } else { 0 }) | (opcode & 0x0f));
        let len = payload.len();
        if len <= 125 {
            frame.push(len as u8);
        } else if len <= u16::MAX as usize {
            frame.push(126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(payload);
        stream.write_all(&frame).unwrap();
    }

    #[test]
    fn http_get_reads_content_length_response_and_validates_request() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let req = __net_test_read_headers(&mut stream);
            assert!(req.starts_with("GET /json/version HTTP/1.1\r\n"));
            assert!(req.contains(&format!("Host: 127.0.0.1:{port}\r\n")));
            assert!(req.contains("Connection: close\r\n"));
            let body = r#"{"Browser":"test"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });
        let body = http_get(port, "/json/version", Duration::from_secs(2)).unwrap();
        server.join().unwrap();
        assert_eq!(body, r#"{"Browser":"test"}"#);
    }

    #[test]
    fn http_get_decodes_chunked_response() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let req = __net_test_read_headers(&mut stream);
            assert!(req.starts_with("GET /json HTTP/1.1\r\n"));
            let resp = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4\r\nWiki\r\n5\r\npedia\r\n0\r\nX-Trailer: 1\r\n\r\n";
            stream.write_all(resp.as_bytes()).unwrap();
        });
        let body = http_get(port, "/json", Duration::from_secs(2)).unwrap();
        server.join().unwrap();
        assert_eq!(body, "Wikipedia");
    }

    #[test]
    fn http_get_rejects_non_success_status() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = __net_test_read_headers(&mut stream);
            stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
        });
        let err = http_get(port, "/missing", Duration::from_secs(2)).unwrap_err();
        server.join().unwrap();
        assert!(err.contains("404"), "unexpected error: {err}");
    }

    #[test]
    fn http_server_serves_files_spa_fallback_and_404() {
        let dir = __net_test_temp_dist("server");
        std::fs::write(dir.join("index.html"), "<html>spa</html>").unwrap();
        std::fs::write(dir.join("app.js"), "console.log(1);").unwrap();
        std::fs::write(dir.join("style.css"), "body{}").unwrap();
        let port = __net_test_free_port();
        let _server = HttpServer::start(dir.clone(), port).unwrap();
        let timeout = Duration::from_secs(2);

        assert_eq!(http_get(port, "/", timeout).unwrap(), "<html>spa</html>");
        assert_eq!(
            http_get(port, "/app.js", timeout).unwrap(),
            "console.log(1);"
        );
        assert_eq!(
            http_get(port, "/reader/e2e", timeout).unwrap(),
            "<html>spa</html>"
        );
        assert_eq!(
            http_get(port, "/settings?tab=1", timeout).unwrap(),
            "<html>spa</html>"
        );
        assert!(http_get(port, "/missing.js", timeout).is_err());
        assert!(http_get(port, "/%2e%2e/secret.txt", timeout).is_err());

        let head = __net_test_raw_http(
            port,
            "HEAD /app.js HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        );
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "HEAD response: {head}");
        assert!(
            head.contains("Content-Type: text/javascript; charset=utf-8\r\n"),
            "HEAD response: {head}"
        );
        assert!(head.contains("Content-Length: 15\r\n"), "HEAD response: {head}");
        assert!(head.ends_with("\r\n\r\n"), "HEAD response should have no body: {head}");

        let css = __net_test_raw_http(
            port,
            "GET /style.css HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        );
        assert!(
            css.contains("Content-Type: text/css; charset=utf-8\r\n"),
            "CSS response: {css}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn websocket_roundtrip_large_and_medium_frames() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            __net_test_ws_handshake(&mut stream);

            let (op, fin, payload) = __net_test_read_client_frame(&mut stream);
            assert_eq!(op, 1);
            assert!(fin);
            let big = vec![b'a'; 70_000];
            assert_eq!(payload, big);
            __net_test_write_server_frame(&mut stream, true, 1, &big);

            let (op, fin, payload) = __net_test_read_client_frame(&mut stream);
            assert_eq!(op, 1);
            assert!(fin);
            let medium = vec![b'b'; 300];
            assert_eq!(payload, medium);
            __net_test_write_server_frame(&mut stream, true, 1, &medium);
        });

        let mut ws = WebSocket::connect(
            "127.0.0.1",
            port,
            "/devtools/browser/test",
            Duration::from_secs(5),
        )
        .unwrap();
        let big = String::from_utf8(vec![b'a'; 70_000]).unwrap();
        ws.send_text(&big).unwrap();
        assert_eq!(ws.recv_text(Duration::from_secs(5)).unwrap(), big);

        let medium = String::from_utf8(vec![b'b'; 300]).unwrap();
        ws.send_text(&medium).unwrap();
        assert_eq!(ws.recv_text(Duration::from_secs(5)).unwrap(), medium);
        server.join().unwrap();
    }

    #[test]
    fn websocket_handles_ping_fragments_and_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            __net_test_ws_handshake(&mut stream);

            __net_test_write_server_frame(&mut stream, true, 9, b"pingdata");
            let (op, fin, payload) = __net_test_read_client_frame(&mut stream);
            assert_eq!(op, 10);
            assert!(fin);
            assert_eq!(payload, b"pingdata");

            let message = "こんにちは";
            let bytes = message.as_bytes();
            let cut = bytes.len() / 2;
            __net_test_write_server_frame(&mut stream, false, 1, &bytes[..cut]);
            __net_test_write_server_frame(&mut stream, true, 10, b"");
            __net_test_write_server_frame(&mut stream, true, 0, &bytes[cut..]);

            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        });

        let mut ws = WebSocket::connect(
            "127.0.0.1",
            port,
            "/devtools/browser/test",
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(
            ws.recv_text(Duration::from_secs(5)).unwrap(),
            "こんにちは"
        );
        let err = ws.recv_text(Duration::from_millis(100)).unwrap_err();
        assert!(err.timeout, "expected timeout error, got: {err}");
        release_tx.send(()).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn websocket_rejects_bad_accept_header() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = __net_test_read_headers(&mut stream);
            stream
                .write_all(
                    b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: wrong\r\n\r\n",
                )
                .unwrap();
        });
        let err = match WebSocket::connect(
            "127.0.0.1",
            port,
            "/devtools/browser/test",
            Duration::from_secs(2),
        ) {
            Ok(_) => panic!("handshake with bad accept should fail"),
            Err(err) => err,
        };
        server.join().unwrap();
        assert!(!err.timeout);
        assert!(
            err.message.contains("Sec-WebSocket-Accept"),
            "unexpected error: {}",
            err.message
        );
    }

    #[test]
    fn websocket_recv_timeout_is_flagged() {
        let start = Instant::now();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            __net_test_ws_handshake(&mut stream);
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
            drop(stream);
        });
        let mut ws = WebSocket::connect(
            "127.0.0.1",
            port,
            "/devtools/browser/test",
            Duration::from_secs(2),
        )
        .unwrap();
        let err = ws.recv_text(Duration::from_millis(50)).unwrap_err();
        release_tx.send(()).unwrap();
        server.join().unwrap();
        assert!(err.timeout, "expected timeout error, got: {err}");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn websocket_preserves_bytes_after_handshake_and_unmasks_server_frame() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let req = __net_test_read_headers(&mut stream);
            let key = req
                .split("\r\n")
                .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
                .unwrap()
                .trim();
            let mut raw = Vec::new();
            raw.extend_from_slice(key.as_bytes());
            raw.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
            let accept = base64_encode(&sha1(&raw));
            let mut response = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )
            .into_bytes();

            let payload = b"prebuffered";
            response.push(0x81);
            response.push(0x80 | payload.len() as u8);
            let mask = [0x11, 0x22, 0x33, 0x44];
            response.extend_from_slice(&mask);
            for (i, b) in payload.iter().enumerate() {
                response.push(b ^ mask[i & 3]);
            }
            stream.write_all(&response).unwrap();
        });
        let mut ws = WebSocket::connect(
            "127.0.0.1",
            port,
            "/devtools/browser/test",
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(
            ws.recv_text(Duration::from_secs(2)).unwrap(),
            "prebuffered"
        );
        server.join().unwrap();
    }
}
