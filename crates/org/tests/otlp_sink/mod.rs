// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Ephemeral loopback OTLP/HTTP sink shared by telemetry integration tests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Loopback address with an OS-assigned ephemeral port.
const LOOPBACK_EPHEMERAL: &str = "127.0.0.1:0";

/// Header name carrying the request body length.
const CONTENT_LENGTH: &str = "content-length";

/// Minimal `200 OK` response with an empty protobuf body.
const OK_RESPONSE: &str =
    "HTTP/1.1 200 OK\r\nContent-Type: application/x-protobuf\r\nContent-Length: 0\r\n\r\n";

/// One HTTP request captured by an [`OtlpSink`].
pub struct Captured {
    /// Request path (for example `/v1/metrics`).
    pub path: String,
    /// Raw request body bytes (OTLP protobuf).
    pub body: Vec<u8>,
}

impl Captured {
    /// Returns whether the raw body contains `needle` as a byte substring.
    pub fn body_contains(&self, needle: &str) -> bool {
        let n = needle.as_bytes();
        !n.is_empty() && self.body.windows(n.len()).any(|w| w == n)
    }
}

/// Loopback HTTP listener recording every request it receives.
pub struct OtlpSink {
    /// Bound listener address.
    addr: SocketAddr,
    /// Channel yielding captured requests.
    rx: Receiver<Captured>,
    /// Count of accepted TCP connections.
    connections: Arc<AtomicUsize>,
}

impl OtlpSink {
    /// Binds `127.0.0.1:0` and starts accepting connections on a background thread.
    pub fn start() -> Self {
        let listener = TcpListener::bind(LOOPBACK_EPHEMERAL).expect("bind ephemeral listener");
        let addr = listener.local_addr().expect("listener address");
        let (tx, rx) = mpsc::channel();
        let connections = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&connections);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                counter.fetch_add(1, Ordering::SeqCst);
                let tx = tx.clone();
                thread::spawn(move || serve_connection(stream, &tx));
            }
        });
        Self {
            addr,
            rx,
            connections,
        }
    }

    /// Returns the `http://127.0.0.1:<port>` base endpoint for `OTEL_EXPORTER_OTLP_ENDPOINT`.
    pub fn endpoint(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Returns the number of TCP connections accepted so far.
    pub fn connection_count(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// Collects requests until `timeout` elapses or `done` accepts the captured set.
    pub fn collect_until<F>(&self, timeout: Duration, done: F) -> Vec<Captured>
    where
        F: Fn(&[Captured]) -> bool,
    {
        let deadline = Instant::now() + timeout;
        let mut out = Vec::new();
        while !done(&out) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(c) => out.push(c),
                Err(_) => break,
            }
        }
        out
    }
}

/// Serves HTTP/1.1 requests on `stream`, forwarding each captured request to `tx`.
fn serve_connection(stream: TcpStream, tx: &mpsc::Sender<Captured>) {
    let mut writer = match stream.try_clone() {
        Ok(w) => w,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    while let Some((path, len)) = read_head(&mut reader) {
        let mut body = vec![0u8; len];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let _ = tx.send(Captured { path, body });
        if writer.write_all(OK_RESPONSE.as_bytes()).is_err() {
            return;
        }
    }
}

/// Reads one request line and headers, returning `(path, content_length)` or `None` at EOF.
fn read_head<R: BufRead>(reader: &mut R) -> Option<(String, usize)> {
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let path = line.split_whitespace().nth(1)?.to_string();
    let mut len = 0usize;
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let header = line.trim_end();
        if header.is_empty() {
            return Some((path, len));
        }
        if let Some((k, v)) = header.split_once(':') {
            if k.trim().eq_ignore_ascii_case(CONTENT_LENGTH) {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
}
