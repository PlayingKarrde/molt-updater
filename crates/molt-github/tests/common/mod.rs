//! Helpers shared by the integration tests. Nothing here reads the host: no environment
//! token, no real cache folder, no real network.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use molt_github::{ClientConfig, GithubClient, GithubToken, MemoryEtagCache};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub const UA: &str = "molt-updater-test";

pub fn config(api_base: &str) -> ClientConfig {
    ClientConfig {
        user_agent: UA.to_owned(),
        token: None,
        cache_dir: PathBuf::new(),
        api_base: api_base.to_owned(),
    }
}

/// A client with no environment token, a 1 ms retry delay and a private in-memory cache.
pub fn client(api_base: &str) -> GithubClient {
    GithubClient::builder(config(api_base))
        .env_token(None)
        .retry_base_delay(Duration::from_millis(1))
        .build()
        .expect("client")
}

pub fn client_with_cache(api_base: &str, cache: Arc<MemoryEtagCache>) -> GithubClient {
    GithubClient::builder(config(api_base))
        .env_token(None)
        .retry_base_delay(Duration::from_millis(1))
        .cache(cache)
        .build()
        .expect("client")
}

pub fn token(raw: &str) -> GithubToken {
    GithubToken::new(raw).expect("token")
}

pub fn rel(tag: &str) -> Value {
    json!({ "tag_name": tag, "draft": false, "prerelease": false, "assets": [] })
}

pub fn rel_flags(tag: &str, draft: bool, prerelease: bool) -> Value {
    json!({ "tag_name": tag, "draft": draft, "prerelease": prerelease, "assets": [] })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// What a raw TCP server does with one connection, after reading the request head.
pub enum Conn {
    /// Close without a word (the client sees a connection error).
    Close,
    /// Write these bytes, then close.
    Reply(Vec<u8>),
    /// Write these bytes, then leave the connection open and silent.
    ReplyThenStall(Vec<u8>),
}

pub struct RawServer {
    pub base: String,
    pub accepts: Arc<AtomicUsize>,
}

impl RawServer {
    pub fn accepted(&self) -> usize {
        self.accepts.load(Ordering::SeqCst)
    }
}

/// Serve `script[n]` to the n-th connection; later connections are closed.
pub async fn raw_server(script: Vec<Conn>) -> RawServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let accepts = Arc::new(AtomicUsize::new(0));
    let counter = accepts.clone();
    tokio::spawn(async move {
        let mut script = script.into_iter();
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            let step = script.next().unwrap_or(Conn::Close);
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                match step {
                    Conn::Close => {}
                    Conn::Reply(bytes) => {
                        let _ = sock.write_all(&bytes).await;
                        let _ = sock.shutdown().await;
                    }
                    Conn::ReplyThenStall(bytes) => {
                        let _ = sock.write_all(&bytes).await;
                        let _ = sock.flush().await;
                        tokio::time::sleep(Duration::from_secs(3600)).await;
                    }
                }
            });
        }
    });
    RawServer { base, accepts }
}

/// A complete `200` with a JSON body.
pub fn http_json(body: &Value) -> Vec<u8> {
    let body = body.to_string();
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// A `200` that declares `declared` bytes and sends `body` (maybe fewer).
pub fn http_bytes(declared: usize, body: &[u8]) -> Vec<u8> {
    let mut out =
        format!("HTTP/1.1 200 OK\r\ncontent-length: {declared}\r\nconnection: close\r\n\r\n")
            .into_bytes();
    out.extend_from_slice(body);
    out
}
