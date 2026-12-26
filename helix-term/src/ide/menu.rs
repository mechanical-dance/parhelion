//! The right-click menu. Panels and the editor give it items; it does the rest.

use helix_view::{
    graphics::Rect,
    input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    keyboard::{KeyCode, KeyModifiers},
};
use tui::buffer::Buffer as Surface;

use super::{look::Look, paint::*};
use crate::{
    commands::{self, MappableCommand},
    compositor::{Component, Compositor, Context, Event, EventResult},
    key,
    keymap::ReverseKeymap,
    ui::EditorView,
};

pub const ID: &str = "ph-context-menu";

#[derive(Clone, Debug)]
pub struct Item {
    label: &'static str,
    /// The key that does the same, if there is one.
    key: String,
    run: Run,
}

#[derive(Clone, Debug)]
enum Run {
    /// A line between groups.
    Rule,
    Command(MappableCommand),
    /// One of the focused panel's own.
    Panel(&'static str),
}

impl Item {
    pub fn rule() -> Self {
        Self {
            label: "",
            key: String::new(),
            run: Run::Rule,
        }
    }

    /// Something only the focused panel can do; it gets `name` in `Panel::act`.
    pub fn panel(label: &'static str, key: &str, name: &'static str) -> Self {
        Self {
            label,
            key: key.into(),
            run: Run::Panel(name),
        }
    }

    /// A Helix command, by the name it has in a keymap.
    pub fn command(label: &'static str, command: &str, keys: &ReverseKeymap) -> Self {
        let command: MappableCommand = command.parse().expect("menus use commands that exist");
        let key = keys
            .get(command.name())
            .and_then(|all| all.iter().min_by_key(|keys| keys.len()))
            .map(|keys| key_label(keys))
            .unwrap_or_default();
        Self {
            label,
            key,
            run: Run::Command(command),
        }
    }

    fn is_rule(&self) -> bool {
        matches!(self.run, Run::Rule)
    }
}

/// Keys as people write them: `space k`, `Cmd+W`, `Alt+Shift+Down`.
pub fn key_label(keys: &[KeyEvent]) -> String {
    keys.iter().map(one_key).collect::<Vec<_>>().join(" ")
}

fn one_key(key: &KeyEvent) -> String {
    let mut held = key.modifiers;
    let chord = held.intersects(KeyModifiers::SUPER | KeyModifiers::CONTROL | KeyModifiers::ALT);
    let name: String = match key.code {
        KeyCode::Char(' ') => "space".into(),
        // A shifted character stands for itself, except together with Cmd, Ctrl or Alt.
        KeyCode::Char(c) if chord => {
            if c.is_ascii_uppercase() {
                held |= KeyModifiers::SHIFT;
            }
            match c {
                '{' | '}' if held.contains(KeyModifiers::SUPER) => {
                    held |= KeyModifiers::SHIFT;
                    if c == '{' { "[" } else { "]" }.into()
                }
                '_' | '+' if held.contains(KeyModifiers::SUPER) => {
                    held |= KeyModifiers::SHIFT;
                    if c == '_' { "-" } else { "=" }.into()
                }
                c => c.to_ascii_uppercase().to_string(),
            }
        }
        KeyCode::Char(c) => c.to_string(),
        code => {
            let name = KeyEvent {
                code,
                modifiers: KeyModifiers::NONE,
            }
            .to_string();
            let mut rest = name.chars();
            match rest.next() {
                Some(first) if !held.is_empty() => first.to_uppercase().chain(rest).collect(),
                _ => name,
            }
        }
    };
    let mut label = String::new();
    for (modifier, word) in [
        (KeyModifiers::SUPER, "Cmd+"),
        (KeyModifiers::CONTROL, "Ctrl+"),
        (KeyModifiers::ALT, "Alt+"),
        (KeyModifiers::SHIFT, "Shift+"),
    ] {
        if held.contains(modifier) {
            label.push_str(word);
        }
    }
    label.push_str(&name);
    label
}

pub fn on_file(keys: &ReverseKeymap) -> Vec<Item> {
    vec![
        Item::command("Close", ":buffer-close", keys),
        Item::command("Close the others", ":buffer-close-others", keys),
        Item::rule(),
        Item::command("Copy path", "copy_path", keys),
    ]
}

pub fn on_code(keys: &ReverseKeymap) -> Vec<Item> {
    vec![
        Item::command("Go to definition", "goto_definition", keys),
        Item::command("Find references", "goto_reference", keys),
        Item::command("Show docs", "hover", keys),
        Item::rule(),
        Item::command("Quick fix", "code_action", keys),
        Item::command("Rename", "rename_symbol", keys),
        Item::command("Comment the line", "toggle_comments", keys),
        Item::rule(),
        Item::command("Fold the block", "fold_block", keys),
        Item::command("Expand the block", "expand_block", keys),
        Item::command("Fold all", "fold_all", keys),
        Item::command("Expand all", "expand_all", keys),
        Item::rule(),
        Item::command("Copy", "yank_to_clipboard", keys),
        Item::command("Paste", "paste_clipboard_after", keys),
    ]
}

pub struct ContextMenu {
    x: u16,
    y: u16,
    items: Vec<Item>,
    selected: usize,
    /// Where it was drawn.
    area: Rect,
}

impl ContextMenu {
    pub fn new(x: u16, y: u16, items: Vec<Item>) -> Self {
        Self {
            x,
            y,
            items,
            selected: 0,
            area: Rect::default(),
        }
    }

    /// Open it, unless there is nothing in it.
    pub fn open(x: u16, y: u16, items: Vec<Item>) -> EventResult {
        if items.iter().all(Item::is_rule) {
            return EventResult::Consumed(None);
        }
        EventResult::Consumed(Some(Box::new(move |compositor: &mut Compositor, _| {
            compositor.replace_or_push(ID, ContextMenu::new(x, y, items));
        })))
    }

    fn step(&mut self, by: usize) {
        let n = self.items.len();
        loop {
            self.selected = (self.selected + by) % n;
            if !self.items[self.selected].is_rule() {
                break;
            }
        }
    }

    fn at(&self, m: &MouseEvent) -> Option<usize> {
        if !has(self.area, m.column, m.row) {
            return None;
        }
        let i = (m.row - self.area.y).checked_sub(1)? as usize;
        self.items.get(i).filter(|item| !item.is_rule())?;
        Some(i)
    }

    fn close() -> EventResult {
        EventResult::Consumed(Some(Box::new(|compositor: &mut Compositor, _| {
            compositor.remove(ID);
        })))
    }

    fn run(&self, i: usize) -> EventResult {
        let run = self.items[i].run.clone();
        EventResult::Consumed(Some(Box::new(move |compositor: &mut Compositor, cx| {
            compositor.remove(ID);
            match run {
                Run::Rule => {}
                Run::Command(command) => execute(&command, compositor, cx),
                Run::Panel(name) => {
                    let after = compositor
                        .find::<EditorView>()
                        .map(|view| view.panel_act(name, cx));
                    if let Some(EventResult::Consumed(Some(after))) = after {
                        after(compositor, cx);
                    }
                }
            }
        })))
    }
}

/// Run a command the way a key would.
pub fn execute(command: &MappableCommand, compositor: &mut Compositor, cx: &mut Context) {
    let mut inner = commands::Context {
        register: None,
        count: None,
        editor: cx.editor,
        callback: Vec::new(),
        on_next_key_callback: None,
        jobs: cx.jobs,
    };
    command.execute(&mut inner);
    let callbacks = std::mem::take(&mut inner.callback);
    drop(inner);
    for callback in callbacks {
        callback(compositor, cx);
    }
    if cx.editor.should_close() {
        return;
    }
    let scrolloff = cx.editor.config().scrolloff;
    let typing = cx.editor.mode() == helix_view::document::Mode::Insert;
    let (view, doc) = current!(cx.editor);
    view.ensure_cursor_in_view(doc, scrolloff);
    if !typing {
        doc.append_changes_to_history(view);
    }
}

impl Component for ContextMenu {
    fn handle_event(&mut self, event: &Event, _: &mut Context) -> EventResult {
        match event {
            Event::Key(key) => match *key {
                key!(Down) | key!('j') => self.step(1),
                key!(Up) | key!('k') => self.step(self.items.len() - 1),
                key!(Enter) => return self.run(self.selected),
                _ => return Self::close(),
            },
            Event::Mouse(m) => match (m.kind, self.at(m)) {
                (MouseEventKind::Moved, Some(i)) if i != self.selected => self.selected = i,
                (MouseEventKind::Moved, _) => return EventResult::Ignored(None),
                (MouseEventKind::Down(MouseButton::Left), Some(i)) => return self.run(i),
                (MouseEventKind::Down(_), None) => return Self::close(),
                _ => {}
            },
            Event::Paste(_) => return Self::close(),
            _ => return EventResult::Ignored(None),
        }
        EventResult::Consumed(None)
    }

    fn render(&mut self, screen: Rect, surface: &mut Surface, cx: &mut Context) {
        let look = Look::of(&cx.editor.theme);
        let mut p = Paint::new(surface, look);
        let wide = |i: &Item| width(i.label) + width(&i.key);
        let w = self.items.iter().map(wide).max().unwrap_or(0) + 6;
        let h = self.items.len() as u16 + 2;
        // Opens up or left when there is no room below or to the right.
        let x = self.x.min(screen.width.saturating_sub(w));
        let y = if self.y + 1 + h > screen.height {
            self.y.saturating_sub(h)
        } else {
            self.y + 1
        };
        let r = Rect::new(x, y, w, h).intersection(screen);
        self.area = r;
        // Flat, with a plain border.
        p.fill(r, look.float);
        p.outline(r, look.edge);
        for (i, item) in self.items.iter().enumerate() {
            let y = r.y + 1 + i as u16;
            if y + 1 >= r.bottom() {
                break;
            }
            if item.is_rule() {
                for x in r.x + 1..r.right().saturating_sub(1) {
                    p.set(x, y, "─", mix(look.float, look.edge, 0.6));
                }
                continue;
            }
            if i == self.selected {
                let row = Rect::new(r.x + 1, y, r.width.saturating_sub(2), 1);
                p.tint(row, look.accent, 0.15);
            }
            let end = r.right().saturating_sub(2);
            p.right(end, y, &item.key, text(look.faint, false));
            p.put(r.x + 2, y, end, item.label, text(look.text, false));
        }
        p.hint("↑↓ choose  enter do it  esc never mind");
    }

    fn id(&self) -> Option<&'static str> {
        Some(ID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_the_way_people_say_them() {
        let label = |s: &str| {
            let keys: Vec<_> = s.split(' ').map(|k| k.parse().unwrap()).collect();
            key_label(&keys)
        };
        assert_eq!(label("space k"), "space k");
        assert_eq!(label("Cmd-w"), "Cmd+W");
        assert_eq!(label("g d"), "g d");
        assert_eq!(label("C-c"), "Ctrl+C");
        assert_eq!(label("A-S-up"), "Alt+Shift+Up");
        assert_eq!(label("Cmd-A"), "Cmd+Shift+A");
        assert_eq!(label("Cmd-{"), "Cmd+Shift+[");
        assert_eq!(label("Cmd-A-l"), "Cmd+Alt+L");
        assert_eq!(label("S-tab"), "Shift+Tab");
        assert_eq!(label("G"), "G");
        assert_eq!(label("F1"), "F1");
    }

    #[test]
    fn stepping_skips_the_rules_and_goes_round() {
        let mut m = ContextMenu::new(
            0,
            0,
            vec![
                Item::panel("a", "", "a"),
                Item::rule(),
                Item::panel("b", "", "b"),
            ],
        );
        for want in [2, 0, 2] {
            m.step(1);
            assert_eq!(m.selected, want);
        }
        m.step(2);
        assert_eq!(m.selected, 0);
    }
}
