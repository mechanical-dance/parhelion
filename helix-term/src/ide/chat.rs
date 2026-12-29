//! The chat panel: sending text to it, and the state the extension writes about omp.

use std::{
    path::PathBuf,
    time::Duration,
};

use helix_view::Editor;

use super::{
    frame::Frame,
    panel::Side,
};
use crate::compositor::Context;

/// Where the extension writes what omp is doing. One word per file, written on
/// turn_start/turn_end/tool_start/tool_end; ph reads it every frame.
pub const STATUS_FILE: &str = "ipc/omp-status";
/// Older than this and it says nothing.
const STALE: Duration = Duration::from_secs(30);

/// The chat panel's session, if there is one.
fn chat_panel(frame: &mut Frame) -> Option<&mut dyn super::panel::Panel> {
    frame.panels.iter_mut().find(|p| p.id() == "chat").map(|p| p.as_mut() as &mut dyn super::panel::Panel)
}

/// Type `text` into the chat composer. Opens the panel if it is hidden.
/// The text is sent with no trailing newline: the user presses Enter.
pub fn send_to_chat(frame: &mut Frame, text: &str) {
    let text = text.trim_end();
    if text.is_empty() {
        return;
    }
    if frame.shown(Side::Right).is_none() {
        frame.reveal(Side::Right, true);
    }
    if let Some(panel) = chat_panel(frame) {
        panel.send_text(text);
    }
}

/// The selection's text, or None when there is no selection.
pub fn selection_text(editor: &Editor) -> Option<String> {
    let view = editor.tree.try_get(editor.tree.focus)?;
    let doc = editor.document(view.doc)?;
    let selection = doc.selection(view.id).primary();
    if selection.is_empty() {
        return None;
    }
    let text = doc.text().slice(..);
    let out = selection.slice(text).to_string();
    (!out.is_empty()).then_some(out)
}

/// The file being edited.
pub fn file_path(editor: &Editor) -> Option<PathBuf> {
    let view = editor.tree.try_get(editor.tree.focus)?;
    editor.document(view.doc)?.path().map(|p| p.to_path_buf())
}

/// The line the cursor is on.
pub fn current_line(editor: &Editor) -> Option<String> {
    let view = editor.tree.try_get(editor.tree.focus)?;
    let doc = editor.document(view.doc)?;
    let selection = doc.selection(view.id).primary();
    let text = doc.text().slice(..);
    let line = helix_core::line_ending::line_without_line_ending(&text, selection.cursor_line(text));
    Some(line.to_string())
}

/// `git diff` for the file being edited, truncated to `max` lines.
pub fn git_diff_text(editor: &Editor, max: usize) -> Option<String> {
    let path = file_path(editor)?;
    let root = helix_loader::find_workspace().0;
    let rel = path.strip_prefix(&root).unwrap_or(&path);
    let out = super::git::run::git(&root, &["diff", "--", &rel.to_string_lossy()]).ok()?;
    let mut lines: Vec<&str> = out.out.lines().collect();
    if lines.len() > max {
        lines.truncate(max);
        lines.push("…");
    }
    let text = lines.join("\n");
    (!text.trim().is_empty()).then_some(text)
}

/// What omp is doing, if the status file is there and fresh: the raw state word.
pub fn omp_state() -> Option<String> {
    let file = helix_loader::cache_dir().join(STATUS_FILE);
    let meta = std::fs::metadata(&file).ok()?;
    let age = meta.modified().ok()?.elapsed().ok()?;
    if age > STALE {
        return None;
    }
    let state = std::fs::read_to_string(&file).ok()?;
    let state = state.trim();
    (!state.is_empty()).then(|| state.to_string())
}

/// Pass the agent's state through to the outer terminal: the title bar, and the
/// indeterminate-progress OSC 9;4 that zellij (and kitty/WezTerm/iTerm2-style
/// terminals) use to show a busy icon in the tab.
pub fn set_title(state: Option<&str>) {
    use std::io::Write;
    let title = match state {
        Some("working") => "omp: working",
        Some("idle") => "omp: idle",
        Some(other) => other,
        None => "",
    };
    let _ = std::io::stdout().write_all(format!("\x1b]2;{title}\x07").as_bytes());
    let seq = match state {
        Some("working") => "\x1b]9;4;3\x07",
        _ => "\x1b]9;4;0\x07",
    };
    let _ = std::io::stdout().write_all(seq.as_bytes());
    let _ = std::io::stdout().flush();
}

/// Tell the terminal that the agent is done: an OSC 9 notification, which iTerm2, kitty,
/// WezTerm, Ghostty, foot and friends honour, plus the platform's own notifier as a fallback.
pub fn notify_finished() {
    use std::io::Write;
    let _ = std::io::stdout().write_all(b"\x1b]9;Parhelion: omp finished\x07");
    let _ = std::io::stdout().flush();
    // Inside zellij the OSC 9 above is forwarded to the host terminal by zellij;
    // firing the platform notifier too would double-notify.
    if std::env::var_os("ZELLIJ").is_some() {
        return;
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("osascript")
        .args(["-e", "display notification \"omp finished\" with title \"Parhelion\""])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("notify-send")
        .args(["Parhelion", "omp finished"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

// ---------------------------------------------------------------- commands

use crate::commands::Context as CmdContext;

/// `:chat-send` — the selection, or the file path if there is no selection.
pub fn chat_send(cx: &mut CmdContext) {
    let text = {
        let editor = &*cx.editor;
        selection_text(editor).or_else(|| file_path(editor).map(|p| p.to_string_lossy().into_owned()))
    };
    if let Some(text) = text {
        with_frame(cx, move |frame, _| send_to_chat(frame, &text));
    }
}

/// `:chat-send-diff` — the git diff of the current file.
pub fn chat_send_diff(cx: &mut CmdContext) {
    let text = {
        let editor = &*cx.editor;
        git_diff_text(editor, 200)
    };
    match text {
        Some(text) => with_frame(cx, move |frame, _| send_to_chat(frame, &text)),
        None => cx.editor.set_status("No diff for this file"),
    }
}

/// `:chat-attach` — `@<file path>` plus the selection.
pub fn chat_attach(cx: &mut CmdContext) {
    let text = {
        let editor = &*cx.editor;
        let path = file_path(editor).map(|p| p.to_string_lossy().into_owned());
        let sel = selection_text(editor);
        match (path, sel) {
            (Some(path), Some(sel)) => Some(format!("@{path}\n{sel}")),
            (Some(path), None) => Some(format!("@{path}")),
            (None, Some(sel)) => Some(sel),
            (None, None) => None,
        }
    };
    match text {
        Some(text) => with_frame(cx, move |frame, _| send_to_chat(frame, &text)),
        None => cx.editor.set_error("No file open"),
    }
}

/// `:chat-edit` — `@<file>` plus the selection (or the cursor line) and an instruction.
pub fn chat_edit(cx: &mut CmdContext) {
    let text = {
        let editor = &*cx.editor;
        let path = file_path(editor).map(|p| p.to_string_lossy().into_owned());
        let body = selection_text(editor).or_else(|| current_line(editor));
        match (path, body) {
            (Some(path), Some(body)) => Some(format!("@{path}\n{body}\nplease edit this")),
            (Some(path), None) => Some(format!("@{path}\nplease edit this")),
            (None, Some(body)) => Some(format!("{body}\nplease edit this")),
            (None, None) => None,
        }
    };
    match text {
        Some(text) => with_frame(cx, move |frame, _| send_to_chat(frame, &text)),
        None => cx.editor.set_error("No file open"),
    }
}

/// `:toggle-inline-edit` / `:toggle-review`
pub fn toggle_inline_edit(cx: &mut CmdContext) {
    let on = super::toggles::toggle_inline_edit();
    cx.editor.set_status(format!("Inline edit: {}", if on { "on" } else { "off" }));
}

pub fn toggle_review(cx: &mut CmdContext) {
    let on = super::toggles::toggle_review();
    cx.editor.set_status(format!("Review: {}", if on { "on" } else { "off" }));
}

fn with_frame(
    cx: &mut CmdContext,
    act: impl FnOnce(&mut Frame, &mut Context) + 'static,
) {
    cx.callback.push(Box::new(move |compositor, cx| {
        if let Some(view) = compositor.find::<crate::ui::EditorView>() {
            act(&mut view.frame, cx);
        }
    }));
}
