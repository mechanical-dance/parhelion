//! The menu of keys that comes up after Space, `g`, `[` and the like: in the editor's bottom
//! right corner, just above its status line. It lists whatever the keymap has, in short words.

use helix_view::{graphics::Rect, info::Info};

use super::{frame::Frame, menu::key_label, paint::*};
use crate::keymap::{KeyTrie, KeyTrieNode, MappableCommand, ReverseKeymap};

/// Group, command, short name. The order here is the order in the menu.
const WORDS: &[(&str, &str, &str)] = &[
    ("Find", "file_picker", "file"),
    ("Find", "file_picker_in_current_directory", "file from here"),
    ("Find", "buffer_picker", "open file"),
    ("Find", "changed_file_picker", "changed file"),
    ("Find", "lsp_or_syntax_symbol_picker", "symbol"),
    (
        "Find",
        "lsp_or_syntax_workspace_symbol_picker",
        "any symbol",
    ),
    ("Find", "global_search", "text"),
    ("Find", "diagnostics_picker", "problem"),
    ("Find", "workspace_diagnostics_picker", "any problem"),
    ("Find", "jumplist_picker", "earlier place"),
    ("Find", "last_picker", "last list"),
    ("Find", "file_explorer", "folder"),
    (
        "Find",
        "file_explorer_in_current_buffer_directory",
        "file's folder",
    ),
    ("Find", "theme_list", "theme"),
    ("Find", "command_palette", "any command"),
    ("Code", "markdown_view", "read Markdown"),
    ("Code", "hover", "docs"),
    ("Code", "code_action", "quick fix"),
    ("Code", "rename_symbol", "rename"),
    (
        "Code",
        "select_references_to_symbol_under_cursor",
        "all uses",
    ),
    ("Code", "toggle_comments", "comment"),
    ("Code", "toggle_block_comments", "block comment"),
    ("Code", "toggle_line_comments", "line comment"),
    ("Code", "yank_to_clipboard", "copy"),
    ("Code", "yank_main_selection_to_clipboard", "copy main"),
    ("Code", "paste_clipboard_after", "paste"),
    ("Code", "paste_clipboard_before", "paste before"),
    ("Code", "replace_selections_with_clipboard", "paste over"),
    ("Panels", "files_panel", "files"),
    ("Panels", "git_panel", "git"),
    ("Panels", "terminal_panel", "terminal"),
    ("Panels", "problems_panel", "problems"),
    ("Panels", "chat_panel", "chat"),
    ("", "goto_file_start", "top"),
    ("", "goto_last_line", "end"),
    ("", "goto_next_diag", "problem"),
    ("", "goto_prev_diag", "problem"),
    ("", "goto_first_diag", "first problem"),
    ("", "goto_last_diag", "last problem"),
    ("", "goto_next_buffer", "next file"),
    ("", "goto_previous_buffer", "previous file"),
    ("", "toggle_fold", "fold or expand"),
    ("", "fold_block", "fold block"),
    ("", "expand_block", "expand block"),
    ("", "fold_all", "fold all"),
    ("", "expand_all", "expand all"),
];

/// A heading and the keys under it.
type Column = (String, Vec<(String, String)>);

/// What a menu is called, from Helix's name for it.
fn heading(name: &str) -> String {
    match name {
        "Goto" => "Go to",
        "Left bracket" => "Previous",
        "Right bracket" => "Next",
        "Window" => "Splits",
        "Window resize mode" => "Resize the split",
        "Debug (experimental)" => "Debug",
        other => other,
    }
    .into()
}

fn known(command: &str) -> Option<usize> {
    WORDS.iter().position(|(_, name, _)| *name == command)
}

/// Helix's description of a command, without what the heading already says.
fn short(doc: &str) -> String {
    const SAID: [&str; 5] = [
        "Goto next ",
        "Goto previous ",
        "Goto ",
        "Grow focused container ",
        "Shrink focused container ",
    ];
    let doc = doc.trim_end_matches('.');
    for (i, said) in SAID.iter().enumerate() {
        if let Some(rest) = doc.strip_prefix(said) {
            return match i {
                3 => format!("grow {rest}"),
                4 => format!("shrink {rest}"),
                _ => rest.into(),
            };
        }
    }
    let mut chars = doc.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A `:command` in the user's config: a shell command goes by the program it ends with.
fn own_words(command: &MappableCommand) -> String {
    match command {
        MappableCommand::Typable { name, args, .. } if name == "run-shell-command" => {
            let last = args.split_whitespace().next_back().unwrap_or("shell");
            last.trim_matches(['"', '\'']).into()
        }
        MappableCommand::Typable { name, .. } => name.replace('-', " "),
        _ => short(command.doc()),
    }
}

/// The columns for a menu. `keys` finds the panels' keys, which the space menu lists too.
pub fn columns(node: &KeyTrieNode, name: &str, keys: &ReverseKeymap) -> Vec<Column> {
    // One key for each thing it can do: the shortest.
    let mut rows: Vec<(usize, String, String)> = Vec::new();
    for (key, trie) in node.iter() {
        let (at, what) = match trie {
            KeyTrie::MappableCommand(c) if c.name() == "no_op" => continue,
            KeyTrie::MappableCommand(c) => match known(c.name()) {
                Some(i) => (i, WORDS[i].2.into()),
                None => (WORDS.len(), own_words(c)),
            },
            KeyTrie::Node(n) => (WORDS.len(), heading(&n.infobox().title).to_lowercase()),
            KeyTrie::Sequence(_) => (WORDS.len(), "several commands".into()),
        };
        let key = key_label(&[*key]);
        match rows.iter_mut().find(|(_, _, w)| *w == what) {
            Some(row) if row.1.len() > key.len() => row.1 = key,
            Some(_) => {}
            None => rows.push((at, key, what)),
        }
    }
    if name != "Space" {
        let rows = rows.into_iter().map(|(_, key, what)| (key, what));
        return vec![(heading(name), rows.collect())];
    }
    for (i, (_, command, what)) in WORDS.iter().enumerate() {
        if let ("Panels", Some(all)) = (WORDS[i].0, keys.get(*command)) {
            if let Some(key) = all.first() {
                rows.push((i, key_label(key), what.to_string()));
            }
        }
    }
    rows.sort_by_key(|row| row.0);
    let mut out: Vec<Column> = Vec::new();
    for (i, key, what) in rows {
        let group = WORDS.get(i).map_or("More", |w| w.0);
        match out.iter_mut().find(|c| c.0 == group) {
            Some(column) => column.1.push((key, what)),
            None => out.push((group.into(), vec![(key, what)])),
        }
    }
    out
}

/// Helix also shows registers and other lists this way: a key and what it is on each line.
pub fn plain(info: &Info) -> Vec<Column> {
    let rows = info.text.lines().map(|line| {
        let (key, what) = line.split_once("  ").unwrap_or(("", line));
        (key.trim().into(), what.trim().into())
    });
    vec![(info.title.to_string(), rows.collect())]
}

/// Columns that are taller than `rows` go on in the next one.
fn wrap(columns: Vec<Column>, rows: usize) -> Vec<Column> {
    let mut out = Vec::new();
    for (name, all) in columns {
        let mut name = name;
        for part in all.chunks(rows.max(1)) {
            out.push((std::mem::take(&mut name), part.to_vec()));
        }
    }
    out
}

impl Frame {
    pub fn draw_keys(&self, p: &mut Paint, columns: Vec<Column>) {
        const MOST: u16 = 30;
        let (look, e, screen) = (p.look, self.areas().splits, self.screen());
        // A heading, the edges, and the status line below.
        let columns = wrap(columns, e.height.saturating_sub(5) as usize);
        let wide = |rows: &[(String, String)]| {
            let key = rows.iter().map(|r| width(&r.0)).max().unwrap_or(0).max(1);
            let what = rows.iter().map(|r| width(&r.1)).max().unwrap_or(0);
            (key, (key + 2 + what + 2).clamp(16, MOST))
        };
        let sizes: Vec<_> = columns.iter().map(|c| wide(&c.1)).collect();
        let w = (sizes.iter().map(|s| s.1).sum::<u16>() + 3).min(screen.width);
        let tall = columns.iter().map(|c| c.1.len()).max().unwrap_or(0) as u16 + 3;
        let y = e.bottom().saturating_sub(tall + 1);
        // It comes up from the status line.
        let y = y + ((1.0 - self.menu_rise()) * 1.5) as u16;
        let r = Rect::new(e.right().saturating_sub(w), y, w, tall);
        let r = r.intersection(screen.clip_bottom(1));
        p.float(r);
        let mut x = r.x + 2;
        for ((name, rows), (key, wide)) in columns.iter().zip(sizes) {
            let end = (x + wide - 1).min(r.right().saturating_sub(1));
            p.put(x, r.y + 1, end, name, text(look.faint, false));
            for (n, (k, what)) in rows.iter().enumerate() {
                let y = r.y + 2 + n as u16;
                if y + 1 >= r.bottom() {
                    break;
                }
                p.put(x, y, end, k, text(look.accent, false));
                p.put(x + key + 2, y, end, what, text(look.text, false));
            }
            x += wide;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap;
    use helix_view::document::Mode;

    fn menu(keys: &str) -> Vec<Column> {
        let all = keymap::default();
        let path: Vec<_> = keys.split(' ').map(|k| k.parse().unwrap()).collect();
        let node = all[&Mode::Normal].search(&path).unwrap().node().unwrap();
        let name = node.infobox().title;
        columns(node, &name, &all[&Mode::Normal].reverse_map())
    }

    #[test]
    fn the_space_menu_is_grouped() {
        let m = menu("space");
        let names: Vec<_> = m.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(names, ["Find", "Code", "Panels", "More"]);
        assert_eq!(m[0].1[0], ("f".into(), "file".into()));
        assert!(m[0].1.contains(&("t".into(), "theme".into())));
        assert_eq!(m[2].1[4], ("F5".into(), "chat".into()));
        assert!(m[3].1.contains(&("w".into(), "splits".into())));
    }

    #[test]
    fn other_menus_say_things_once() {
        let m = menu("]");
        assert_eq!(m[0].0, "Next");
        assert!(m[0].1.contains(&("f".into(), "function".into())));
        assert!(m[0].1.contains(&("d".into(), "problem".into())));
        // Ctrl+W, w and the arrows do the same; one key is enough.
        let m = menu("space w");
        assert!(m[0].1.iter().any(|r| r.0 == "h"));
        assert!(!m[0].1.iter().any(|r| r.0.contains("left")));
    }

    #[test]
    fn every_word_names_a_real_command() {
        for (_, command, _) in WORDS {
            assert!(
                command.parse::<keymap::MappableCommand>().is_ok(),
                "{command}"
            );
        }
    }

    #[test]
    fn long_columns_go_on_in_the_next() {
        let rows = |n: usize| (0..n).map(|i| (i.to_string(), "x".into())).collect();
        let out = wrap(vec![("A".into(), rows(5)), ("B".into(), rows(2))], 3);
        let shape: Vec<_> = out.iter().map(|c| (c.0.as_str(), c.1.len())).collect();
        assert_eq!(shape, [("A", 3), ("", 2), ("B", 2)]);
    }
}
