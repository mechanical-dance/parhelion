//! The frame around Helix's splits: panels on three sides, the lines between them and the title
//! rows. Every panel opens, focuses, closes, resizes and is remembered through this one type.

use std::{sync::Arc, time::Instant};

use helix_core::Position;
use helix_view::{
    graphics::{Color, CursorKind, Rect},
    DocumentId, Editor,
};

use helix_loader::workspace_trust::TrustQuery;

use super::{
    git_state::{Git, Status},
    markdown::Preview,
    marks::Marks,
    paint::{has, rgb, C},
    panel::{self, Open, Panel, Request, Side},
    state::Memory,
    term::agent::Review,
};

/// The editor keeps at least this many columns.
const EDITOR_WIDTH: u16 = 30;
/// On a smaller screen the panels stay out of the way.
const LEAST: (u16, u16) = (40, 14);

/// The fewest rows of the bottom panel, its title row included, screen permitting: lazygit draws
/// nothing but a complaint in less.
const LEAST_BOTTOM: u16 = 10;

/// One side of the screen: which of its panels it shows, and how big it is. The size belongs to
/// the side, so showing another panel there never changes it.
#[derive(Clone, Copy)]
struct Slot {
    open: bool,
    panel: usize,
    /// Once it has been shown, or one was remembered.
    size: Option<u16>,
}

/// Where everything is on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Areas {
    sides: [Option<Rect>; 3],
    /// The editor's title row, with the open files.
    pub title: Rect,
    /// What is left for Helix's splits and their status lines.
    pub splits: Rect,
}

impl Areas {
    pub fn side(&self, side: Side) -> Option<Rect> {
        self.sides[side as usize]
    }
    /// The editor with its title row.
    pub fn editor(&self) -> Rect {
        self.title.union(self.splits)
    }
    /// The panel whose edge is at this cell: the line beside it, or the bottom panel's title row
    /// and the line above it.
    pub fn edge(&self, x: u16, y: u16) -> Option<Side> {
        if let Some(r) = self.side(Side::Bottom) {
            if y == r.y || y + 1 == r.y {
                return Some(Side::Bottom);
            }
        }
        if self
            .side(Side::Left)
            .is_some_and(|r| x == r.right() && y < r.bottom())
        {
            return Some(Side::Left);
        }
        self.side(Side::Right)
            .is_some_and(|r| x + 1 == r.x && y < r.bottom())
            .then_some(Side::Right)
    }
}

/// What [`Frame::describe`] says about a side.
pub struct Described {
    pub shown: bool,
    pub focused: bool,
    pub size: u16,
    /// The panel it shows, or showed last.
    pub active: &'static str,
    pub tabs: Vec<&'static str>,
}

/// Something in a title row that can be clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    File(DocumentId),
    Panel(usize),
    /// One of a panel's tabs: the panel and the tab.
    Tab(usize, usize),
}

/// What the pressed mouse button is holding.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Grab {
    /// An edge, and how far above the bottom panel's title row it was taken.
    Edge(Side, u16),
    Panel(Side),
    Editor,
    /// Nothing: the click has done all it does.
    Done,
}

/// Where the editor is, to notice that a command run from a panel went somewhere.
pub type Place = (
    helix_view::ViewId,
    DocumentId,
    Option<helix_core::Selection>,
);

pub fn place(editor: &Editor) -> Option<Place> {
    let view = editor.tree.try_get(editor.tree.focus)?;
    let doc = editor.document(view.doc)?;
    Some((view.id, view.doc, doc.selections().get(&view.id).cloned()))
}

pub struct Frame {
    pub(super) panels: Vec<Box<dyn Panel>>,
    slots: [Slot; 3],
    /// The side with focus; `None` is the editor.
    focus: Option<Side>,
    screen: Rect,
    pub(super) grab: Option<Grab>,
    /// Which lines in sight can be folded.
    pub(crate) marks: Marks,
    pub(super) hits: Vec<(Rect, Hit)>,
    /// Set while a command started from a panel may still move the editor.
    pub(super) leaving: Option<Place>,
    /// For one that was typed: the text's version. `:w` may format the text, also a moment
    /// later, and the cursor moving along with that is not going anywhere.
    pub(super) typed_at: Option<i32>,
    /// How lit each title row is: left, right, bottom, editor.
    pub(super) lit: [f32; 4],
    /// Where the halo is now, in half-row pixels: x, y, width, height.
    pub(super) halo: Option<[f32; 4]>,
    last_frame: Option<Instant>,
    /// When the key menu that is showing came up.
    pub(super) menu_since: Option<Instant>,
    /// The function the cursor is in, and where that was looked up.
    pub(super) inside: (Option<(DocumentId, i32, usize)>, String),
    pub(super) terminal: Option<C>,
    pub(super) memory: Memory,
    git: Git,
    /// The panel that had focus at the last frame.
    had_focus: Option<usize>,
    /// The Markdown viewer over one of the splits, and whether keys went to it when it was
    /// last drawn.
    pub(super) preview: Option<Preview>,
    pub(super) reading: bool,
    /// Where the cursor of a search in the viewer is.
    pub(super) search_cursor: Option<Position>,
    /// What the chat wants to change, until the user answers.
    pub(super) review: Option<Review>,
}

impl Default for Frame {
    fn default() -> Self {
        let panels = panel::all();
        let first = |side| {
            panels
                .iter()
                .position(|p| p.side() == side)
                .expect("every side has a panel")
        };
        Self {
            slots: Side::ALL.map(|side| Slot {
                open: false,
                panel: first(side),
                size: None,
            }),
            panels,
            focus: None,
            screen: Rect::default(),
            grab: None,
            marks: Marks::default(),
            hits: Vec::new(),
            leaving: None,
            typed_at: None,
            lit: [0.0, 0.0, 0.0, 1.0],
            halo: None,
            last_frame: None,
            menu_since: None,
            inside: Default::default(),
            terminal: None,
            memory: Memory::default(),
            git: Git::default(),
            had_focus: None,
            preview: None,
            review: None,
            reading: false,
            search_cursor: None,
        }
    }
}

impl Frame {
    // ------------------------------------------------------------ panels

    fn find(&self, id: &str) -> Option<usize> {
        self.panels.iter().position(|p| p.id() == id)
    }

    /// The panel a side shows, if there is room for it.
    pub fn shown(&self, side: Side) -> Option<usize> {
        self.areas().side(side)?;
        Some(self.slots[side as usize].panel)
    }

    /// The side with focus. A panel that doesn't fit on the screen can't have it.
    pub fn focus(&self) -> Option<Side> {
        self.focus.filter(|&side| self.shown(side).is_some())
    }

    /// A command started from a panel took the editor somewhere since it was last asked.
    pub(super) fn left(&mut self, editor: &Editor) -> bool {
        let Some(was) = &self.leaving else {
            return false;
        };
        let now = place(editor);
        if now.as_ref() == Some(was) {
            return false;
        }
        let version = now
            .as_ref()
            .and_then(|(_, id, _)| editor.document(*id))
            .map(|doc| doc.version());
        let same_file = now.as_ref().is_some_and(|n| (n.0, n.1) == (was.0, was.1));
        if same_file && self.typed_at.is_some() && self.typed_at != version {
            (self.leaving, self.typed_at) = (now, version);
            return false;
        }
        true
    }

    pub fn focused_panel(&mut self) -> Option<&mut Box<dyn Panel>> {
        let i = self.shown(self.focus()?)?;
        self.panels.get_mut(i)
    }

    /// The id of the focused panel, or `None` for the editor.
    pub fn focused_id(&self) -> Option<&'static str> {
        Some(self.panels[self.shown(self.focus()?)?].id())
    }

    pub fn set_focus(&mut self, side: Option<Side>) {
        self.focus = side;
        (self.leaving, self.typed_at) = (None, None);
    }

    /// The one rule for every panel key: closed opens, open takes focus, focused closes.
    /// False when the screen is too small to show it.
    pub fn toggle(&mut self, id: &str) -> bool {
        let Some(i) = self.find(id) else { return false };
        let side = self.panels[i].side();
        if self.focus() == Some(side) && self.shown(side) == Some(i) {
            self.slots[side as usize].open = false;
            self.set_focus(None);
            return true;
        }
        self.show(i)
    }

    /// Open a panel if needed and focus it.
    pub fn show(&mut self, i: usize) -> bool {
        let side = self.panels[i].side();
        let slot = &mut self.slots[side as usize];
        (slot.open, slot.panel) = (true, i);
        self.set_focus(Some(side));
        self.shown(side).is_some()
    }

    /// Open the chat and give it focus. False when the screen is too small to show it.
    pub fn show_chat(&mut self) -> bool {
        self.find("chat").is_some_and(|i| self.show(i))
    }

    /// A new terminal, shown and focused. False when the screen is too small to show it.
    pub fn open_terminal(&mut self, what: Open) -> bool {
        let Some(i) = self.find("terminal") else {
            return false;
        };
        self.panels[i].open(what);
        self.show(i)
    }

    /// Go to the next or previous terminal, or close the current one. Closing doesn't bring up a
    /// hidden panel.
    pub fn terminal_command(&mut self, name: &str, editor: &mut Editor) {
        let Some(i) = self.find("terminal") else {
            return;
        };
        if name != "close" {
            self.show(i);
        }
        self.panels[i].command(name, editor);
        helix_event::request_redraw();
    }

    /// Let the panels on screen look at the outside world.
    pub(super) fn idle(&mut self, cx: &mut crate::compositor::Context) {
        for side in Side::ALL {
            if let Some(i) = self.shown(side) {
                self.panels[i].idle(cx);
            }
        }
    }

    /// The project's folder, for tests: ph itself finds it from the working directory.
    pub fn set_root(&mut self, root: &std::path::Path) {
        for panel in &mut self.panels {
            panel.set_root(root);
        }
    }

    /// Close a panel, if its side is showing it.
    pub fn close(&mut self, id: &str) {
        let Some(i) = self.find(id) else { return };
        let side = self.panels[i].side();
        if self.slots[side as usize].panel == i {
            self.hide(side);
        }
    }

    pub fn hide(&mut self, side: Side) {
        self.slots[side as usize].open = false;
        if self.focus == Some(side) {
            self.set_focus(None);
        }
    }

    /// Show what a side holds, and give it focus if asked to.
    pub fn reveal(&mut self, side: Side, focus: bool) {
        self.slots[side as usize].open = true;
        if focus {
            self.set_focus(Some(side));
        }
    }

    /// One side, for telling the chat about it.
    pub fn describe(&self, side: Side) -> Described {
        let slot = self.slots[side as usize];
        let area = self.areas().side(side);
        let size = area.map_or_else(
            || self.size_of(side),
            |r| match side {
                Side::Bottom => r.height,
                Side::Left | Side::Right => r.width,
            },
        );
        let tabs = self.panels.iter().filter(|p| p.side() == side);
        Described {
            shown: area.is_some(),
            focused: self.focus() == Some(side),
            size,
            active: self.panels[slot.panel].id(),
            tabs: tabs.map(|p| p.id()).collect(),
        }
    }

    /// The Terminal panel's screen, if there is one.
    pub fn terminal_screen(&self) -> Option<String> {
        self.panels
            .iter()
            .find(|p| p.id() == "terminal")
            .and_then(|p| p.screen_text())
    }

    /// Type a command into the Terminal panel.
    pub fn terminal_send(&mut self, text: &str) -> bool {
        let Some(i) = self.panels.iter().position(|p| p.id() == "terminal") else {
            return false;
        };
        self.panels[i].send_text(text)
    }

    /// Put another panel in the place of the one with its id.
    #[cfg(feature = "integration")]
    pub fn replace(&mut self, panel: Box<dyn Panel>) {
        if let Some(i) = self.find(panel.id()) {
            self.panels[i] = panel;
        }
    }

    /// Hear what the panels have to say, and tell them what may have changed.
    pub(super) fn attend(&mut self, cx: &mut crate::compositor::Context) {
        for i in 0..self.panels.len() {
            match self.panels[i].request() {
                None => {}
                Some(Request::Close) => {
                    let id = self.panels[i].id();
                    self.close(id);
                }
                Some(Request::Run(run)) => run(self, cx),
            }
        }
        self.signal_terminal();
        let focus = self.focus().and_then(|side| self.shown(side));
        let left = std::mem::replace(&mut self.had_focus, focus).filter(|&i| Some(i) != focus);
        if left.is_some_and(|i| self.panels[i].changes_files()) {
            self.files_changed(false);
        }
        for panel in &mut self.panels {
            panel.update(cx.editor);
        }
    }

    /// Move focus through what is open, in screen order: left, editor, right, bottom.
    pub fn step(&mut self, back: bool) {
        let mut all = vec![
            Some(Side::Left),
            None,
            Some(Side::Right),
            Some(Side::Bottom),
        ];
        all.retain(|side| side.is_none_or(|s| self.shown(s).is_some()));
        let at = all.iter().position(|&s| s == self.focus()).unwrap_or(0);
        let by = if back { all.len() - 1 } else { 1 };
        self.set_focus(all[(at + by) % all.len()]);
    }

    /// Move the focused panel's edge the way the arrow points.
    pub fn move_edge(&mut self, dx: i32, dy: i32) {
        let Some(side) = self.focus() else { return };
        let Some(r) = self.areas().side(side) else {
            return;
        };
        let size = match side {
            Side::Left => r.width as i32 + dx * 2,
            Side::Right => r.width as i32 - dx * 2,
            Side::Bottom => r.height as i32 - dy,
        };
        self.set_size(side, size);
    }

    /// Put the edge being dragged under the pointer.
    pub fn drag(&mut self, side: Side, above: u16, x: u16, y: u16) {
        let (w, h) = (self.screen.width as i32, self.screen.height as i32);
        let size = match side {
            Side::Left => x as i32,
            Side::Right => w - x as i32 - 1,
            Side::Bottom => h - 1 - y as i32 - above as i32,
        };
        self.set_size(side, size);
    }

    pub(super) fn set_size(&mut self, side: Side, size: i32) {
        let size = self.fit(side, size.clamp(0, u16::MAX as i32) as u16);
        self.slots[side as usize].size = Some(size);
    }

    /// Its size, or how big it opens before anyone has resized it.
    fn size_of(&self, side: Side) -> u16 {
        self.slots[side as usize].size.unwrap_or(match side {
            Side::Left => 22,
            Side::Right => 44,
            Side::Bottom => (u32::from(self.screen.height) * 38 / 100) as u16,
        })
    }

    /// What is on screen keeps the size it has, also when the screen's changes later.
    pub(super) fn settle_sizes(&mut self) {
        for side in Side::ALL {
            if self.shown(side).is_some() {
                self.slots[side as usize].size = Some(self.size_of(side));
            }
        }
    }

    fn fit(&self, side: Side, size: u16) -> u16 {
        let (w, h) = (self.screen.width as u32, self.screen.height);
        match side {
            Side::Left => size.clamp(14, (w / 2).max(14) as u16),
            Side::Right => size.clamp(20, (w * 2 / 3).max(20) as u16),
            // Never more than half of what is above the hint line.
            Side::Bottom => {
                let half = h.saturating_sub(1) / 2;
                let most = h.saturating_sub(LEAST.1).max(LEAST_BOTTOM).min(half);
                size.clamp(LEAST_BOTTOM.min(most), most)
            }
        }
    }

    // ------------------------------------------------------------ git

    /// Read the repository of the file in use, or of the working directory.
    pub(super) fn watch_git(&mut self, editor: &Editor) {
        let Some(view) = editor.tree.try_get(editor.tree.focus) else {
            return;
        };
        if editor.document(view.doc).is_none() {
            return;
        }
        let dir = super::git::folder(editor, None);
        self.git.watch(&dir, || {
            let workspace = helix_loader::find_workspace_in(&dir).0;
            let trust = editor.workspace_trust.query(&workspace, TrustQuery::Git);
            trust.is_trusted()
        });
    }

    /// The branch and changes, as last read.
    pub fn git_status(&self) -> Option<Arc<Status>> {
        self.git.status()
    }

    /// Call after anything that changes the repository.
    pub fn refresh_git(&self) {
        self.git.refresh();
    }

    /// A save, or a return to ph.
    pub fn files_changed(&mut self, saved: bool) {
        self.refresh_git();
        for panel in &mut self.panels {
            panel.files_changed(saved);
        }
    }

    /// Open a panel and give it one of its commands.
    pub fn command(&mut self, id: &str, name: &str, editor: &mut Editor) {
        let Some(i) = self.find(id) else { return };
        self.show(i);
        self.panels[i].command(name, editor);
    }

    // ------------------------------------------------------------ layout

    /// The terminal's own background, which transparent themes are mixed from.
    pub fn set_terminal(&mut self, background: Option<Color>) {
        self.terminal = background.and_then(rgb);
    }

    pub fn set_screen(&mut self, screen: Rect) {
        self.screen = screen;
    }

    pub fn screen(&self) -> Rect {
        self.screen
    }

    /// Where everything goes. Sizes are fitted here and not stored, so a small screen doesn't
    /// change what is remembered.
    pub fn areas(&self) -> Areas {
        let (w, h) = (self.screen.width, self.screen.height);
        let room = w >= LEAST.0 && h >= LEAST.1;
        let slot = |side: Side| {
            let slot = self.slots[side as usize];
            (room && slot.open).then(|| self.fit(side, self.size_of(side)))
        };
        let mut a = Areas::default();
        // The last row is the hint line.
        let mut end = h.saturating_sub(1);
        if let Some(n) = slot(Side::Bottom) {
            a.sides[Side::Bottom as usize] = Some(Rect::new(0, end - n, w, n));
            end -= n + 1;
        }
        let (mut x0, mut x1) = (0, w);
        let mut spare = w.saturating_sub(EDITOR_WIDTH);
        if let Some(size) = slot(Side::Left) {
            let share = if slot(Side::Right).is_some() { 2 } else { 1 };
            let n = size.min(spare / share);
            a.sides[Side::Left as usize] = Some(Rect::new(0, 0, n, end));
            x0 = n + 1;
            spare = spare.saturating_sub(n + 1);
        }
        if let Some(size) = slot(Side::Right) {
            let n = size.min(spare);
            a.sides[Side::Right as usize] = Some(Rect::new(w - n, 0, n, end));
            x1 -= n + 1;
        }
        let title = (end >= 3) as u16;
        a.title = Rect::new(x0, 0, x1 - x0, title);
        a.splits = Rect::new(x0, title, x1 - x0, end - title);
        a
    }

    /// Inside a panel, below its title row.
    pub fn inside(&self, side: Side) -> Option<Rect> {
        self.areas().side(side).map(|r| r.clip_top(1))
    }

    /// The part of a side's panel that has the focus, with the title row if it is under that.
    fn focused_part(&self, side: Side) -> Option<Rect> {
        let area = self.areas().side(side)?;
        let inside = area.clip_top(1);
        let part = self.panels[self.shown(side)?].part(inside);
        Some(if part.y == inside.y {
            Rect::new(part.x, area.y, part.width, part.bottom() - area.y)
        } else {
            part
        })
    }

    pub fn side_at(&self, x: u16, y: u16) -> Option<Side> {
        let a = self.areas();
        Side::ALL
            .into_iter()
            .find(|&s| a.side(s).is_some_and(|r| has(r, x, y)))
    }

    pub fn hit(&self, x: u16, y: u16) -> Option<Hit> {
        let hit = self.hits.iter().find(|(r, _)| has(*r, x, y));
        hit.map(|(_, hit)| *hit)
    }

    pub fn cursor(&self) -> Option<(Option<Position>, CursorKind)> {
        let Some(side) = self.focus() else {
            return self.preview_cursor();
        };
        Some(self.panels[self.shown(side)?].cursor(self.inside(side)?))
    }

    // ------------------------------------------------------------ time

    /// Move the light one step on. True while something is still moving.
    pub(super) fn tick(&mut self) -> bool {
        let now = Instant::now();
        // The first step after a rest counts as one frame, however long the rest was.
        let dt = self
            .last_frame
            .map_or(0.016, |last| (now - last).as_secs_f32().min(0.05));
        let areas = self.areas();
        let focus = self.focus();
        let r = focus
            .and_then(|s| self.focused_part(s))
            .unwrap_or_else(|| areas.editor());
        let to = [
            r.x as f32,
            r.y as f32 * 2.0,
            r.width as f32,
            r.height as f32 * 2.0,
        ];
        let halo = self.halo.get_or_insert(to);
        for (h, t) in halo.iter_mut().zip(to) {
            *h += (t - *h) * (1.0 - (-dt * 14.0).exp());
            if (t - *h).abs() < 0.2 {
                *h = t;
            }
        }
        let mut moving = *halo != to;
        let lit = focus.map_or(3, |s| s as usize);
        for (i, l) in self.lit.iter_mut().enumerate() {
            let t = (i == lit) as u8 as f32;
            *l += (t - *l) * (1.0 - (-dt * 16.0).exp());
            if (t - *l).abs() < 0.01 {
                *l = t;
            }
            moving |= *l != t;
        }
        moving |= self.menu_rise() < 1.0;
        self.last_frame = moving.then_some(now);
        moving
    }

    /// How far a key menu has come up, from 0 to 1.
    pub(super) fn menu_rise(&self) -> f32 {
        self.menu_since.map_or(1.0, |at| {
            let t = (at.elapsed().as_secs_f32() / 0.12).min(1.0);
            1.0 - (1.0 - t).powi(3)
        })
    }

    // ------------------------------------------------------------ remembering

    pub fn open_ids(&self) -> Vec<String> {
        let open = self.slots.iter().filter(|s| s.open);
        open.map(|s| self.panels[s.panel].id().into()).collect()
    }

    /// Open these without taking focus.
    pub fn reopen(&mut self, ids: &[String]) {
        for id in ids {
            let Some(i) = self.find(id) else { continue };
            let slot = &mut self.slots[self.panels[i].side() as usize];
            (slot.open, slot.panel) = (true, i);
        }
    }

    /// The width or height of each side that has one yet: left, right, bottom.
    pub fn sizes(&self) -> [Option<u16>; 3] {
        self.slots.map(|s| s.size)
    }

    pub fn set_sizes(&mut self, sizes: [Option<u16>; 3]) {
        for (slot, size) in self.slots.iter_mut().zip(sizes) {
            slot.size = size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u16, h: u16) -> Frame {
        let mut f = Frame::default();
        f.set_screen(Rect::new(0, 0, w, h));
        f
    }

    fn all_open(w: u16, h: u16) -> Frame {
        let mut f = frame(w, h);
        f.reopen(&["files".into(), "problems".into(), "chat".into()]);
        f
    }

    #[test]
    fn every_f_key_follows_the_same_rule() {
        for id in ["files", "git", "terminal", "problems", "chat"] {
            let mut f = frame(170, 48);
            assert!(f.toggle(id));
            assert_eq!(f.focused_id(), Some(id), "{id} opens and takes focus");
            f.set_focus(None);
            assert!(f.toggle(id));
            assert_eq!(f.focused_id(), Some(id), "{id} takes focus when open");
            assert!(f.toggle(id));
            assert_eq!(f.focused_id(), None, "{id} gives focus back");
            assert!(f.open_ids().is_empty(), "{id} closes when focused");
        }
    }

    #[test]
    fn bottom_panels_take_turns() {
        let mut f = frame(170, 48);
        f.toggle("git");
        f.toggle("terminal");
        assert_eq!(f.focused_id(), Some("terminal"));
        assert_eq!(f.open_ids(), ["terminal"]);
        f.toggle("terminal");
        assert!(f.open_ids().is_empty());
    }

    #[test]
    fn focus_goes_round_what_is_open() {
        let mut f = all_open(170, 48);
        let order = [Some("chat"), Some("problems"), Some("files"), None];
        for id in order {
            f.step(false);
            assert_eq!(f.focused_id(), id);
        }
        for id in [Some("files"), Some("problems"), Some("chat"), None] {
            f.step(true);
            assert_eq!(f.focused_id(), id);
        }
        let mut f = frame(170, 48);
        f.step(false);
        assert_eq!(f.focused_id(), None, "nothing else is open");
    }

    #[test]
    fn every_line_drags() {
        let mut f = all_open(170, 48);
        let a = f.areas();
        let size = |f: &Frame, s| f.areas().side(s).map(|r| (r.width, r.height)).unwrap();
        let (l, r, b) = (
            a.side(Side::Left).unwrap(),
            a.side(Side::Right).unwrap(),
            a.side(Side::Bottom).unwrap(),
        );
        assert_eq!(a.edge(l.right(), 10), Some(Side::Left));
        assert_eq!(a.edge(r.x - 1, 10), Some(Side::Right));
        assert_eq!(a.edge(60, b.y - 1), Some(Side::Bottom));
        assert_eq!(a.edge(60, b.y), Some(Side::Bottom));
        assert_eq!(a.edge(60, 10), None);

        f.drag(Side::Left, 0, l.right() + 5, 10);
        assert_eq!(size(&f, Side::Left).0, l.width + 5);
        f.drag(Side::Right, 0, r.x - 1 - 5, 10);
        assert_eq!(size(&f, Side::Right).0, r.width + 5);
        // By the line above, then by the title row.
        f.drag(Side::Bottom, 1, 60, b.y - 1 - 3);
        assert_eq!(size(&f, Side::Bottom).1, b.height + 3);
        f.drag(Side::Bottom, 0, 60, b.y);
        assert_eq!(size(&f, Side::Bottom).1, b.height);
    }

    #[test]
    fn arrows_move_the_edge_the_way_they_point() {
        for (id, side, dx, dy, grow) in [
            ("files", Side::Left, 1, 0, 2),
            ("chat", Side::Right, -1, 0, 2),
            ("git", Side::Bottom, 0, -1, 1),
        ] {
            let mut f = frame(170, 48);
            f.toggle(id);
            let size = |f: &Frame| {
                let r = f.areas().side(side).unwrap();
                if side == Side::Bottom {
                    r.height
                } else {
                    r.width
                }
            };
            let was = size(&f);
            f.move_edge(dx, dy);
            assert_eq!(size(&f), was + grow, "{id}");
            f.move_edge(-dx, -dy);
            assert_eq!(size(&f), was, "{id}");
            f.set_focus(None);
            f.move_edge(dx, dy);
            assert_eq!(size(&f), was, "{id} is not focused");
        }
    }

    /// Every panel of the bottom, in turn.
    fn bottoms(f: &Frame) -> Vec<&'static str> {
        let all = f.panels.iter().filter(|p| p.side() == Side::Bottom);
        all.map(|p| p.id()).collect()
    }

    #[test]
    fn the_bottom_keeps_its_height_whatever_it_shows() {
        let tall = |f: &Frame| f.areas().side(Side::Bottom).unwrap().height;
        let all = bottoms(&frame(170, 50));
        assert!(all.len() >= 3);
        for first in &all {
            let mut f = frame(170, 50);
            f.toggle(first);
            assert_eq!(tall(&f), 19, "38 percent, {first}");
            f.settle_sizes();
            f.set_screen(Rect::new(0, 0, 170, 80));
            assert_eq!(tall(&f), 19, "and stays as it was left");
            // From the least to the most, by the mouse and then by keys.
            for y in [79, 70, 60, 50, 41, 0] {
                f.drag(Side::Bottom, 0, 60, y);
                f.move_edge(0, 1);
                let rows = tall(&f);
                assert!((10..=39).contains(&rows), "{rows}");
                for id in &all {
                    if f.focused_id() != Some(id) {
                        f.toggle(id);
                    }
                    assert_eq!((f.focused_id(), tall(&f)), (Some(*id), rows));
                }
            }
        }
    }

    #[test]
    fn a_short_screen_gives_the_bottom_what_it_can() {
        for (h, rows) in [(14, 6), (18, 8), (20, 9), (24, 10), (30, 11), (50, 19)] {
            let mut f = frame(100, h);
            for id in bottoms(&f) {
                f.toggle(id);
                let area = f.areas().side(Side::Bottom).unwrap();
                assert_eq!(area.height, rows, "{h} {id}");
            }
        }
        // Nothing is forgotten meanwhile, and dragging past what can be shown keeps what was.
        let mut f = frame(100, 60);
        f.toggle("git");
        f.set_size(Side::Bottom, 25);
        f.set_screen(Rect::new(0, 0, 100, 20));
        f.settle_sizes();
        assert_eq!(f.sizes()[2], Some(25));
        f.set_screen(Rect::new(0, 0, 100, 50));
        f.drag(Side::Bottom, 0, 60, 0);
        assert_eq!(f.sizes()[2], Some(24));
    }

    /// Nothing overlaps, nothing leaves the screen, and the editor never disappears.
    #[test]
    fn everything_fits_at_any_size() {
        for w in (0..60).chain([80, 170, 400, 1000, u16::MAX]) {
            for h in (0..30).chain([48, 100, 300]) {
                for open in 0..8 {
                    let mut f = frame(w, h);
                    for (i, id) in ["files", "problems", "chat"].iter().enumerate() {
                        if open >> i & 1 == 1 {
                            f.reopen(&[id.to_string()]);
                        }
                    }
                    f.set_sizes([Some(500); 3]);
                    for _ in 0..2 {
                        let a = f.areas();
                        let screen = Rect::new(0, 0, w, h.saturating_sub(1));
                        let mut parts = vec![a.title, a.splits];
                        parts.extend(Side::ALL.iter().filter_map(|&s| a.side(s)));
                        for (i, r) in parts.iter().enumerate() {
                            assert_eq!(r.intersection(screen).area(), r.area(), "{w}x{h}");
                            for other in &parts[i + 1..] {
                                assert_eq!(r.intersection(*other).area(), 0, "{w}x{h}");
                            }
                        }
                        if w >= 40 && h >= 14 {
                            assert!(a.splits.width >= 28 && a.splits.height >= 4, "{w}x{h}");
                            assert_eq!(parts.len(), 2 + (open as u32).count_ones() as usize);
                        } else {
                            assert_eq!(parts.len(), 2, "no panels at {w}x{h}");
                        }
                        f.set_sizes([Some(0); 3]);
                    }
                }
            }
        }
    }

    #[test]
    fn a_small_screen_does_not_change_what_is_remembered() {
        let mut f = all_open(200, 60);
        f.set_sizes([Some(40), Some(90), Some(20)]);
        let before = f.areas();
        f.toggle("chat");
        f.set_screen(Rect::new(0, 0, 30, 10));
        assert_eq!(f.focused_id(), None, "the editor has focus meanwhile");
        f.set_screen(Rect::new(0, 0, 200, 60));
        assert_eq!(f.areas(), before);
        assert_eq!(f.focused_id(), Some("chat"));
    }
}
