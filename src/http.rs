//! http - server HTTP kecil untuk dashboard web (v0.4.0).
//!
//! Sengaja tanpa dependensi framework: kebutuhannya hanya GET halaman
//! + GET JSON API (dengan query PIN). Satu thread kecil per koneksi,
//! respons selalu memuat Content-Length lalu koneksi ditutup.

use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

/// Satu permintaan HTTP yang sudah diparse (hanya method/path/query).
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// Path tanpa query, mis. "/api/stats".
    pub path: String,
    /// Pasangan query yang sudah di-urldecode, urut seperti datang.
    pub query: Vec<(String, String)>,
}

impl Request {
    pub fn query_param(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Respons HTTP siap kirim.
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    pub fn html(body: impl Into<Vec<u8>>) -> Self {
        Self { status: 200, content_type: "text/html; charset=utf-8", body: body.into() }
    }

    pub fn json(body: impl Into<Vec<u8>>) -> Self {
        Self { status: 200, content_type: "application/json; charset=utf-8", body: body.into() }
    }

    pub fn unauthorized() -> Self {
        Self {
            status: 401,
            content_type: "application/json; charset=utf-8",
            body: b"{\"error\":\"pin salah\"}".to_vec(),
        }
    }

    pub fn not_found() -> Self {
        Self {
            status: 404,
            content_type: "text/plain; charset=utf-8",
            body: b"tidak ada".to_vec(),
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        401 => "Unauthorized",
        404 => "Not Found",
        _ => "OK",
    }
}

/// Parse satu permintaan dari stream. Hanya baris permintaan + header
/// yang dibaca (ukuran dibatasi agar koneksi nakal tidak menggantung).
fn parse_request(reader: &mut BufReader<TcpStream>) -> Option<Request> {
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();

    // buang header (sampai baris kosong / batas 4 KB)
    let mut eaten = 0usize;
    loop {
        let mut h = String::new();
        match reader.read_line(&mut h) {
            Ok(0) => break,
            Ok(n) => {
                eaten += n;
                if h.trim().is_empty() || eaten > 4096 {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), parse_query(q)),
        None => (target, Vec::new()),
    };
    Some(Request { method, path, query })
}

/// Pecah query string menjadi pasangan ter-urldecode.
fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (urldecode(k), urldecode(v))
        })
        .collect()
}

/// Urldecode minimal (%XX dan '+').
fn urldecode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = [bytes[i + 1], bytes[i + 2]];
                let ok = hex.iter().all(|c| c.is_ascii_hexdigit());
                if ok {
                    let hi = (hex[0] as char).to_digit(16).unwrap_or(0) as u8;
                    let lo = (hex[1] as char).to_digit(16).unwrap_or(0) as u8;
                    out.push(hi * 16 + lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn write_response(stream: &mut TcpStream, resp: &Response) -> std::io::Result<()> {
    use std::io::Write;
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        resp.status,
        reason(resp.status),
        resp.content_type,
        resp.body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&resp.body)?;
    stream.flush()
}

/// Jalankan server selamanya di listener; tiap koneksi ditangani thread
/// kecil yang memanggil `handler`. Dibuat generik supaya bisa diuji
/// (test memakai handler palsu + klien TcpStream sungguhan).
pub fn serve(
    listener: TcpListener,
    handler: Arc<dyn Fn(&Request) -> Response + Send + Sync + 'static>,
) -> std::io::Result<()> {
    loop {
        let (mut stream, _) = listener.accept()?;
        let handler = handler.clone();
        std::thread::spawn(move || {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let mut reader = BufReader::new(match stream.try_clone() {
                Ok(s) => s,
                Err(_) => return,
            });
            if let Some(req) = parse_request(&mut reader) {
                let resp = if req.method == "GET" || req.method == "HEAD" {
                    handler(&req)
                } else {
                    Response::not_found()
                };
                let _ = write_response(&mut stream, &resp);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_query_dan_urldecode() {
        let q = parse_query("pin=12+34&x=%61%62");
        assert_eq!(q[0], ("pin".to_string(), "12 34".to_string()));
        assert_eq!(q[1], ("x".to_string(), "ab".to_string()));
        assert_eq!(parse_query(""), Vec::<(String, String)>::new());
    }

    #[test]
    fn query_param_dicari_tepat() {
        let req = Request {
            method: "GET".into(),
            path: "/a".into(),
            query: parse_query("pin=999&kosong="),
        };
        assert_eq!(req.query_param("pin"), Some("999"));
        assert_eq!(req.query_param("kosong"), Some(""));
        assert_eq!(req.query_param("tiada"), None);
    }

    /// Server sungguhan dijalankan dan diakses lewat TcpStream asli.
    #[test]
    fn server_menyimpan_jawaban_get() {
        use std::io::{Read, Write};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handler: Arc<dyn Fn(&Request) -> Response + Send + Sync + 'static> =
            Arc::new(|req: &Request| {
                if req.path == "/api/stats" {
                    Response::json(br#"{"ok":1}"#.to_vec())
                } else {
                    Response::not_found()
                }
            });
        std::thread::spawn(move || {
            let _ = serve(listener, handler);
        });

        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(b"GET /api/stats?pin=1 HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut buf = String::new();
        s.read_to_string(&mut buf).unwrap();
        assert!(buf.starts_with("HTTP/1.1 200 OK"), "{buf}");
        assert!(buf.contains("Content-Length:"), "{buf}");
        assert!(buf.contains("{\"ok\":1}"), "{buf}");

        let mut s2 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s2.write_all(b"GET /tiada HTTP/1.1\r\n\r\n").unwrap();
        let mut buf2 = String::new();
        s2.read_to_string(&mut buf2).unwrap();
        assert!(buf2.starts_with("HTTP/1.1 404"), "{buf2}");
    }
}
