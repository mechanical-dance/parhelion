//! ph's own commands. They have names like Helix's, so keys, the space menu and the command list
//! find them the same way.

use super::themes::{self, ThemeList};
pub use super::{
    actions::find_action,
    edit::*,
    fold::{expand_all, expand_block, fold_all, fold_block, toggle_fold},
    markdown::markdown_view,
};
use crate::{commands::Context, compositor, ui::EditorView};

/// Do something with the frame once the key that asked for it is handled.
fn with_frame(
    cx: &mut Context,
    act: impl FnOnce(&mut EditorView, &mut compositor::Context) + 'static,
) {
    cx.callback.push(Box::new(move |compositor, cx| {
        if let Some(view) = compositor.find::<EditorView>() {
            act(view, cx);
        }
    }));
}

fn toggle(cx: &mut Context, id: &'static str) {
    with_frame(cx, move |view, cx| view.toggle_panel(id, cx));
}

pub fn files_panel(cx: &mut Context) {
    toggle(cx, "files");
}

pub fn git_panel(cx: &mut Context) {
    toggle(cx, "git");
}

pub fn terminal_panel(cx: &mut Context) {
    toggle(cx, "terminal");
}

pub fn problems_panel(cx: &mut Context) {
    toggle(cx, "problems");
}

pub fn chat_panel(cx: &mut Context) {
    toggle(cx, "chat");
}

fn step(cx: &mut Context, back: bool) {
    with_frame(cx, move |view, cx| {
        view.frame.step(back);
        view.focus_moved(cx);
    });
}

pub fn next_panel(cx: &mut Context) {
    step(cx, false);
}

pub fn previous_panel(cx: &mut Context) {
    step(cx, true);
}

fn move_edge(cx: &mut Context, dx: i32, dy: i32) {
    with_frame(cx, move |view, _| view.frame.move_edge(dx, dy));
}

pub fn panel_edge_left(cx: &mut Context) {
    move_edge(cx, -1, 0);
}

pub fn panel_edge_right(cx: &mut Context) {
    move_edge(cx, 1, 0);
}

pub fn panel_edge_up(cx: &mut Context) {
    move_edge(cx, 0, -1);
}

pub fn panel_edge_down(cx: &mut Context) {
    move_edge(cx, 0, 1);
}

pub fn log_panel(cx: &mut Context) {
    toggle(cx, "log");
}

pub fn theme_list(cx: &mut Context) {
    cx.callback.push(Box::new(|compositor, cx| {
        compositor.replace_or_push(themes::ID, ThemeList::new(cx.editor));
    }));
}

pub fn copy_path(cx: &mut Context) {
    let Some(path) = doc!(cx.editor).path() else {
        cx.editor.set_error("This file has no path yet");
        return;
    };
    let path = path.to_string_lossy().into_owned();
    match cx.editor.registers.write('+', vec![path.clone()]) {
        Ok(()) => cx.editor.set_status(format!("Copied {path}")),
        Err(err) => cx.editor.set_error(err.to_string()),
    }
}
