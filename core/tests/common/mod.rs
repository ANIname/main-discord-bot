#![allow(dead_code)]
//! Поддельные Discord: HTTP-сервер со сценарием ответов и WebSocket-шлюз.
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Resp {
    pub fn ok(body: &str) -> Self {
        Resp { status: 200, headers: vec![], body: body.into() }
    }
    pub fn no_content() -> Self {
        Resp { status: 204, headers: vec![], body: String::new() }
    }
    pub fn status(status: u16, body: &str) -> Self {
        Resp { status, headers: vec![], body: body.into() }
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
}

#[derive(Clone, Debug)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub auth: Option<String>,
    pub body: Value,
    pub at: Instant,
}

pub struct MockHttp {
    pub base: String,
    pub log: Arc<Mutex<Vec<Recorded>>>,
}

impl MockHttp {
    /// Ответы по очереди; когда очередь пуста, отвечает `fallback`.
    pub async fn start(script: Vec<Resp>, fallback: Resp) -> MockHttp {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let log: Arc<Mutex<Vec<Recorded>>> = Arc::default();
        let queue: Arc<Mutex<VecDeque<Resp>>> = Arc::new(Mutex::new(script.into()));
        let log2 = log.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                let (log, queue, fallback) = (log2.clone(), queue.clone(), fallback.clone());
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let (head_end, content_len) = loop {
                        let n = match sock.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
                            let cl = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                            break (pos + 4, cl);
                        }
                    };
                    while buf.len() < head_end + content_len {
                        let n = match sock.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                    let mut lines = head.lines();
                    let first = lines.next().unwrap_or("");
                    let mut parts = first.split(' ');
                    let (method, path) = (parts.next().unwrap_or("").to_owned(), parts.next().unwrap_or("").to_owned());
                    let auth = lines.find_map(|l| l.to_lowercase().starts_with("authorization:").then(|| l.split_once(':').unwrap().1.trim().to_owned()));
                    let body = serde_json::from_slice(&buf[head_end..head_end + content_len]).unwrap_or(Value::Null);
                    log.lock().unwrap().push(Recorded { method, path, auth, body, at: Instant::now() });
                    let resp = queue.lock().unwrap().pop_front().unwrap_or(fallback);
                    let mut out = format!("HTTP/1.1 {} X\r\ncontent-length: {}\r\nconnection: close\r\ncontent-type: application/json\r\n", resp.status, resp.body.len());
                    for (k, v) in &resp.headers {
                        out.push_str(&format!("{k}: {v}\r\n"));
                    }
                    out.push_str("\r\n");
                    out.push_str(&resp.body);
                    let _ = sock.write_all(out.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        MockHttp { base, log }
    }

    pub fn recorded(&self) -> Vec<Recorded> {
        self.log.lock().unwrap().clone()
    }
}

pub fn test_rest(base: &str) -> discord_core::rest::Rest {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    discord_core::rest::Rest::with_client(discord_core::Token::new("test-token"), client, base)
}
