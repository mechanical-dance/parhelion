//! A Unix socket that a program in a panel (the AI chat) uses to ask the
//! editor things. One request per connection: a line of JSON
//! `{"op": "...", "args": [...]}`, answered with one line
//! `{"ok": bool, "result": "..."}`. An accept thread queues requests; the
//! Steel side takes them with `ipc/next` and answers with `ipc/reply`.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use abi_stable::std_types::{RBoxError, RResult, RString, RVec};
use steel::{
    rvals::Custom,
    steel_vm::ffi::{FFIValue, IntoFFIVal},
};

use super::err;

struct Inner {
    path: String,
    queue: Mutex<VecDeque<(isize, String, Vec<String>)>>,
    ready: Condvar,
    conns: Mutex<HashMap<isize, UnixStream>>,
    next_id: AtomicIsize,
}

#[derive(Clone)]
pub struct Ipc(Arc<Inner>);
impl Custom for Ipc {}

fn answer(stream: &mut UnixStream, ok: bool, text: &str) {
    let line = serde_json::json!({ "ok": ok, "result": text }).to_string();
    let _ = stream.write_all(line.as_bytes());
    let _ = stream.write_all(b"\n");
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

fn parse(line: &str) -> Result<(String, Vec<String>), String> {
    let v: serde_json::Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let op = v
        .get("op")
        .and_then(|o| o.as_str())
        .ok_or("request has no op")?
        .to_string();
    let args = match v.get("args") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Null => String::new(),
                other => other.to_string(),
            })
            .collect(),
        Some(_) => return Err("args must be an array".into()),
    };
    Ok((op, args))
}

fn serve(inner: Arc<Inner>, stream: UnixStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut line = String::new();
    if BufReader::new(read_half).read_line(&mut line).is_err() {
        return;
    }
    let mut stream = stream;
    match parse(line.trim()) {
        Err(e) => answer(&mut stream, false, &e),
        Ok((op, args)) => {
            let id = inner.next_id.fetch_add(1, Ordering::SeqCst);
            inner.conns.lock().unwrap().insert(id, stream);
            inner.queue.lock().unwrap().push_back((id, op, args));
            inner.ready.notify_all();
        }
    }
}

/// Remove sockets left by a ph that has exited: nothing accepts on them.
fn remove_stale(dir: &str, own: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !(name.starts_with("hx-") && name.ends_with(".sock")) || p.to_str() == Some(own) {
            continue;
        }
        if UnixStream::connect(&p).is_err() {
            let _ = std::fs::remove_file(&p);
        }
    }
}

impl Ipc {
    /// Listen on `dir`/hx-<pid>.sock, replacing a stale one. Only the user
    /// can connect.
    pub fn listen(dir: String) -> RResult<FFIValue, RBoxError> {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        let path = format!(
            "{}/hx-{}.sock",
            dir.trim_end_matches('/'),
            std::process::id()
        );
        remove_stale(&dir, &path);
        let _ = std::fs::remove_file(&path);
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => return err(format!("{path}: {e}")),
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        let inner = Arc::new(Inner {
            path,
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            conns: Mutex::new(HashMap::new()),
            next_id: AtomicIsize::new(1),
        });
        let accept_inner = Arc::clone(&inner);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let inner = Arc::clone(&accept_inner);
                std::thread::spawn(move || serve(inner, stream));
            }
        });
        Ipc(inner).into_ffi_val()
    }

    pub fn path(&self) -> String {
        self.0.path.clone()
    }

    /// The next request as a list (id op arg ...), or #false after
    /// `timeout_ms` with none.
    pub fn next(&self, timeout_ms: usize) -> FFIValue {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        let mut q = self.0.queue.lock().unwrap();
        loop {
            if let Some((id, op, args)) = q.pop_front() {
                let mut out = RVec::with_capacity(args.len() + 2);
                out.push(FFIValue::IntV(id));
                out.push(FFIValue::StringV(RString::from(op)));
                for a in args {
                    out.push(FFIValue::StringV(RString::from(a)));
                }
                return FFIValue::Vector(out);
            }
            let now = Instant::now();
            if now >= deadline {
                return FFIValue::BoolV(false);
            }
            q = self.0.ready.wait_timeout(q, deadline - now).unwrap().0;
        }
    }

    /// Answer request `id`. #false when its connection is gone.
    pub fn reply(&self, id: isize, ok: bool, text: String) -> bool {
        match self.0.conns.lock().unwrap().remove(&id) {
            Some(mut stream) => {
                answer(&mut stream, ok, &text);
                true
            }
            None => false,
        }
    }

    pub fn close(&self) {
        let _ = std::fs::remove_file(&self.0.path);
    }
}

/// The char offset of the only occurrence of `needle` in `hay`; -1 when it
/// does not occur, -2 when it occurs more than once.
pub fn find_unique(hay: String, needle: String) -> isize {
    if needle.is_empty() {
        return -1;
    }
    let mut found = hay.match_indices(needle.as_str());
    let Some((first, _)) = found.next() else {
        return -1;
    };
    // Overlapping matches count too: search again from the next char.
    let after = first + hay[first..].chars().next().map_or(1, char::len_utf8);
    if hay[after..].contains(needle.as_str()) {
        return -2;
    }
    hay[..first].chars().count() as isize
}

/// How many times `needle` occurs in `hay`, without overlaps.
pub fn count(hay: String, needle: String) -> isize {
    if needle.is_empty() {
        return 0;
    }
    hay.matches(needle.as_str()).count() as isize
}
