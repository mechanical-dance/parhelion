//! ph's own commands. They have names like Helix's, so keys, the space menu and the command list
//! find them the same way.

use helix_core::command_line::Args;
use helix_view::Editor;

pub use super::{
    actions::find_action,
    chat::{chat_attach, chat_edit, chat_send, chat_send_diff, toggle_inline_edit, toggle_review},
    edit::*,
    fold::{expand_all, expand_block, fold_all, fold_block, toggle_fold},
    markdown::markdown_view,
};
use super::{
    themes::{self, ThemeList},
    Frame, Open,
};
use crate::{
    commands::Context,
    compositor::{self, Compositor},
    job,
    ui::{EditorView, PromptEvent},
};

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

/// For a typed command, which can only reach the frame a moment later.
fn later(cx: &mut compositor::Context, act: impl FnOnce(&mut Frame, &mut Editor) + Send + 'static) {
    cx.jobs.callback(async {
        Ok(job::Callback::EditorCompositor(Box::new(
            |editor: &mut Editor, compositor: &mut Compositor| {
                if let Some(view) = compositor.find::<EditorView>() {
                    act(&mut view.frame, editor);
                }
            },
        )))
    });
}

/// Open a new terminal and go to it.
pub fn new_terminal(cx: &mut compositor::Context, what: Open) {
    later(cx, |frame, editor| {
        if !frame.open_terminal(what) {
            editor.set_status("A little more room, please");
        }
    });
}

/// `:term <command>`, or a shell without one.
pub fn term(cx: &mut compositor::Context, args: Args, event: PromptEvent) -> anyhow::Result<()> {
    if event != PromptEvent::Validate {
        return Ok(());
    }
    let line = args.join(" ");
    let what = match line.trim() {
        "" => Open::Shell(None),
        line => Open::Command(line.into()),
    };
    new_terminal(cx, what);
    Ok(())
}

pub fn term_new(cx: &mut compositor::Context, _: Args, event: PromptEvent) -> anyhow::Result<()> {
    if event == PromptEvent::Validate {
        new_terminal(cx, Open::Shell(None));
    }
    Ok(())
}

fn terminal_command(
    cx: &mut compositor::Context,
    event: PromptEvent,
    name: &'static str,
) -> anyhow::Result<()> {
    if event == PromptEvent::Validate {
        later(cx, move |frame, editor| {
            frame.terminal_command(name, editor)
        });
    }
    Ok(())
}

pub fn term_next(cx: &mut compositor::Context, _: Args, event: PromptEvent) -> anyhow::Result<()> {
    terminal_command(cx, event, "next")
}

pub fn term_previous(
    cx: &mut compositor::Context,
    _: Args,
    event: PromptEvent,
) -> anyhow::Result<()> {
    terminal_command(cx, event, "previous")
}

pub fn term_close(cx: &mut compositor::Context, _: Args, event: PromptEvent) -> anyhow::Result<()> {
    terminal_command(cx, event, "close")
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
