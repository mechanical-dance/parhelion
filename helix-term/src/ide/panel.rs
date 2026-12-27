//! The one panel type. A panel draws its inside and answers keys and clicks. Opening, focus,
//! closing, resizing, title rows and remembering belong to the frame and are the same for all.

use std::path::{Path, PathBuf};

use helix_core::Position;
use helix_view::{
    graphics::{CursorKind, Rect},
    input::{KeyEvent, MouseEvent},
    Editor,
};

use super::{
    files::Files,
    log::Log,
    menu::Item,
    paint::Paint,
    problems::Problems,
    term::{Kind, Terminal},
    Frame,
};
use crate::compositor::{Component, Context};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
    Bottom,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Left, Side::Right, Side::Bottom];
}

/// What a panel made of a key or a click.
pub enum Reply {
    Done,
    /// Not mine. Space then opens the space menu and `:` the command line; any other key does
    /// nothing.
    Pass,
    /// Put the focus back in the editor.
    Editor,
    /// Go to a new shell in this folder.
    Terminal(PathBuf),
    /// Open a context menu at this cell.
    Menu(u16, u16, Vec<Item>),
    /// Put this over everything, such as a prompt. If it takes the editor somewhere, focus
    /// goes there too.
    Open(Box<dyn Component>),
}

/// What a panel asks of the frame.
pub enum Request {
    /// What it showed is over: close it.
    Close,
    /// Do something that takes the whole frame and the editor.
    Run(Job),
}

pub type Job = Box<dyn FnOnce(&mut Frame, &mut Context)>;

/// A new terminal.
pub enum Open {
    /// A shell, in this folder or the project's.
    Shell(Option<PathBuf>),
    /// A command line, run in the project's folder.
    Command(String),
}

pub trait Panel {
    /// Used to open and remember it.
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// The key in its title row that opens it.
    fn key(&self) -> &'static str;
    fn side(&self) -> Side;

    /// A quiet word after the name, such as a count.
    fn note(&self) -> Option<String> {
        None
    }

    /// Type text into the panel's program, if it has one. False when it doesn't.
    fn send_text(&mut self, _text: &str) -> bool {
        false
    }

    /// What the panel's program shows now, if it has one.
    fn screen_text(&self) -> Option<String> {
        None
    }

    /// Before every frame, shown or not: what the title row says may depend on the editor.
    fn update(&mut self, _editor: &Editor) {}

    /// Before every frame, shown or not. A panel whose own threads have news asks for a redraw
    /// and hands it over here.
    fn request(&mut self) -> Option<Request> {
        None
    }

    /// True for a panel that can change files or the repository, such as one with a program in
    /// it. Everyone is told to look again when the focus leaves it.
    fn changes_files(&self) -> bool {
        false
    }

    /// One of the typed commands that belongs to this panel.
    fn command(&mut self, _name: &str, _editor: &mut Editor) {}

    /// A file was just saved here, or ph has focus again and files may have changed elsewhere.
    fn files_changed(&mut self, _saved: bool) {}

    /// Draw the inside. The frame has already drawn the title row and the background.
    fn draw(&mut self, area: Rect, focused: bool, paint: &mut Paint, cx: &mut Context);

    /// A key while focused. F-keys, Cmd keys and Ctrl+Shift+arrows never get here; see
    /// [`Self::own_key`].
    fn key_event(&mut self, key: KeyEvent, cx: &mut Context) -> Reply;

    /// First refusal on one of ph's own keys while focused, for a panel where it means something
    /// else. True if it was taken.
    fn own_key(&mut self, _key: KeyEvent, _cx: &mut Context) -> bool {
        false
    }

    /// A click, drag, scroll or move that began inside. A click has already focused the panel.
    fn mouse_event(&mut self, _event: &MouseEvent, _area: Rect, _cx: &mut Context) -> Reply {
        Reply::Pass
    }

    fn paste(&mut self, _text: &str, _cx: &mut Context) {}

    /// Where the text cursor goes while focused.
    fn cursor(&self, _area: Rect) -> (Option<Position>, CursorKind) {
        (None, CursorKind::Hidden)
    }

    /// What its keys do, for the bottom line. The frame adds how to close it.
    fn hints(&self) -> &'static str;

    /// What a right-click on this cell offers.
    fn menu(&mut self, _x: u16, _y: u16, _area: Rect, _cx: &mut Context) -> Vec<Item> {
        Vec::new()
    }

    /// Do one of its own menu items.
    fn act(&mut self, _name: &'static str, _cx: &mut Context) -> Reply {
        Reply::Done
    }

    /// The part of its inside that has the focus, for the halo to go around.
    fn part(&self, area: Rect) -> Rect {
        area
    }

    /// The lines between its parts, cell by cell.
    fn lines(&self, _area: Rect) -> Vec<(u16, u16, &'static str)> {
        Vec::new()
    }

    /// What it holds, when it holds several, by name, and the one showing. The names stand in
    /// the title row.
    fn tabs(&self) -> Option<(Vec<&str>, usize)> {
        None
    }

    /// Show one of its [`Self::tabs`].
    fn select_tab(&mut self, _at: usize) {}

    /// Hold one more program, and show it.
    fn open(&mut self, _what: Open) {}

    /// The keys have been quiet for a moment: a good time for a panel on screen to look at the
    /// outside world. Must not block.
    fn idle(&mut self, _cx: &mut Context) {}

    /// The project's folder, when it isn't to be found from the working directory.
    fn set_root(&mut self, _root: &Path) {}
}

/// Every panel, in the order of their keys.
pub fn all() -> Vec<Box<dyn Panel>> {
    vec![
        Box::new(Files::default()),
        Box::new(Terminal::new(Kind::Git)),
        Box::<Log>::default(),
        Box::new(Terminal::new(Kind::Terminal)),
        Box::<Problems>::default(),
        Box::new(Terminal::new(Kind::Chat)),
    ]
}
