use ropey::Rope;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, PartialEq)]
pub struct Diag {
    pub line: usize,
    pub start: usize, // UTF-16 sütunu
    pub end_line: usize,
    pub end: usize,
    pub error: bool,
    pub message: String,
}

pub struct Lsp {
    child: Child,
    input: Arc<Mutex<ChildStdin>>,
    ready: Arc<AtomicBool>,
    pub changed: Arc<AtomicBool>,
    diags: Arc<Mutex<HashMap<PathBuf, Vec<Diag>>>>,
    sent: HashMap<PathBuf, (Rope, i64)>,
}

fn send(input: &Mutex<ChildStdin>, mut msg: Value) {
    msg["jsonrpc"] = json!("2.0");
    let body = msg.to_string();
    if let Ok(mut w) = input.lock() {
        let _ = write!(w, "Content-Length: {}\r\n\r\n{body}", body.len());
        let _ = w.flush();
    }
}

fn read(r: &mut impl BufRead) -> Option<Value> {
    let mut len = 0;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.strip_prefix("Content-Length:") {
            len = n.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn to_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn from_uri(uri: &str) -> PathBuf {
    let mut bytes = uri.trim_start_matches("file://").bytes();
    let mut out = vec![];
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex: String = bytes.by_ref().take(2).map(|x| x as char).collect();
            out.push(u8::from_str_radix(&hex, 16).unwrap_or(b'?'));
        } else {
            out.push(b);
        }
    }
    PathBuf::from(String::from_utf8_lossy(&out).into_owned())
}

fn parse(d: &Value) -> Diag {
    let n = |v: &Value| v.as_u64().unwrap_or(0) as usize;
    let r = &d["range"];
    Diag {
        line: n(&r["start"]["line"]),
        start: n(&r["start"]["character"]),
        end_line: n(&r["end"]["line"]),
        end: n(&r["end"]["character"]),
        error: d["severity"] == 1,
        message: d["message"]
            .as_str()
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("")
            .to_string(),
    }
}

impl Lsp {
    pub fn start(root: &Path) -> std::io::Result<Self> {
        let root = root.canonicalize()?;
        let mut child = Command::new("rust-analyzer")
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let missing = || std::io::Error::other("rust-analyzer pipe yok");
        let input = Arc::new(Mutex::new(child.stdin.take().ok_or_else(missing)?));
        let mut output = BufReader::new(child.stdout.take().ok_or_else(missing)?);
        let ready = Arc::new(AtomicBool::new(false));
        let changed = Arc::new(AtomicBool::new(false));
        let diags = Arc::new(Mutex::new(HashMap::new()));

        send(
            &input,
            json!({"id": 1, "method": "initialize", "params": {
                "processId": std::process::id(),
                "rootUri": to_uri(&root),
                "capabilities": {"textDocument": {"publishDiagnostics": {}}}
            }}),
        );

        let (i, r, c, d) = (input.clone(), ready.clone(), changed.clone(), diags.clone());
        std::thread::spawn(move || {
            while let Some(msg) = read(&mut output) {
                if msg["method"] == "textDocument/publishDiagnostics" {
                    let path = from_uri(msg["params"]["uri"].as_str().unwrap_or(""));
                    let list: Vec<Diag> = msg["params"]["diagnostics"]
                        .as_array()
                        .map(|a| a.iter().map(parse).collect())
                        .unwrap_or_default();
                    if let Ok(mut map) = d.lock() {
                        map.insert(path, list);
                    }
                    c.store(true, Ordering::Relaxed);
                } else if msg.get("method").is_some() && msg.get("id").is_some() {
                    send(&i, json!({"id": msg["id"], "result": null}));
                } else if msg["id"] == 1 {
                    send(&i, json!({"method": "initialized", "params": {}}));
                    r.store(true, Ordering::Relaxed);
                    c.store(true, Ordering::Relaxed);
                }
            }
        });

        Ok(Self {
            child,
            input,
            ready,
            changed,
            diags,
            sent: HashMap::new(),
        })
    }

    // Dosya ilk kez açıldıysa didOpen, kaydedildiyse didChange + didSave
    pub fn sync(&mut self, path: &Path, text: &Rope) {
        if !self.ready.load(Ordering::Relaxed) {
            return;
        }
        let uri = to_uri(path);
        match self.sent.get(path) {
            None => {
                send(
                    &self.input,
                    json!({"method": "textDocument/didOpen", "params": {
                        "textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": text.to_string()}
                    }}),
                );
                self.sent.insert(path.to_path_buf(), (text.clone(), 1));
            }
            Some((old, version)) if old != text => {
                let version = version + 1;
                send(
                    &self.input,
                    json!({"method": "textDocument/didChange", "params": {
                        "textDocument": {"uri": uri, "version": version},
                        "contentChanges": [{"text": text.to_string()}]
                    }}),
                );
                send(
                    &self.input,
                    json!({"method": "textDocument/didSave", "params": {
                        "textDocument": {"uri": uri}
                    }}),
                );
                self.sent
                    .insert(path.to_path_buf(), (text.clone(), version));
            }
            _ => {}
        }
    }

    pub fn diags(&self, path: &Path) -> Vec<Diag> {
        self.diags
            .lock()
            .ok()
            .and_then(|m| m.get(path).cloned())
            .unwrap_or_default()
    }
}

impl Drop for Lsp {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}
