//! A mock Zotero server on an ephemeral port for tests (never the real Zotero).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// `(method, path, body) -> (status, body, delay)`.
pub type Handler = dyn Fn(&str, &str, &str) -> (u16, String, Duration) + Send + Sync;

/// A running mock server; it lives until the process ends.
pub struct Mock {
    pub url: String,
    pub hits: Arc<AtomicUsize>,
}

impl Mock {
    /// Starts a server answering every request with `h(method, path, body)`.
    pub fn start(
        h: impl Fn(&str, &str, &str) -> (u16, String, Duration) + Send + Sync + 'static,
    ) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let hits = Arc::new(AtomicUsize::new(0));
        let (h, c) = (Arc::new(h) as Arc<Handler>, hits.clone());
        std::thread::spawn(move || {
            for stream in l.incoming() {
                let Ok(mut s) = stream else { continue };
                let (h, c) = (h.clone(), c.clone());
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let head_end = loop {
                        let n = s.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break p + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                    let len = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    while buf.len() < head_end + len {
                        let n = s.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = String::from_utf8_lossy(&buf[head_end..]).into_owned();
                    let mut first = head.lines().next().unwrap_or("").split(' ');
                    let (m, p) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
                    c.fetch_add(1, Ordering::SeqCst);
                    let (status, out, delay) = h(m, p, &body);
                    std::thread::sleep(delay);
                    let _ = write!(
                        s,
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                        out.len()
                    );
                });
            }
        });
        Self { url, hits }
    }
}
