//! Imports an ML-driver ghost lap (#98, written by ml/laptrace_ml/export_ghost.py)
//! into a running laptrace server through POST /api/ghosts:
//! `cargo run -p laptrace-server --example import_ghost -- file.json [more.json] [--server http://localhost:8420]`
//! The server stores it as a lap labelled "RL driver" of its car and track.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn post(server: &str, body: &[u8]) -> Result<String, String> {
    let rest = server.strip_prefix("http://").ok_or("only http:// servers")?;
    let host = rest.trim_end_matches('/');
    let mut s = TcpStream::connect(host).map_err(|e| format!("{host}: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(60))).ok();
    let head = format!("POST /api/ghosts HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).map_err(|e| e.to_string())?;
    let mut resp = String::new();
    s.read_to_string(&mut resp).map_err(|e| e.to_string())?;
    let (status, rest) = resp.split_once("\r\n").unwrap_or((&resp, ""));
    let body = rest.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    if status.contains(" 200 ") {
        Ok(body.trim().to_string())
    } else {
        Err(format!("{status}: {}", body.trim()))
    }
}

fn main() {
    let mut server = std::env::var("LAPTRACE_URL").unwrap_or_else(|_| "http://localhost:8420".into());
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--server" {
            server = args.next().expect("--server needs a URL");
        } else {
            files.push(a);
        }
    }
    if files.is_empty() {
        eprintln!("usage: import_ghost FILE.json... [--server http://localhost:8420]");
        std::process::exit(2);
    }
    let mut failed = false;
    for f in files {
        let body = match std::fs::read(&f) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{f}: {e}");
                failed = true;
                continue;
            }
        };
        match post(&server, &body) {
            Ok(r) => println!("{f}: {r}"),
            Err(e) => {
                eprintln!("{f}: {e}");
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
