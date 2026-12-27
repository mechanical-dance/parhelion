//! What the chat can do to the editor. ph listens on a Unix socket, only the user can connect,
//! and passes its path to the chat program as `PH_SOCKET`. The omp extension beside this
//! file turns each tool call into one request: a line of JSON `{"op": "...", "args": [...]}`,
//! answered with one line `{"ok": bool, "result": "..."}`.
//!
//! Threads take the requests off the socket; the editor answers them before its next frame.
//! Lines and columns count from 1, and an empty path means the file in use.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
    time::Duration,
};

use helix_core::{diagnostic::Severity, Selection, Transaction};
use helix_view::{editor::Action, Align, DocumentId, Editor};

use crate::{
    commands::{self, MappableCommand},
    compositor::Context,
    ide::{Frame, Side},
};

use futures_util::FutureExt;
use helix_lsp::{block_on, lsp, util::range_to_lsp_range};
use helix_core::syntax::config::LanguageServerFeature;

const MOST_LINES: usize = 2000;
const MOST_SELECTED: usize = 4000;

pub struct Socket {
    path: PathBuf,
    requests: Receiver<Request>,
    closed: Arc<AtomicBool>,
}

pub struct Request {
    op: String,
    args: Vec<String>,
    stream: UnixStream,
}

impl Socket {
    /// Listen in `dir`, under a name with this process in it. When that can't be done, the chat
    /// runs without its tools.
    pub fn listen(
        dir: &Path,
        redraw: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        remove_stale(dir);
        static NUMBER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = NUMBER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path = dir.join(format!("hx-{}-{number}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let (send, requests) = channel();
        let redraw = Arc::new(redraw);
        let closed = Arc::new(AtomicBool::new(false));
        let done = closed.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if done.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else {
                    // Out of files, say: that passes, but not by asking again at once.
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let (send, redraw) = (send.clone(), redraw.clone());
                std::thread::spawn(move || receive(stream, send, &*redraw));
            }
        });
        Ok(Self {
            path,
            requests,
            closed,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn take(&self) -> Vec<Request> {
        self.requests.try_iter().collect()
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        // Wakes the thread that listens, so it sees that.
        let _ = UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Sockets left by a ph that did not leave in good order: nothing accepts on them.
fn remove_stale(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with("hx-") && name.ends_with(".sock") && UnixStream::connect(&path).is_err()
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn receive(stream: UnixStream, send: Sender<Request>, redraw: &dyn Fn()) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut line = String::new();
    if BufReader::new(&stream).read_line(&mut line).is_err() {
        return;
    }
    match parse(line.trim()) {
        Ok((op, args)) => {
            if send.send(Request { op, args, stream }).is_ok() {
                redraw();
            }
        }
        Err(err) => reply(stream, Err(err)),
    }
}

fn parse(line: &str) -> Result<(String, Vec<String>), String> {
    let value: serde_json::Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let op = value["op"].as_str().ok_or("request has no op")?.to_owned();
    let args = match &value["args"] {
        serde_json::Value::Null => Vec::new(),
        serde_json::Value::Array(args) => args
            .iter()
            .map(|arg| match arg {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Null => String::new(),
                other => other.to_string(),
            })
            .collect(),
        _ => return Err("args must be an array".into()),
    };
    Ok((op, args))
}

fn reply(mut stream: UnixStream, result: Result<String, String>) {
    let ok = result.is_ok();
    let text = result.unwrap_or_else(|err| err);
    let line = serde_json::json!({ "ok": ok, "result": text }).to_string();
    let _ = writeln!(stream, "{line}");
}

impl Request {
    pub fn answer(self, frame: &mut Frame, cx: &mut Context) {
        if self.op == "review" {
            // Review off: the edit goes through without asking.
            if !crate::ide::toggles::review() {
                let stream = self.stream;
                std::thread::spawn(move || reply(stream, Ok("approved".into())));
                return;
            }
            if frame.review.is_some() {
                let busy = Err("a review is already waiting".into());
                std::thread::spawn(move || reply(self.stream, busy));
                return;
            }
            // The review outlives the request: the user answers it with a key.
            let mut args = self.args.into_iter();
            let path = args.next().unwrap_or_default();
            let diff = args.next().unwrap_or_default();
            let hunks = split_hunks(&diff);
            frame.review = Some(Review {
                path,
                diff,
                hunks,
                stream: self.stream,
            });
            return;
        }
        let result = run(&self.op, &self.args, frame, cx);
        let stream = self.stream;
        // A peer that does not read must not hold up the editor.
        std::thread::spawn(move || reply(stream, result));
    }
}

// ------------------------------------------------------------------ review

/// An edit waiting for the user's yes or no. Each ph has its own, in its frame.
pub struct Review {
    pub path: String,
    pub diff: String,
    pub hunks: Vec<String>,
    stream: UnixStream,
}

impl Review {
    pub fn answer(self, accept: bool, hunks: Option<Vec<usize>>) {
        let result = if !accept {
            "rejected".to_string()
        } else {
            match hunks {
                None => "approved".to_string(),
                Some(hs) if hs.len() >= self.hunks.len() => "approved".to_string(),
                Some(hs) => format!("approved:{}", hs.iter().map(|h| (h + 1).to_string()).collect::<Vec<_>>().join(",")),
            }
        };
        reply(self.stream, Ok(result.into()));
    }
}

/// Split a diff into hunks on lines that are exactly `@@`. A diff with no `@@` is one hunk.
pub fn split_hunks(diff: &str) -> Vec<String> {
    let mut hunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for line in diff.lines() {
        if line.trim() == "@@" {
            if !cur.trim().is_empty() {
                hunks.push(cur.trim_end().to_string());
            }
            cur = String::new();
        } else {
            if !cur.is_empty() {
                cur.push('\n');
            }
            cur.push_str(line);
        }
    }
    if !cur.trim().is_empty() {
        hunks.push(cur.trim_end().to_string());
    }
    if hunks.is_empty() {
        hunks.push(diff.to_string());
    }
    hunks
}

fn run(op: &str, args: &[String], frame: &mut Frame, cx: &mut Context) -> Result<String, String> {
    let arg = |n: usize| args.get(n).map_or("", String::as_str);
    match op {
        "state" => Ok(state(frame, cx.editor)),
        "read" => read(cx.editor, arg(0), arg(1), arg(2)),
        "edit" => edit(cx, arg(0), arg(1), arg(2), arg(3)),
        "save" => {
            let doc = find(cx.editor, arg(0))?;
            save(cx, doc)?;
            Ok(format!("saved {}", name(cx.editor, doc)))
        }
        "open" => open(cx.editor, arg(0), arg(1), arg(2)),
        "panel" => panel(frame, arg(0), arg(1), arg(2)),
        "diagnostics" => diagnostics(cx.editor, arg(0)),
        "reload" => reload(cx.editor, arg(0)),
        "toggles" => Ok(format!(
            "inline_edit={} review={}",
            if crate::ide::toggles::inline_edit() { "on" } else { "off" },
            if crate::ide::toggles::review() { "on" } else { "off" }
        )),
        "terminal" => terminal(frame, arg(0), arg(1)),
        "debug" => debug(cx, arg(0)),
        "lsp" => lsp_op(cx, arg(0), arg(1)),
        _ => Err(format!("unknown op: {op}")),
    }
}

// ---------------------------------------------------------------- documents

fn focused(editor: &Editor) -> DocumentId {
    view!(editor).doc
}

fn absolute(path: &str) -> PathBuf {
    let path = Path::new(path);
    helix_stdx::path::canonicalize(helix_loader::find_workspace().0.join(path))
}

fn open_document(editor: &Editor, path: &str) -> Option<DocumentId> {
    editor.document_by_path(absolute(path)).map(|d| d.id())
}

/// The open document for `path`, or the one in use for an empty path.
fn find(editor: &Editor, path: &str) -> Result<DocumentId, String> {
    if path.is_empty() {
        return Ok(focused(editor));
    }
    open_document(editor, path)
        .ok_or_else(|| format!("{path} is not open in the editor; read it from disk instead"))
}

fn name(editor: &Editor, doc: DocumentId) -> String {
    let path = editor.document(doc).and_then(|d| d.path());
    path.map_or("[scratch]".into(), |p| {
        helix_stdx::path::get_relative_path(p).display().to_string()
    })
}

fn unsaved(editor: &Editor, doc: DocumentId) -> &'static str {
    match editor.document(doc) {
        Some(d) if d.is_modified() => " (unsaved edits)",
        _ => "",
    }
}

// ---------------------------------------------------------------- ops

fn state(frame: &Frame, editor: &Editor) -> String {
    let (view, doc) = current_ref!(editor);
    let id = doc.id();
    let text = doc.text().slice(..);
    let range = doc.selection(view.id).primary();
    let head = range.cursor(text);
    let line = text.char_to_line(head);
    let mut out = format!(
        "focused file: {}{}\nworkspace: {}\ncursor: line {}, column {}\n",
        name(editor, id),
        unsaved(editor, id),
        helix_loader::find_workspace().0.display(),
        line + 1,
        head - text.line_to_char(line) + 1,
    );
    if range.len() > 1 {
        let selected = range.fragment(text);
        out += &format!(
            "selection: lines {}-{}:\n",
            text.char_to_line(range.from()) + 1,
            text.char_to_line(range.to().saturating_sub(1).max(range.from())) + 1,
        );
        match selected.char_indices().nth(MOST_SELECTED) {
            Some((end, _)) => {
                out += &selected[..end];
                out += &format!("\n[... cut at {MOST_SELECTED} chars]");
            }
            None => out += &selected,
        }
        out.push('\n');
    }
    out += "open buffers:\n";
    for doc in editor.documents() {
        let id = doc.id();
        out += &format!("  {}{}\n", name(editor, id), unsaved(editor, id));
    }
    out += "panels:\n";
    for (side, label) in [(Side::Bottom, "bottom"), (Side::Right, "right")] {
        out += &format!("  {}\n", describe(frame, side, label));
    }
    let screen = frame.screen();
    out += &format!(
        "screen: {} rows x {} columns\n",
        screen.height, screen.width
    );
    out
}

fn describe(frame: &Frame, side: Side, label: &str) -> String {
    let panel = frame.describe(side);
    format!(
        "{label} {}, size {} {}{}, active tab {}, tabs {}",
        if panel.shown { "shown" } else { "hidden" },
        panel.size,
        if side == Side::Bottom {
            "rows"
        } else {
            "columns"
        },
        if panel.focused {
            ", has keyboard focus"
        } else {
            ""
        },
        panel.active,
        panel.tabs.join(" "),
    )
}

fn read(editor: &Editor, path: &str, from: &str, to: &str) -> Result<String, String> {
    let id = find(editor, path)?;
    let text = editor.document(id).ok_or("no such buffer")?.text();
    let lines = text.len_lines();
    let from = from.parse::<usize>().unwrap_or(1).max(1);
    let to = to
        .parse::<usize>()
        .unwrap_or(lines)
        .min(lines)
        .min(from.saturating_add(MOST_LINES - 1));
    let mut out = format!(
        "{} lines {from}-{to} of {lines}{}:\n",
        name(editor, id),
        unsaved(editor, id)
    );
    for i in from..=to {
        let line = text.line(i - 1).to_string();
        out += &format!("{i}| {}\n", line.trim_end_matches(['\n', '\r']));
    }
    Ok(out)
}

fn edit(cx: &mut Context, path: &str, old: &str, new: &str, then: &str) -> Result<String, String> {
    let id = if path.is_empty() {
        focused(cx.editor)
    } else {
        match open_document(cx.editor, path) {
            Some(id) => id,
            None => cx
                .editor
                .open(&absolute(path), Action::Load)
                .map_err(|err| format!("could not open {path}: {err}"))?,
        }
    };
    let file = name(cx.editor, id);
    let view_id = view!(cx.editor).id;
    let doc = doc_mut!(cx.editor, &id);
    let hay = doc.text().to_string();
    if old.is_empty() {
        return Err("old text is empty".into());
    }
    let at = hay
        .find(old)
        .ok_or_else(|| format!("old text not found in {file}"))?;
    // Matches that overlap count too: look again from the next character.
    let next = at + hay[at..].chars().next().map_or(1, char::len_utf8);
    if hay[next..].contains(old) {
        let times = hay.matches(old).count().max(2);
        return Err(format!(
            "old text occurs {times} times in {file}; include more surrounding lines"
        ));
    }
    let from = hay[..at].chars().count();
    let to = from + old.chars().count();
    doc.ensure_view_init(view_id);
    let change = Transaction::change(doc.text(), [(from, to, Some(new.into()))].into_iter());
    if !doc.apply(&change, view_id) {
        return Err(format!("{file} could not be changed"));
    }
    let view = view_mut!(cx.editor, view_id);
    doc_mut!(cx.editor, &id).append_changes_to_history(view);
    let line = cx.editor.documents[&id].text().char_to_line(from) + 1;
    let saved = matches!(then, "true" | "1" | "yes");
    if saved {
        save(cx, id)?;
    }
    let state = if saved {
        " and saved it"
    } else if cx.editor.documents[&id].is_modified() {
        " (not saved yet)"
    } else {
        ""
    };
    Ok(format!("edited {file} at line {line}{state}"))
}

/// Save as `:write` does, format and all. It acts on the view in use, so the document is shown
/// there while it is written.
fn save(cx: &mut Context, id: DocumentId) -> Result<(), String> {
    if cx.editor.documents[&id].path().is_none() {
        return Err("this buffer has no file name".into());
    }
    let back = focused(cx.editor);
    if back != id {
        cx.editor.switch(id, Action::Replace);
    }
    let write: MappableCommand = ":write".parse().expect("write is a command");
    write.execute(&mut commands::Context {
        register: None,
        count: None,
        editor: cx.editor,
        callback: Vec::new(),
        on_next_key_callback: None,
        jobs: cx.jobs,
    });
    if back != id && cx.editor.documents.contains_key(&back) {
        cx.editor.switch(back, Action::Replace);
    }
    Ok(())
}

fn open(editor: &mut Editor, path: &str, line: &str, column: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("open needs a path".into());
    }
    let full = absolute(path);
    if !full.is_file() {
        return Err(format!("{path} is not a file"));
    }
    let id = editor
        .open(&full, Action::Replace)
        .map_err(|err| format!("could not open {path}: {err}"))?;
    let line = line.parse::<usize>().unwrap_or(1).max(1);
    let column = column.parse::<usize>().unwrap_or(1).max(1);
    let (view, doc) = current!(editor);
    let text = doc.text().slice(..);
    let row = (line - 1).min(text.len_lines().saturating_sub(1));
    let start = text.line_to_char(row);
    let length = text.line(row).len_chars().saturating_sub(1);
    doc.set_selection(view.id, Selection::point(start + (column - 1).min(length)));
    helix_view::align_view(doc, view, Align::Center);
    Ok(format!("opened {} at line {line}", name(editor, id)))
}

fn panel(frame: &mut Frame, side: &str, action: &str, size: &str) -> Result<String, String> {
    let (which, label) = match side {
        "bottom" => (Side::Bottom, "bottom panel"),
        "right" => (Side::Right, "right panel"),
        _ => return Err("side must be bottom or right".into()),
    };
    match action {
        "show" => frame.reveal(which, false),
        "focus" => frame.reveal(which, true),
        "hide" => frame.hide(which),
        "size" => {
            let size = size
                .parse::<u16>()
                .map_err(|_| "size needs a number of rows (bottom) or columns (right)")?;
            frame.set_size(which, size.into());
        }
        _ => return Err("action must be show, hide, focus or size".into()),
    }
    Ok(describe(frame, which, label))
}

fn diagnostics(editor: &Editor, path: &str) -> Result<String, String> {
    let docs: Vec<DocumentId> = if path.is_empty() || path == "project" {
        editor.documents().map(|d| d.id()).collect()
    } else {
        vec![find(editor, path)?]
    };
    let mut out = String::new();
    for id in docs {
        let doc = editor.document(id).ok_or("no such buffer")?;
        for d in doc.diagnostics() {
            let start = d.range.start.min(doc.text().len_chars());
            let column = start - doc.text().line_to_char(doc.text().char_to_line(start));
            let severity = match d.severity {
                Some(Severity::Error) => "error",
                Some(Severity::Warning) => "warning",
                Some(Severity::Info) => "info",
                _ => "hint",
            };
            let code = d
                .code
                .as_ref()
                .map(|c| match c {
                    helix_core::diagnostic::NumberOrString::Number(n) => n.to_string(),
                    helix_core::diagnostic::NumberOrString::String(s) => s.clone(),
                })
                .unwrap_or_default();
            let source = d.source.clone().unwrap_or_default();
            let mut line = format!(
                "{}:{}:{} {severity}",
                name(editor, id),
                d.line + 1,
                column + 1,
            );
            if !code.is_empty() {
                line += &format!(" [{code}]");
            }
            if !source.is_empty() {
                line += &format!(" ({source})");
            }
            line += &format!(": {}\n", d.message);
            out += &line;
        }
    }
    Ok(if out.is_empty() {
        "no problems".into()
    } else {
        out
    })
}

fn reload(editor: &mut Editor, path: &str) -> Result<String, String> {
    let Some(id) = open_document(editor, path) else {
        return Ok("not open; nothing to reload".into());
    };
    let file = name(editor, id);
    let view_id = view!(editor).id;
    let doc = &editor.documents[&id];
    if doc.is_modified() {
        return Ok(format!(
            "{file} has unsaved edits in the editor; not reloaded"
        ));
    }
    let trusted = editor
        .workspace_trust
        .query(
            doc.workspace_root(),
            helix_loader::workspace_trust::TrustQuery::Git,
        )
        .is_trusted();
    let providers = editor.diff_providers.clone();
    let view = view_mut!(editor, view_id);
    let doc = doc_mut!(editor, &id);
    doc.ensure_view_init(view_id);
    doc.reload(view, &providers, trusted)
        .map_err(|err| format!("could not reload {file}: {err}"))?;
    if let Some(path) = doc.path().map(ToOwned::to_owned) {
        editor
            .language_servers
            .file_event_handler
            .file_changed(path);
    }
    Ok(format!("reloaded {file}"))
}

// ------------------------------------------------------------------ terminal

fn terminal(frame: &mut Frame, action: &str, command: &str) -> Result<String, String> {
    match action {
        "read" => frame
            .terminal_screen()
            .ok_or_else(|| "no terminal is open".to_string()),
        "run" => {
            if command.is_empty() {
                return Err("run needs a command".into());
            }
            if !frame.terminal_send(&format!("{command}\n")) {
                return Err("no terminal is open".into());
            }
            Ok(format!("ran: {command}"))
        }
        _ => Err("action must be read or run".into()),
    }
}

// ------------------------------------------------------------------ debug

fn debug(cx: &mut Context, action: &str) -> Result<String, String> {
    let Some(debugger) = cx.editor.debug_adapters.get_active_client_mut() else {
        return Ok("no debugger is running".into());
    };
    match action {
        "status" => {
            let mut out = String::new();
            match debugger.thread_id {
                Some(id) => out += &format!("thread {id}\n"),
                None => out += "no thread\n",
            }
            if let Some(frame) = debugger.current_stack_frame() {
                let source = frame
                    .source
                    .as_ref()
                    .and_then(|s| s.path.clone().or_else(|| s.name.clone().map(Into::into)))
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "?".into());
                out += &format!("frame: {}:{} ({})\n", source, frame.line, frame.name);
            }
            out += &format!("stack frames: {}\n", debugger.stack_frames.values().map(Vec::len).sum::<usize>());
            Ok(out)
        }
        "continue" | "step_in" | "step_out" | "next" | "pause" => {
            let Some(thread_id) = debugger.thread_id else {
                return Err("the debugger is not stopped; switch the thread".into());
            };
            let request = match action {
                "continue" => debugger.continue_thread(thread_id).boxed(),
                "step_in" => debugger.step_in(thread_id).boxed(),
                "step_out" => debugger.step_out(thread_id).boxed(),
                "next" => debugger.next(thread_id).boxed(),
                _ => debugger.pause(thread_id).boxed(),
            };
            let _ = block_on(request);
            Ok(format!("{action} sent"))
        }
        "terminate" => {
            let request = debugger.terminate(None);
            let _ = block_on(request);
            Ok("terminated".into())
        }
        "breakpoints" => {
            // The client does not expose a breakpoint list; report the threads instead.
            let mut out = String::new();
            for (id, states) in &debugger.thread_states {
                out += &format!("thread {id}: {states:?}\n");
            }
            Ok(if out.is_empty() { "no threads".into() } else { out })
        }
        _ => Err("action must be status, continue, pause, step_in, step_out, next, terminate or breakpoints".into()),
    }
}

// ------------------------------------------------------------------ lsp

fn lsp_op(cx: &mut Context, action: &str, query: &str) -> Result<String, String> {
    let (view, doc) = current_ref!(cx.editor);
    let _id = doc.id();
    let text = doc.text().slice(..);
    let range = doc.selection(view.id).primary();
    let head = range.cursor(text);
    let line = text.char_to_line(head);
    let _column = head - text.line_to_char(line);
    let servers: Vec<_> = doc
        .language_servers_with_feature(LanguageServerFeature::GotoDefinition)
        .collect();
    match action {
        "definition" | "references" | "symbols" | "rename" | "code_actions" => {}
        _ => return Err("action must be definition, references, symbols, rename or code_actions".into()),
    }
    let server = servers.first().cloned().ok_or("no language server for this file")?;
    let offset_encoding = server.offset_encoding();
    let pos = doc.position(view.id, offset_encoding);
    match action {
        "definition" => {
            let future = server.goto_definition(doc.identifier(), pos, None).ok_or("server does not support definition")?;
            let response = block_on(future).map_err(|e| e.to_string())?.unwrap_or(lsp::GotoDefinitionResponse::Array(vec![]));
            let mut out = String::new();
            for loc in lsp_locations(response) {
                out += &format!("{loc}\n");
            }
            Ok(if out.is_empty() { "no definition".into() } else { out })
        }
        "references" => {
            let future = server.goto_reference(doc.identifier(), pos, false, None).ok_or("server does not support references")?;
            let response = block_on(future).map_err(|e| e.to_string())?.unwrap_or_default();
            let mut out = String::new();
            for loc in response {
                out += &format!("{}\n", loc.uri);
            }
            Ok(if out.is_empty() { "no references".into() } else { out })
        }
        "symbols" => {
            let future = server.document_symbols(doc.identifier()).ok_or("server does not support symbols")?;
            let response = block_on(future).map_err(|e| e.to_string())?.unwrap_or(lsp::DocumentSymbolResponse::Nested(vec![]));
            let mut out = String::new();
            for sym in lsp_symbols(response) {
                if query.is_empty() || sym.contains(query) {
                    out += &format!("{sym}\n");
                }
            }
            Ok(if out.is_empty() { "no symbols".into() } else { out })
        }
        "rename" => {
            if query.is_empty() {
                return Err("rename needs a new name".into());
            }
            let future = server.rename_symbol(doc.identifier(), pos, query.to_string()).ok_or("server does not support rename")?;
            let edits = block_on(future).map_err(|e| e.to_string())?.unwrap_or_default();
            if edits.changes.as_ref().is_none_or(|c| c.is_empty()) && edits.document_changes.as_ref().is_none_or(|c| matches!(c, lsp::DocumentChanges::Edits(e) if e.is_empty())) {
                return Ok("no changes".into());
            }
            let _ = cx.editor.apply_workspace_edit(offset_encoding, &edits);
            Ok(format!("renamed to {query}"))
        }
        "code_actions" => {
            let lsp_range = range_to_lsp_range(doc.text(), range, offset_encoding);
            let context = lsp::CodeActionContext {
                diagnostics: vec![],
                only: None,
                trigger_kind: Some(lsp::CodeActionTriggerKind::INVOKED),
            };
            let future = server.code_actions(doc.identifier(), lsp_range, context).ok_or("server does not support code actions")?;
            let actions = block_on(future).map_err(|e| e.to_string())?.unwrap_or_default();
            let mut out = String::new();
            for action in actions {
                let title = match action {
                    lsp::CodeActionOrCommand::CodeAction(a) => a.title,
                    lsp::CodeActionOrCommand::Command(c) => c.title,
                };
                out += &format!("{title}\n");
            }
            Ok(if out.is_empty() { "no code actions".into() } else { out })
        }
        _ => unreachable!(),
    }
}

fn lsp_locations(response: lsp::GotoDefinitionResponse) -> Vec<String> {
    let mut out = Vec::new();
    match response {
        lsp::GotoDefinitionResponse::Scalar(loc) => out.push(loc.uri.to_string()),
        lsp::GotoDefinitionResponse::Array(locs) => {
            out.extend(locs.into_iter().map(|l| l.uri.to_string()))
        }
        lsp::GotoDefinitionResponse::Link(links) => {
            out.extend(links.into_iter().map(|l| l.target_uri.to_string()))
        }
    }
    out
}

fn lsp_symbols(response: lsp::DocumentSymbolResponse) -> Vec<String> {
    let mut out = Vec::new();
    for sym in lsp_symbols_inner(response) {
        out.push(sym);
    }
    out
}

fn lsp_symbols_inner(response: lsp::DocumentSymbolResponse) -> Vec<String> {
    let mut out = Vec::new();
    match response {
        lsp::DocumentSymbolResponse::Nested(symbols) => {
            for sym in symbols {
                out.push(sym.name);
                for child in sym.children.unwrap_or_default() {
                    out.push(format!("  {}", child.name));
                }
            }
        }
        lsp::DocumentSymbolResponse::Flat(symbols) => {
            for sym in symbols {
                out.push(sym.name);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_read() {
        let ok = |line| parse(line).unwrap();
        assert_eq!(ok(r#"{"op":"state"}"#), ("state".into(), vec![]));
        assert_eq!(ok(r#"{"op":"read","args":["a",2,null]}"#).1, ["a", "2", ""]);
        assert!(parse(r#"{"args":[]}"#).is_err());
        assert!(parse(r#"{"op":"x","args":1}"#).is_err());
        assert!(parse("nonsense").is_err());
    }
}
