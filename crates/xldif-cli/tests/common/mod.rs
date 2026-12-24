//! A local server in the place of github.com, for the tests of release checks
//! and upgrades. Debug builds ask it when `XLDIF_RELEASE_ORIGIN` names it.
#![allow(dead_code, reason = "each test program uses its own part of this")]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// The one target the release workflow builds an archive for.
pub const TARGET: &str = "x86_64-pc-windows-msvc";
pub const LATEST_MANIFEST: &str = "/cpaikr/xldif/releases/latest/download/release-manifest.json";
/// Nothing listens here. The local server is asked directly, whatever proxy
/// the computer uses.
pub const DEAD_PROXY: (&str, &str) = ("ALL_PROXY", "http://127.0.0.1:9");

#[derive(Clone)]
pub enum Answer {
    Body(Vec<u8>),
    /// As github.com links to its asset host.
    Redirect(&'static str),
    Status(u16),
    /// Nothing for so long, then a failure.
    Late(Duration),
}

/// The server: what it answers by path (404 for any other), and the head of
/// every request it got.
pub struct Origin {
    pub address: String,
    answers: Arc<Mutex<HashMap<String, Answer>>>,
    heads: Arc<Mutex<Vec<String>>>,
}

impl Origin {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let origin = Self { address, answers: Arc::default(), heads: Arc::default() };
        let (answers, heads) = (origin.answers.clone(), origin.heads.clone());
        thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let (answers, heads) = (answers.clone(), heads.clone());
                thread::spawn(move || serve(&socket, &answers, &heads));
            }
        });
        origin
    }

    pub fn answer(&self, path: &str, answer: Answer) {
        self.answers.lock().unwrap().insert(path.to_owned(), answer);
    }

    pub fn heads(&self) -> Vec<String> {
        self.heads.lock().unwrap().clone()
    }

    /// How many requests named a path that contains `part`.
    pub fn requests(&self, part: &str) -> usize {
        self.heads().iter().filter(|head| path(head).contains(part)).count()
    }
}

fn path(head: &str) -> &str {
    head.split_whitespace().nth(1).unwrap_or_default()
}

fn serve(mut socket: &TcpStream, answers: &Mutex<HashMap<String, Answer>>, heads: &Mutex<Vec<String>>) {
    let mut head = String::new();
    let mut reader = BufReader::new(socket);
    while !head.ends_with("\r\n\r\n") {
        if reader.read_line(&mut head).is_ok_and(|read| read > 0) {
            continue;
        }
        return;
    }
    heads.lock().unwrap().push(head.clone());
    let answer = answers.lock().unwrap().get(path(&head)).cloned().unwrap_or(Answer::Status(404));
    let (status, header, body) = match answer {
        Answer::Body(body) => (200, String::new(), body),
        Answer::Redirect(path) => (302, format!("Location: {path}\r\n"), Vec::new()),
        Answer::Status(status) => (status, String::new(), b"no".to_vec()),
        Answer::Late(time) => {
            thread::sleep(time);
            (500, String::new(), Vec::new())
        }
    };
    let length = body.len();
    let start = format!("HTTP/1.1 {status} X\r\n{header}Content-Length: {length}\r\nConnection: close\r\n\r\n");
    let _ = socket.write_all(start.as_bytes()).and_then(|()| socket.write_all(&body));
}

/// The manifest the release workflow writes for a version with an archive for
/// each of `targets`, a target and its SHA-256.
pub fn manifest(version: &str, targets: &[(&str, &str)]) -> Vec<u8> {
    let targets: Vec<Value> = targets
        .iter()
        .map(|(target, sha256)| {
            json!({"target": target, "archive": format!("xldif-v{version}-{target}.zip"), "sha256": sha256})
        })
        .collect();
    let manifest = json!({"version": version, "tag": format!("v{version}"), "sourceRevision": "0", "targets": targets});
    manifest.to_string().into_bytes()
}
