//! Find Action: every command there is with the key that runs it, in one list to search. The
//! ones people look for come first, under plain names.

use std::{cell::RefCell, collections::HashSet, rc::Rc};

use helix_core::Position;
use helix_view::{
    document::Mode,
    graphics::{CursorKind, Rect},
    input::KeyEvent,
    keyboard::{KeyCode, KeyModifiers},
    Editor,
};
use tui::buffer::Buffer as Surface;

use super::{commands::new_terminal, events, menu, panel::Open};
use crate::{
    commands::{self, MappableCommand},
    compositor::{Component, Compositor, Context, Event, EventResult},
    keymap::ReverseKeymap,
    ui::{self, overlay::overlaid, EditorView, Picker, PickerColumn, Prompt, PromptEvent},
};

const NAMED: &[(&str, &str)] = &[
    ("Code: Reformat File", ":format"),
    ("Code: Toggle Format on Save", "toggle_format_on_save"),
    ("Code: Comment Line", "toggle_comments"),
    ("Code: Duplicate Line", "duplicate_line"),
    ("Code: Move Line Up", "swap_line_up"),
    ("Code: Move Line Down", "swap_line_down"),
    ("Code: Join Lines", "join_selections"),
    ("Code: Show Code Actions", "code_action"),
    ("Code: Fix All in File", ":fix-all"),
    ("Code: Rename Symbol", "rename_symbol"),
    ("Code: Show Documentation", "hover"),
    ("Navigate: Go to Definition", "goto_definition"),
    ("Navigate: Go to Implementation", "goto_implementation"),
    ("Navigate: Find Usages", "goto_reference"),
    ("Navigate: Go to File", "file_picker"),
    (
        "Navigate: Go to Symbol in File",
        "lsp_or_syntax_symbol_picker",
    ),
    (
        "Navigate: Go to Symbol",
        "lsp_or_syntax_workspace_symbol_picker",
    ),
    ("Navigate: Recent Files", "buffer_picker"),
    ("Navigate: Back", "jump_backward"),
    ("Navigate: Forward", "jump_forward"),
    ("Navigate: Next Problem", "goto_next_diag"),
    ("Navigate: Previous Problem", "goto_prev_diag"),
    ("Find: Find in File", "search"),
    ("Find: Find in Files", "global_search"),
    ("Git: Commit", ":git-commit"),
    ("Git: Push", ":git-push"),
    ("Git: Pull", ":git-pull"),
    ("Git: Create Pull Request", ":git-pr"),
    ("Git: Show Log", "log_panel"),
    ("Git: Blame Line", ":git-blame-line"),
    ("Git: Show Git Panel", "git_panel"),
    ("Git: Changed Files", "changed_file_picker"),
    ("View: Markdown Viewer", "markdown_view"),
    ("View: Toggle Soft Wrap", "toggle_soft_wrap"),
    ("View: Toggle Inlay Hints", "toggle_inlay_hints"),
    ("View: Toggle Whitespace", "toggle_whitespace"),
    (
        "View: Toggle Relative Line Numbers",
        "toggle_relative_numbers",
    ),
    ("View: Fold Block", "fold_block"),
    ("View: Expand Block", "expand_block"),
    ("View: Fold All", "fold_all"),
    ("View: Expand All", "expand_all"),
    ("View: Theme", "theme_list"),
    ("View: Files", "files_panel"),
    ("View: Toggle Git-Ignored Files", ":toggle-git-ignored"),
    ("View: Terminal", "terminal_panel"),
    ("View: New Terminal", ":term-new"),
    ("View: Run Command in Terminal", ":term"),
    ("View: Next Terminal", ":term-next"),
    ("View: Previous Terminal", ":term-previous"),
    ("View: Close Terminal", ":term-close"),
    ("View: Problems", "problems_panel"),
    ("View: Problems in Project", ":scan-project"),
    ("View: AI Chat", "chat_panel"),
    ("View: Send Selection to Chat", "chat_send"),
    ("View: Send Diff to Chat", "chat_send_diff"),
    ("View: Attach File to Chat", "chat_attach"),
    ("View: Edit in Chat", "chat_edit"),
    ("View: Toggle Inline Edit", "toggle_inline_edit"),
    ("View: Toggle Review", "toggle_review"),
    ("View: Next Panel", "next_panel"),
    ("View: Previous Panel", "previous_panel"),
    ("File: Save", ":write"),
    ("File: Save All", ":write-all"),
    ("File: Close File", ":buffer-close"),
    ("File: Close Other Files", ":buffer-close-others"),
    ("File: Reload All from Disk", ":reload-all"),
    ("Tools: Restart Language Server", ":lsp-restart"),
    ("Tools: Reload Config", ":config-reload"),
];

struct Action {
    name: String,
    key: String,
    command: MappableCommand,
}

/// Of the keys that run a command, the one to show: a Cmd or F-key if there is one, else the
/// shortest.
fn best(all: &[Vec<KeyEvent>]) -> Option<String> {
    all.iter()
        .map(|keys| {
            let direct = keys.len() == 1
                && (keys[0].modifiers.contains(KeyModifiers::SUPER)
                    || matches!(keys[0].code, KeyCode::F(_)));
            (!direct, keys.len(), menu::key_label(keys))
        })
        .min()
        .map(|(.., label)| label)
}

/// `keymaps` are looked through in order; the first with a key for a command wins.
fn actions(keymaps: &[ReverseKeymap]) -> Vec<Action> {
    let key = |command: &MappableCommand| {
        keymaps
            .iter()
            .find_map(|keys| best(keys.get(command.name())?))
            .unwrap_or_default()
    };
    let typed = commands::TYPABLE_COMMAND_LIST
        .iter()
        .map(|cmd| MappableCommand::Typable {
            name: cmd.name.to_owned(),
            args: String::new(),
            doc: cmd.doc.to_owned(),
        });
    let named = NAMED.iter().map(|&(name, command)| {
        let command: MappableCommand = command.parse().expect("actions name commands that exist");
        (name.to_owned(), command)
    });
    let mut seen = HashSet::new();
    let rest = MappableCommand::STATIC_COMMAND_LIST
        .iter()
        .cloned()
        .chain(typed)
        .map(|command| {
            (
                command.doc().lines().next().unwrap_or("").to_owned(),
                command,
            )
        });
    named
        .chain(rest)
        .filter(|(_, c)| c.name() != "no_op" && seen.insert(c.name().to_owned()))
        .map(|(name, command)| Action {
            name,
            key: key(&command),
            command,
        })
        .collect()
}

type Chosen = Rc<RefCell<Option<MappableCommand>>>;

/// Helix's picker, which only gets to say what was chosen: running it takes the compositor, so
/// that commands which open something or move the focus work from here too.
struct FindAction {
    picker: Box<dyn Component>,
    chosen: Chosen,
}

impl FindAction {
    fn new(keymaps: &[ReverseKeymap]) -> Self {
        let chosen = Chosen::default();
        let choose = chosen.clone();
        let columns = [
            PickerColumn::new("action", |a: &Action, _: &()| a.name.as_str().into()),
            PickerColumn::new("key", |a: &Action, _| a.key.as_str().into()),
            PickerColumn::new("command", |a: &Action, _| match &a.command {
                MappableCommand::Typable { name, .. } => format!(":{name}").into(),
                other => other.name().into(),
            }),
        ];
        let picker = Picker::new(columns, 0, actions(keymaps), (), move |_, action, _| {
            *choose.borrow_mut() = Some(action.command.clone());
        })
        // A long description must not push out the key.
        .second_stays_whole()
        .truncate_start(false);
        Self {
            picker: Box::new(overlaid(picker)),
            chosen,
        }
    }
}

fn run(command: MappableCommand, compositor: &mut Compositor, cx: &mut Context) {
    if !events::keeps_focus(command.name()) {
        if let Some(view) = compositor.find::<EditorView>() {
            view.frame.set_focus(None);
        }
    }
    // Chosen from a list, `:term` has yet to be told what to run.
    if command.name() == "term" {
        compositor.push(Box::new(ask_what_to_run()));
        return;
    }
    menu::execute(&command, compositor, cx);
}

fn ask_what_to_run() -> Prompt {
    Prompt::new(
        "Run in a new terminal: ".into(),
        None,
        ui::completers::none,
        |cx, input, event| {
            let line = input.trim();
            if event == PromptEvent::Validate && !line.is_empty() {
                new_terminal(cx, Open::Command(line.into()));
            }
        },
    )
}

impl Component for FindAction {
    fn handle_event(&mut self, event: &Event, cx: &mut Context) -> EventResult {
        let result = self.picker.handle_event(event, cx);
        let Some(command) = self.chosen.borrow_mut().take() else {
            return result;
        };
        let close = match result {
            EventResult::Consumed(close) => close,
            EventResult::Ignored(close) => close,
        };
        EventResult::Consumed(Some(Box::new(move |compositor, cx| {
            if let Some(close) = close {
                close(compositor, cx);
            }
            run(command, compositor, cx);
        })))
    }

    fn render(&mut self, area: Rect, surface: &mut Surface, cx: &mut Context) {
        self.picker.render(area, surface, cx);
    }

    fn cursor(&self, area: Rect, editor: &Editor) -> (Option<Position>, CursorKind) {
        self.picker.cursor(area, editor)
    }

    fn required_size(&mut self, viewport: (u16, u16)) -> Option<(u16, u16)> {
        self.picker.required_size(viewport)
    }
}

pub fn find_action(cx: &mut commands::Context) {
    cx.callback.push(Box::new(|compositor, cx| {
        let Some(view) = compositor.find::<EditorView>() else {
            return;
        };
        let keymaps = view.keymaps.map();
        let modes = [cx.editor.mode(), Mode::Normal, Mode::Insert];
        let keys: Vec<_> = modes.map(|m| keymaps[&m].reverse_map()).into();
        drop(keymaps);
        compositor.push(Box::new(FindAction::new(&keys)));
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap;

    fn all() -> Vec<Action> {
        let map = keymap::default();
        actions(&[Mode::Normal, Mode::Insert].map(|m| map[&m].reverse_map()))
    }

    #[test]
    fn every_command_is_listed_once() {
        let all = all();
        let names: HashSet<_> = all.iter().map(|a| a.command.name()).collect();
        assert_eq!(names.len(), all.len());
        let commands = MappableCommand::STATIC_COMMAND_LIST
            .iter()
            .map(|c| c.name())
            .chain(commands::TYPABLE_COMMAND_LIST.iter().map(|c| c.name))
            .filter(|&name| name != "no_op");
        for name in commands {
            assert!(names.contains(name), "{name}");
        }
    }

    #[test]
    fn the_keys_are_the_ones_people_press() {
        let all = all();
        let key = |name: &str| &all.iter().find(|a| a.name == name).unwrap().key;
        assert_eq!(key("Code: Duplicate Line"), "Cmd+D");
        assert_eq!(key("Code: Move Line Down"), "Alt+Shift+Down");
        assert_eq!(key("Code: Comment Line"), "Cmd+/");
        assert_eq!(key("Code: Reformat File"), "Cmd+Alt+L");
        assert_eq!(key("Code: Join Lines"), "J");
        assert_eq!(key("View: Files"), "F1");
        assert_eq!(key("Git: Commit"), "Cmd+K");
        assert_eq!(key("Git: Push"), "Cmd+Shift+K");
        assert_eq!(key("Git: Pull"), "Cmd+T");
        assert_eq!(key("Git: Show Log"), "Shift+F2");
        assert_eq!(key("View: Next Panel"), "Cmd+Shift+]");
        assert_eq!(key("View: Fold Block"), "Cmd+-");
        assert_eq!(key("View: Expand Block"), "Cmd+=");
        assert_eq!(key("View: Fold All"), "Cmd+Shift+-");
        assert_eq!(key("View: Expand All"), "Cmd+Shift+=");
        assert_eq!(key("File: Save"), "Cmd+S");
        assert_eq!(key("Navigate: Go to Definition"), "g d");
        assert_eq!(key("View: Toggle Soft Wrap"), "");
    }
}
