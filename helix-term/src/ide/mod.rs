//! Parhelion's own layer: panels around Helix's splits, and the look.
//!
//! `EditorView` owns one [`Frame`]. It asks the frame first about every event ([`events`]), lets it
//! take its share of the screen ([`frame`]) and then draw around the splits ([`draw`]). A new panel
//! implements [`Panel`] and takes its placeholder's place in [`panel::all`]. Changes to Helix's own
//! files are marked `// ph:`.

mod actions;
mod chat;
mod blocks;
pub mod commands;
pub mod config;
mod draw;
mod edit;
mod events;
pub mod files;
pub mod fold;
mod frame;
pub mod git;
pub mod git_state;
pub mod inbox;
mod keymenu;
mod log;
pub mod look;
mod markdown;
mod marks;
pub mod menu;
pub mod outro;
pub mod paint;
pub mod panel;
mod problems;
mod scan;
mod toggles;
pub mod tutor;
#[cfg(feature = "integration")]
pub use scan::set_project;
pub mod state;
pub mod status;
mod tabs;
pub(crate) mod term;
#[cfg(feature = "integration")]
pub use term::{Kind, Terminal};
pub mod themes;

pub use frame::{Areas, Frame, Hit};
pub use panel::{Open, Panel, Reply, Request, Side};

use helix_view::{document::Mode, info::Info, Editor};
use tui::buffer::Buffer as Surface;

use crate::{
    keymap::{KeyTrie, KeyTrieNode},
    ui::EditorView,
};

impl EditorView {
    /// The keys that can follow the ones typed so far. `None` when no command is half typed.
    fn next_keys(&self, mode: Mode) -> Option<KeyTrieNode> {
        let typed = self.keymaps.pending();
        let from = match self.keymaps.sticky() {
            Some(node) => KeyTrie::Node(node.clone()),
            None if typed.is_empty() => return None,
            None => self.keymaps.map()[&mode].clone(),
        };
        from.search(typed)?.node().cloned()
    }

    /// Draw the menu of keys that can follow the ones typed so far.
    pub(crate) fn draw_key_menu(&mut self, info: &Info, surface: &mut Surface, editor: &Editor) {
        let node = self.next_keys(editor.mode());
        let columns = match node {
            Some(node) => {
                let keys = self.keymaps.map()[&editor.mode()].reverse_map();
                keymenu::columns(&node, &info.title, &keys)
            }
            None => keymenu::plain(info),
        };
        let look = look::Look::of(&editor.theme);
        self.frame
            .draw_keys(&mut paint::Paint::new(surface, look), columns);
    }
}
