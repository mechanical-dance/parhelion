//! What ph sets differently from Helix: a few editor settings and its own keys. The user's
//! config.toml wins over both.

use std::collections::HashMap;

use helix_view::document::Mode;
use toml::Value;

use crate::keymap::{merge_keys, KeyTrie};

/// Only what the look needs.
const SETTINGS: &str = r#"
line-number = "relative"
cursorline = true
color-modes = true
gutters = ["spacer", "diagnostics", "line-numbers", "spacer", "diff"]
# Without this, Shift+Enter is an Enter inside Zellij, which grants only the first of the flags
# Helix asks for and would otherwise be left without any.
kitty-keyboard-protocol = "enabled"

[cursor-shape]
insert = "bar"

[statusline]
left = ["mode", "git-branch", "git-changes", "problems", "language-server"]
center = []
right = ["selections", "position", "position-percentage", "file-type", "file-encoding"]
"#;

/// These work in every mode. A panel that has focus lets them through as well.
const EVERYWHERE: &str = r#"
F1 = "files_panel"
F2 = "git_panel"
F3 = "terminal_panel"
F4 = "problems_panel"
F5 = "chat_panel"
"Cmd-}" = "next_panel"
"Cmd-{" = "previous_panel"
"C-S-left" = "panel_edge_left"
"C-S-right" = "panel_edge_right"
"C-S-up" = "panel_edge_up"
"C-S-down" = "panel_edge_down"
"Cmd-]" = "goto_next_buffer"
"Cmd-[" = "goto_previous_buffer"
"Cmd-s" = ":write"
"Cmd-w" = ":buffer-close"
"Cmd-/" = "toggle_comments"
"Cmd-A-l" = ":format"
S-F2 = "log_panel"
"Cmd-K" = ":git-push"
"Cmd-t" = ":git-pull"
"Cmd-T" = ":term-new"
"Cmd-A" = "find_action"
"Cmd-S-C" = "chat_send"
"Cmd-S-D" = "chat_send_diff"
"Cmd-S-A" = "chat_attach"
"Cmd-S-E" = "chat_edit"
"Cmd-S-I" = "toggle_inline_edit"
"Cmd-S-R" = "toggle_review"
"Cmd-d" = "duplicate_line"
"A-S-up" = "swap_line_up"
"A-S-down" = "swap_line_down"
"Cmd-minus" = "fold_block"
"Cmd-=" = "expand_block"
"Cmd-_" = "fold_all"
"Cmd-+" = "expand_all"
"#;

const NORMAL: &str = r#"
"Cmd-f" = "search"
"Cmd-k" = ":git-commit"
space.t = "theme_list"
space.m = "markdown_view"
z.a = "toggle_fold"
z.f = "fold_block"
z.o = "expand_block"
z.M = "fold_all"
z.R = "expand_all"
# The same, for `Z`, which is a `z` that stays.
Z.a = "toggle_fold"
Z.f = "fold_block"
Z.o = "expand_block"
Z.M = "fold_all"
Z.R = "expand_all"
"#;

const INSERT: &str = r#"
"Cmd-f" = ["normal_mode", "search"]
"Cmd-k" = ["normal_mode", ":git-commit"]
# Zellij sends these for Option+Left/Right and Cmd+Left/Right.
"A-b" = "caret_word_left"
"A-f" = "caret_word_right"
"C-a" = "caret_line_start"
"C-e" = "caret_line_end"
"#;

pub fn settings() -> Value {
    toml::from_str(SETTINGS).expect("our settings are valid TOML")
}

/// `theirs` on top of `ours`. Lists are replaced, not joined.
pub fn over(ours: Value, theirs: Value) -> Value {
    match (ours, theirs) {
        (Value::Table(mut ours), Value::Table(theirs)) => {
            for (key, value) in theirs {
                let value = match ours.remove(&key) {
                    Some(old) => over(old, value),
                    None => value,
                };
                ours.insert(key, value);
            }
            Value::Table(ours)
        }
        (_, theirs) => theirs,
    }
}

/// Add our keys to Helix's.
pub fn add_keys(keys: &mut HashMap<Mode, KeyTrie>) {
    let read = |s: &str| toml::from_str::<KeyTrie>(s).expect("our keys are valid");
    for (mode, more) in [
        (Mode::Normal, NORMAL),
        (Mode::Select, NORMAL),
        (Mode::Insert, INSERT),
    ] {
        for part in [EVERYWHERE, more] {
            merge_keys(keys, HashMap::from([(mode, read(part))]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap;
    use helix_view::input::KeyEvent;

    fn command(mode: Mode, keys: &str) -> Option<String> {
        let keys: Vec<KeyEvent> = keys.split(' ').map(|k| k.parse().unwrap()).collect();
        match keymap::default()[&mode].search(&keys)? {
            KeyTrie::MappableCommand(c) => Some(c.name().into()),
            KeyTrie::Sequence(all) => all.last().map(|c| c.name().into()),
            KeyTrie::Node(_) => Some("(more keys)".into()),
        }
    }

    #[test]
    fn our_keys_work_in_every_mode() {
        for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
            for (key, name) in [
                ("F1", "files_panel"),
                ("F5", "chat_panel"),
                ("Cmd-}", "next_panel"),
                ("Cmd-[", "goto_previous_buffer"),
                ("C-S-up", "panel_edge_up"),
                ("Cmd-s", "write"),
                ("Cmd-w", "buffer-close"),
                ("Cmd-f", "search"),
                ("Cmd-/", "toggle_comments"),
                ("Cmd-A-l", "format"),
                ("S-F2", "log_panel"),
                ("Cmd-k", "git-commit"),
                ("Cmd-K", "git-push"),
                ("Cmd-t", "git-pull"),
                ("Cmd-T", "term-new"),
            ] {
                assert_eq!(command(mode, key).as_deref(), Some(name), "{mode:?} {key}");
            }
        }
    }

    #[test]
    fn helix_keys_are_still_there() {
        for (key, name) in [
            ("space f", "file_picker"),
            ("space w r h", "shrink_view_width"),
            ("C-w r up", "grow_view_height"),
            ("[ d", "goto_prev_diag"),
            ("] f", "goto_next_function"),
            ("] g", "goto_next_change"),
        ] {
            assert_eq!(command(Mode::Normal, key).as_deref(), Some(name), "{key}");
        }
    }

    #[test]
    fn editing_keys_are_bound() {
        for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
            for (key, name) in [
                ("Cmd-A", "find_action"),
                ("Cmd-d", "duplicate_line"),
                ("A-S-up", "swap_line_up"),
                ("A-S-down", "swap_line_down"),
            ] {
                assert_eq!(command(mode, key).as_deref(), Some(name), "{mode:?} {key}");
            }
        }
        for (key, name) in [
            ("A-b", "caret_word_left"),
            ("A-f", "caret_word_right"),
            ("C-a", "caret_line_start"),
            ("C-e", "caret_line_end"),
        ] {
            assert_eq!(command(Mode::Insert, key).as_deref(), Some(name), "{key}");
        }
        assert_eq!(
            command(Mode::Normal, "space m").as_deref(),
            Some("markdown_view")
        );
        // Only while typing: Helix's own keys stay in normal mode.
        assert_eq!(command(Mode::Normal, "C-a").as_deref(), Some("increment"));
    }

    #[test]
    fn folding_keys_are_bound() {
        for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
            for (key, name) in [
                ("Cmd-minus", "fold_block"),
                ("Cmd-=", "expand_block"),
                ("Cmd-_", "fold_all"),
                ("Cmd-+", "expand_all"),
            ] {
                assert_eq!(command(mode, key).as_deref(), Some(name), "{mode:?} {key}");
            }
        }
        for mode in [Mode::Normal, Mode::Select] {
            for (key, name) in [
                ("z a", "toggle_fold"),
                ("z f", "fold_block"),
                ("z o", "expand_block"),
                ("z M", "fold_all"),
                ("z R", "expand_all"),
                // Helix's own are still there.
                ("z z", "align_view_center"),
                ("z m", "align_view_middle"),
            ] {
                assert_eq!(command(mode, key).as_deref(), Some(name), "{mode:?} {key}");
            }
        }
    }

    #[test]
    fn the_users_settings_win() {
        let theirs = toml::from_str("cursorline = false\n[statusline]\nleft = [\"mode\"]").unwrap();
        let all = over(settings(), theirs);
        assert_eq!(all["cursorline"].as_bool(), Some(false));
        assert_eq!(all["statusline"]["left"].as_array().unwrap().len(), 1);
        assert_eq!(all["color-modes"].as_bool(), Some(true));
        let config: helix_view::editor::Config = all.try_into().unwrap();
        assert!(config.color_modes && !config.cursorline);
    }
}
