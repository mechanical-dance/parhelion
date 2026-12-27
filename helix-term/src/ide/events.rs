//! Who gets a key or a click: ph itself, the focused panel, or Helix's editor.

use helix_core::Selection;
use helix_view::{
    document::Mode,
    editor::Action,
    input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    keyboard::{KeyCode, KeyModifiers},
    Editor,
};

use super::{
    fold,
    frame::{place, Grab, Hit},
    marks,
    menu::{self, ContextMenu},
    paint::has,
    panel::{Open, Reply, Side},
};
use crate::{
    commands::{self, MappableCommand},
    compositor::{Context, Event, EventResult},
    events::OnModeSwitch,
    key,
    keymap::{KeyTrie, ReverseKeymap},
    ui::editor::{canonicalize_key, EditorView, InsertEvent},
};

/// These always reach ph, also from a panel whose program wants every key.
pub fn reaches_ph(key: &KeyEvent) -> bool {
    let arrow = matches!(
        key.code,
        KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
    );
    matches!(key.code, KeyCode::F(_))
        || key.modifiers.contains(KeyModifiers::SUPER)
        || arrow && key.modifiers == KeyModifiers::CONTROL | KeyModifiers::SHIFT
}

/// Commands that leave focus where it is or move it themselves. Any other command that a key
/// runs from a panel is about the editor, and takes focus there.
const KEEP_FOCUS: &[&str] = &[
    "files_panel",
    "git_panel",
    "terminal_panel",
    "term",
    "term-new",
    "term-next",
    "term-previous",
    "term-close",
    "problems_panel",
    "chat_panel",
    "next_panel",
    "previous_panel",
    "panel_edge_left",
    "panel_edge_right",
    "panel_edge_up",
    "panel_edge_down",
    "theme_list",
    "command_palette",
    "git-push",
    "git-pull",
    "log_panel",
    "find_action",
];

pub(super) fn keeps_focus(command: &str) -> bool {
    KEEP_FOCUS.contains(&command)
}

const DONE: Option<EventResult> = Some(EventResult::Consumed(None));

impl EditorView {
    /// What ph and its panels make of an event. `None` leaves it to Helix.
    pub(crate) fn frame_event(&mut self, event: &Event, cx: &mut Context) -> Option<EventResult> {
        match event {
            Event::Key(key) => {
                let mut key = *key;
                canonicalize_key(&mut key);
                self.frame_key(key, cx)
            }
            Event::Mouse(event) => self.frame_mouse(event, cx),
            Event::Paste(text) => {
                if self.frame.preview_paste(text, cx.editor) {
                    return DONE;
                }
                self.frame.focused_panel()?.paste(text, cx);
                DONE
            }
            Event::FocusGained => {
                self.frame.files_changed(false);
                None
            }
            Event::IdleTimeout => {
                self.frame.save();
                super::git::keep(cx.editor);
                self.frame.idle(cx);
                None
            }
            _ => None,
        }
    }

    fn frame_key(&mut self, key: KeyEvent, cx: &mut Context) -> Option<EventResult> {
        // A review waiting for a key takes every key.
        if self.frame.review.is_some() {
            let (accept, hunks) = match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => (true, None),
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => (false, None),
                KeyCode::Char(c) if c.is_ascii_digit() => {
                    let n = c.to_digit(10).unwrap() as usize;
                    let review = self.frame.review.as_ref().unwrap();
                    if n >= 1 && n <= review.hunks.len() {
                        (true, Some(vec![n - 1]))
                    } else {
                        return DONE;
                    }
                }
                _ => return DONE,
            };
            if let Some(review) = self.frame.review.take() {
                review.answer(accept, hunks);
            }
            return DONE;
        }
        let mode = cx.editor.mode();
        let next = self.next_keys(mode);
        if next.is_some() || self.on_next_key.is_some() {
            // A half-typed command goes on in the editor, also when a panel has focus.
            if !reaches_ph(&key) || next.is_some_and(|keys| keys.contains_key(&key)) {
                return None;
            }
            self.dismiss_keys(cx);
        }
        let Some(side) = self.frame.focus() else {
            // The Markdown viewer takes its own keys; all others are the editor's.
            let taken = self.frame.preview_key(key, cx.editor);
            return taken.then_some(EventResult::Consumed(None));
        };
        (self.frame.leaving, self.frame.typed_at) = (None, None);
        if reaches_ph(&key) {
            if self.frame.focused_panel()?.own_key(key, cx) {
                return DONE;
            }
            let keeps = {
                let map = self.keymaps.map();
                match map[&mode].search(&[key]) {
                    // Not one of ours, but not the panel's either.
                    None => return DONE,
                    Some(KeyTrie::MappableCommand(c)) => keeps_focus(c.name()),
                    Some(_) => false,
                }
            };
            if !keeps {
                self.frame.set_focus(None);
            }
            return None;
        }
        let reply = self.frame.focused_panel()?.key_event(key, cx);
        // Space and `:` are the editor's, from a panel that has no use for them.
        if let (Reply::Pass, key!(' ') | key!(':')) = (&reply, key) {
            self.frame.leaving = place(cx.editor);
            if key == key!(':') {
                self.frame.typed_at = Some(doc!(cx.editor).version());
            }
            return None;
        }
        Some(self.answer(reply, side, cx.editor))
    }

    /// A panel's own menu item, chosen from the context menu.
    pub(super) fn panel_act(&mut self, name: &'static str, cx: &mut Context) -> EventResult {
        let Some(side) = self.frame.focus() else {
            return EventResult::Consumed(None);
        };
        let Some(panel) = self.frame.focused_panel() else {
            return EventResult::Consumed(None);
        };
        let reply = panel.act(name, cx);
        let result = self.answer(reply, side, cx.editor);
        if self.frame.focus().is_none() {
            self.focus_moved(cx);
        }
        helix_event::request_redraw();
        result
    }

    fn answer(&mut self, reply: Reply, side: Side, editor: &Editor) -> EventResult {
        match reply {
            Reply::Done | Reply::Pass => {}
            Reply::Editor => self.frame.set_focus(None),
            Reply::Terminal(dir) => {
                self.frame.open_terminal(Open::Shell(Some(dir)));
            }
            Reply::Menu(x, y, items) => {
                self.frame.set_focus(Some(side));
                return ContextMenu::open(x, y, items);
            }
            Reply::Open(layer) => {
                self.frame.leaving = place(editor);
                return EventResult::Consumed(Some(Box::new(move |compositor, _| {
                    compositor.push(layer);
                })));
            }
        }
        EventResult::Consumed(None)
    }

    /// Forget a half-typed command and close its menu.
    fn dismiss_keys(&mut self, cx: &mut Context) {
        self.keymaps.sticky = None;
        let mut inner = inner(cx);
        self.handle_non_key_input(&mut inner);
        cx.editor.autoinfo = None;
    }

    /// Focus moved, by a key or a click. A panel is never focused in the middle of typing.
    pub(crate) fn focus_moved(&mut self, cx: &mut Context) {
        // Redraw even if whoever gets the click has nothing to do.
        helix_event::request_redraw();
        if self.frame.focus().is_none() || cx.editor.mode() != Mode::Insert {
            return;
        }
        // `.` repeats what was typed and then has to stop typing, so it gets an escape in place of
        // the key that brought us here.
        if let Some(InsertEvent::Key(key)) = self.last_insert.1.last() {
            if reaches_ph(key) {
                self.last_insert.1.pop();
            }
        }
        self.clear_completion(cx.editor);
        self.last_insert.1.push(InsertEvent::Key(key!(Esc)));
        let mut inner = inner(cx);
        MappableCommand::normal_mode.execute(&mut inner);
        helix_event::dispatch(OnModeSwitch {
            old_mode: Mode::Insert,
            new_mode: inner.editor.mode(),
            cx: &mut inner,
        });
        let (view, doc) = current!(cx.editor);
        doc.append_changes_to_history(view);
    }

    pub(crate) fn toggle_panel(&mut self, id: &str, cx: &mut Context) {
        if !self.frame.toggle(id) {
            cx.editor.set_status("A little more room, please");
        }
        self.focus_moved(cx);
    }

    fn bindings(&self) -> ReverseKeymap {
        self.keymaps.map()[&Mode::Normal].reverse_map()
    }

    // ------------------------------------------------------------ mouse

    fn frame_mouse(&mut self, m: &MouseEvent, cx: &mut Context) -> Option<EventResult> {
        let (x, y) = (m.column, m.row);
        if let Some(view) = self.frame.preview_mouse(m, cx.editor) {
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.dismiss_keys(cx);
                self.frame.set_focus(None);
                cx.editor.focus(view);
                helix_event::request_redraw();
            }
            return DONE;
        }
        match m.kind {
            MouseEventKind::Down(button) => {
                self.dismiss_keys(cx);
                let was = self.frame.focus();
                let result = self.press(button, m, cx);
                if self.frame.focus() != was {
                    self.focus_moved(cx);
                }
                result
            }
            MouseEventKind::Drag(_) | MouseEventKind::Up(_) => {
                let grab = self.frame.grab;
                if matches!(m.kind, MouseEventKind::Up(_)) {
                    self.frame.grab = None;
                }
                match grab? {
                    Grab::Editor => None,
                    Grab::Done => DONE,
                    Grab::Edge(side, above) => {
                        if matches!(m.kind, MouseEventKind::Drag(_)) {
                            self.frame.drag(side, above, x, y);
                        }
                        DONE
                    }
                    Grab::Panel(side) => Some(self.panel_mouse(side, m, cx)),
                }
            }
            MouseEventKind::Moved => {
                let side = self.frame.side_at(x, y)?;
                // Only a panel that has focus cares where the pointer is.
                if self.frame.focus() == Some(side) {
                    if let Reply::Done = self.panel_reply(side, m, cx) {
                        return DONE;
                    }
                }
                Some(EventResult::Ignored(None))
            }
            _ => {
                let side = self.frame.side_at(x, y)?;
                Some(self.panel_mouse(side, m, cx))
            }
        }
    }

    fn panel_reply(&mut self, side: Side, m: &MouseEvent, cx: &mut Context) -> Reply {
        let (Some(i), Some(area)) = (self.frame.shown(side), self.frame.inside(side)) else {
            return Reply::Pass;
        };
        self.frame.panels[i].mouse_event(m, area, cx)
    }

    fn panel_mouse(&mut self, side: Side, m: &MouseEvent, cx: &mut Context) -> EventResult {
        let reply = self.panel_reply(side, m, cx);
        self.answer(reply, side, cx.editor)
    }

    fn press(
        &mut self,
        button: MouseButton,
        m: &MouseEvent,
        cx: &mut Context,
    ) -> Option<EventResult> {
        let (x, y) = (m.column, m.row);
        let left = button == MouseButton::Left;
        let areas = self.frame.areas();
        match self.frame.hit(x, y) {
            Some(Hit::Panel(i)) if left => {
                self.frame.show(i);
                return DONE;
            }
            Some(Hit::Tab(i, tab)) if left => {
                self.frame.show(i);
                self.frame.panels[i].select_tab(tab);
                return DONE;
            }
            Some(Hit::File(id)) => {
                self.frame.set_focus(None);
                self.clear_completion(cx.editor);
                if view!(cx.editor).doc != id {
                    cx.editor.switch(id, Action::Replace);
                }
                if button == MouseButton::Right {
                    return Some(ContextMenu::open(x, y, menu::on_file(&self.bindings())));
                }
                return DONE;
            }
            _ => {}
        }
        // Names in the bottom panel's title row can be clicked; the rest of the row drags.
        if let (Some(side), true) = (areas.edge(x, y), left) {
            let above = areas.side(side).map_or(0, |r| r.y.saturating_sub(y));
            self.frame.grab = Some(Grab::Edge(side, above));
            return DONE;
        }
        if let Some(side) = self.frame.side_at(x, y) {
            self.frame.set_focus(Some(side));
            self.frame.grab = Some(Grab::Panel(side));
            // Typing ends before the panel gets the click, which may take the editor elsewhere.
            self.focus_moved(cx);
            let inside = self.frame.inside(side)?;
            if !has(inside, x, y) {
                return DONE;
            }
            if button == MouseButton::Right {
                let items = self.frame.focused_panel()?.menu(x, y, inside, cx);
                if !items.is_empty() {
                    return Some(ContextMenu::open(x, y, items));
                }
            }
            return Some(self.panel_mouse(side, m, cx));
        }
        if has(areas.splits, x, y) {
            self.frame.set_focus(None);
            let plain = left && m.modifiers.is_empty();
            if plain && (fold::click(cx.editor, x, y) || marks::click(cx.editor, x, y)) {
                self.frame.grab = Some(Grab::Done);
                return DONE;
            }
            self.frame.grab = Some(Grab::Editor);
            if button == MouseButton::Right && point_at(cx.editor, x, y) {
                return Some(ContextMenu::open(x, y, menu::on_code(&self.bindings())));
            }
            return None;
        }
        DONE
    }
}

/// Put the cursor where the code was right-clicked, unless that is inside a selection. False when
/// there is no text there.
fn point_at(editor: &mut Editor, x: u16, y: u16) -> bool {
    let found = editor.tree.views().find_map(|(view, _)| {
        let doc = &editor.documents[&view.doc];
        let at = view.pos_at_screen_coords(doc, y, x, true)?;
        Some((view.id, at))
    });
    let Some((view, at)) = found else {
        return false;
    };
    editor.focus(view);
    let doc = doc_mut!(editor, &view!(editor, view).doc);
    let inside = |r: &helix_core::Range| r.len() > 1 && r.from() <= at && at < r.to();
    if !doc.selection(view).iter().any(inside) {
        doc.set_selection(view, Selection::point(at));
    }
    true
}

fn inner<'a>(cx: &'a mut Context) -> commands::Context<'a> {
    commands::Context {
        register: None,
        count: None,
        editor: cx.editor,
        callback: Vec::new(),
        on_next_key_callback: None,
        jobs: cx.jobs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_these_keys_are_kept_from_panels() {
        let ph = |s: &str| reaches_ph(&s.parse().unwrap());
        for key in [
            "F1",
            "S-F2",
            "F5",
            "Cmd-s",
            "Cmd-}",
            "Cmd-A-l",
            "Cmd-minus",
            "C-S-left",
        ] {
            assert!(ph(key), "{key}");
        }
        for key in [
            "esc", "C-c", "C-left", "A-S-up", "S-left", "a", "space", "tab", "S-ret", "C-w",
        ] {
            assert!(!ph(key), "{key}");
        }
    }

    #[test]
    fn commands_that_keep_focus_exist() {
        for name in KEEP_FOCUS {
            let typed = format!(":{name}");
            let found = [*name, typed.as_str()].map(|n| n.parse::<MappableCommand>());
            assert!(found.iter().any(Result::is_ok), "{name}");
        }
    }
}
