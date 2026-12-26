//! How ph looks in any Helix theme. The theme's own colours are used as they are; bars, lines,
//! floats and the halo are worked out from its background and text.

use helix_view::{
    graphics::{Modifier, Style},
    theme::Loader,
    Theme,
};

use super::paint::*;

/// Our own colours. A theme can set any of the made-up ones itself under `ph.*`.
pub const OURS: &str = "parhelion-glory";

/// Where `dress` keeps what the theme said before it changed it.
const RAW: &str = "ph.raw.";
/// The terminal's background, as the terminal told it.
const TERMINAL: &str = "ph.terminal";

/// Stands in for the background when the terminal does not say what it is.
const GUESS_DARK: C = hex(0x263640);
const GUESS_LIGHT: C = hex(0xF4F5F5);

#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub text: C,
    pub soft: C,
    pub faint: C,
    /// Quiet text in the title and status bars: the theme's own.
    pub dim: C,
    /// Quieter than the line numbers, for the marks beside them.
    pub mark: C,
    /// The one background, and whether it is left to the terminal.
    pub base: C,
    pub clear: bool,
    pub bar: C,
    pub float: C,
    pub cursor: C,
    pub edge: C,
    pub shadow: C,
    pub accent: C,
    pub warn: C,
    pub error: C,
    pub added: C,
    pub mine: C,
    /// The halo's colours, in order.
    pub ring: [C; 6],
}

/// What the theme says about a scope, before we changed anything.
fn raw(t: &Theme, scope: &str) -> Option<Style> {
    t.try_get_exact(&format!("{RAW}{scope}"))
        .or_else(|| t.try_get_exact(scope))
}

/// The first of these scopes that has a text colour.
fn fg(t: &Theme, scopes: &[&str]) -> Option<C> {
    scopes.iter().find_map(|s| rgb(raw(t, s)?.fg?))
}

fn bg(t: &Theme, scopes: &[&str]) -> Option<C> {
    scopes.iter().find_map(|s| rgb(raw(t, s)?.bg?))
}

fn text_of(t: &Theme) -> Option<C> {
    fg(t, &["ui.text", "ui.background"])
}

impl Look {
    pub fn of(t: &Theme) -> Self {
        let own = bg(t, &["ui.background"]);
        let base = own.or_else(|| bg(t, &[TERMINAL])).unwrap_or_else(|| {
            if is_light(t) {
                GUESS_LIGHT
            } else {
                GUESS_DARK
            }
        });
        let dark = is_dark(base);
        let text = text_of(t).unwrap_or(if dark { [235.0; 3] } else { [30.0; 3] });
        let made = |name: &str, or: C| fg(t, &[name]).unwrap_or(or);

        let keyword = fg(t, &["keyword", "keyword.control"]).unwrap_or(text);
        let string = fg(t, &["string"]).unwrap_or(text);
        let kind = fg(t, &["type", "constructor"]).unwrap_or(text);
        let error = fg(t, &["error", "diagnostic.error"]).unwrap_or(hex(0xF29A8E));
        let accent = seen(
            fg(t, &["function", "ui.statusline.normal", "keyword"]).unwrap_or(hex(0x7CCBF5)),
            base,
            3.0,
        );
        let line_number = fg(t, &["ui.linenr"]).unwrap_or(mix(text, base, 0.5));
        let window = fg(t, &["ui.window"]).unwrap_or(mix(base, text, 0.6));
        Self {
            text,
            soft: made("ph.soft", seen(mix(text, base, 0.2), base, 5.0)),
            faint: made("ph.faint", seen(mix(text, base, 0.5), base, 3.6)),
            dim: fg(t, &["ui.statusline.inactive", "ui.bufferline", "comment"])
                .unwrap_or(mix(text, base, 0.5)),
            mark: made("ph.mark", mix(line_number, base, 0.3)),
            base,
            clear: own.is_none(),
            bar: made("ph.bar", mix(base, text, 0.1)),
            float: made("ph.float", mix(base, text, 0.07)),
            cursor: bg(
                t,
                &["ui.cursor.primary", "ui.cursor.primary.normal", "ui.cursor"],
            )
            .filter(|&c| contrast(c, base) > 1.8)
            .unwrap_or(mix(base, text, 0.9)),
            edge: made("ph.edge", seen(mix(base, window, 0.5), base, 1.9)),
            shadow: made(
                "ph.shadow",
                mix(base, [0.0; 3], if dark { 0.8 } else { 0.5 }),
            ),
            accent,
            error,
            warn: fg(t, &["warning", "diagnostic.warning"]).unwrap_or(hex(0xF0D88F)),
            added: fg(t, &["diff.plus", "diff.plus.gutter"]).unwrap_or(string),
            mine: keyword,
            ring: [
                made("ph.ring.0", accent),
                made("ph.ring.1", mix(accent, string, 0.5)),
                made("ph.ring.2", string),
                made("ph.ring.3", kind),
                made("ph.ring.4", error),
                made("ph.ring.5", keyword),
            ],
        }
    }

    pub fn status_bar(&self) -> C {
        mix(self.base, self.bar, 0.7)
    }

    /// A row in a list or menu. The chosen one has `text`, bold, on `chosen`.
    pub fn row(&self) -> C {
        mix(self.soft, self.text, 0.4)
    }

    /// A row that matters less: the theme's own quiet colour, as long as it can be read.
    pub fn quiet_row(&self) -> C {
        let quiet = seen(self.dim, self.base, 4.5);
        let row = self.row();
        // In a few themes that colour is a bright one, or no text is brighter.
        if contrast(quiet, self.base) < 0.9 * contrast(row, self.base) {
            quiet
        } else {
            mix(row, self.base, 0.15)
        }
    }

    pub fn chosen(&self) -> C {
        mix(self.float, self.accent, 0.15)
    }

    /// The colour of a line between panels that the halo doesn't reach.
    pub fn line(&self) -> C {
        mix(self.base, self.edge, 0.7)
    }
}

/// Whether a theme is meant for a light background.
pub fn is_light(t: &Theme) -> bool {
    match (bg(t, &["ui.background"]), text_of(t)) {
        (Some(base), _) => !is_dark(base),
        // Transparent: dark text says it wants a light terminal.
        (None, Some(text)) => is_dark(text),
        (None, None) => t.name().contains("light"),
    }
}

/// Give Helix's own bars, split lines, cursor line, menus and popups our look, so its drawing code
/// can stay as it is. Does nothing to a theme that already has it.
pub fn dress(t: &mut Theme, terminal: Option<C>) {
    if t.try_get_exact(&format!("{RAW}ui.window")).is_some() {
        return;
    }
    if let Some(c) = terminal {
        t.set_ui(TERMINAL, Style::default().bg(ink(c)));
    }
    let look = Look::of(t);
    let bar = Style::default().bg(ink(look.status_bar()));
    let float = |c: C| Style::default().fg(ink(c)).bg(ink(look.float));
    let mode = |c: C| bar.fg(ink(c)).add_modifier(Modifier::BOLD);
    for (scope, style) in [
        (
            "ui.cursorline.primary",
            Style::default().bg(ink(mix(look.base, look.accent, 0.075))),
        ),
        ("ui.statusline", bar.fg(ink(look.soft))),
        ("ui.statusline.inactive", bar.fg(ink(look.dim))),
        ("ui.statusline.normal", mode(look.accent)),
        ("ui.statusline.insert", mode(look.added)),
        ("ui.statusline.select", mode(look.mine)),
        ("ui.window", Style::default().fg(ink(look.line()))),
        ("ui.menu", float(look.row())),
        (
            "ui.menu.selected",
            text(look.text, true).bg(ink(look.chosen())),
        ),
        ("ui.menu.scroll", float(look.edge)),
        ("ui.popup", float(look.text)),
        ("ui.popup.info", float(look.text)),
        ("ui.help", float(look.soft)),
    ] {
        let was = t.try_get_exact(scope).unwrap_or_default();
        t.set_ui(&format!("{RAW}{scope}"), was);
        t.set_ui(scope, style);
    }
}

/// Every theme there is: ours first, then by name.
pub fn names() -> Vec<String> {
    let mut all: Vec<String> = std::iter::once(helix_loader::config_dir())
        .chain(helix_loader::runtime_dirs().iter().cloned())
        .flat_map(|dir| Loader::read_names(&dir.join("themes")))
        .chain(["default".into(), "base16_default".into()])
        .filter(|name| name != OURS)
        .collect();
    all.sort();
    all.dedup();
    all.insert(0, OURS.into());
    all
}

/// Read a theme without filling the log with its author's mistakes.
pub fn load(loader: &Loader, name: &str) -> Option<Theme> {
    loader.load_with_warnings(name).ok().map(|(theme, _)| theme)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loader() -> Loader {
        Loader::new(helix_loader::runtime_dirs())
    }

    /// Every theme that ships has to stay readable and keep its panels apart.
    #[test]
    fn every_theme_reads_well() {
        let loader = loader();
        let names = names();
        assert!(names.len() > 100, "found only {} themes", names.len());
        for n in &names {
            let mut t = load(&loader, n).unwrap_or_else(|| panic!("{n} does not load"));
            dress(&mut t, None);
            let l = Look::of(&t);
            // A theme's own colours are its author's business; these are worked out here.
            for (c, least) in [(l.soft, 4.5), (l.faint, 3.5), (l.accent, 2.9)] {
                let got = contrast(c, l.base);
                assert!(got >= least, "{n}: {got:.1} is under {least}");
            }
            let (quiet, row) = (contrast(l.quiet_row(), l.base), contrast(l.row(), l.base));
            assert!(
                quiet >= f32::min(4.4, row * 0.7) && quiet < row * 0.95,
                "{n}: {quiet:.1} beside {row:.1}"
            );
            assert!(
                contrast(l.edge, l.base) >= 1.7,
                "{n}: edges are hard to see"
            );
        }
    }

    #[test]
    fn dressing_a_theme_twice_changes_nothing() {
        let mut t = load(&loader(), "nyxvamp-transparent").unwrap();
        let plain = Look::of(&t);
        dress(&mut t, None);
        let once = Look::of(&t);
        dress(&mut t, None);
        assert_eq!(format!("{plain:?}"), format!("{once:?}"));
        assert_eq!(format!("{once:?}"), format!("{:?}", Look::of(&t)));
        assert_ne!(
            t.get("ui.statusline"),
            raw(&t, "ui.statusline").unwrap(),
            "the status line wears our bar"
        );
    }

    /// Menus, popups and help get their colours from the look in every kind of theme.
    #[test]
    fn menus_look_like_our_lists() {
        for n in ["nyxvamp-transparent", "catppuccin_mocha", "github_light"] {
            let mut t = load(&loader(), n).unwrap();
            dress(&mut t, None);
            let l = Look::of(&t);
            for scope in ["ui.menu", "ui.popup", "ui.help"] {
                assert_eq!(t.get(scope).bg, Some(ink(l.float)), "{n} {scope}");
            }
            let chosen = t.get("ui.menu.selected");
            assert_eq!(chosen.bg, Some(ink(l.chosen())), "{n}");
            assert_eq!(chosen.fg, Some(ink(l.text)), "{n}");
        }
    }

    #[test]
    fn a_transparent_theme_mixes_from_the_terminals_background() {
        let mut t = load(&loader(), "nyxvamp-transparent").unwrap();
        dress(&mut t, Some(hex(0x102030)));
        let l = Look::of(&t);
        assert!(l.clear);
        assert_eq!(l.base, hex(0x102030));
        // A theme with a background of its own keeps it.
        let mut t = load(&loader(), "nyxvamp-veil").unwrap();
        dress(&mut t, Some(hex(0x102030)));
        assert!(!Look::of(&t).clear);
        assert_ne!(Look::of(&t).base, hex(0x102030));
    }

    #[test]
    fn our_own_colors_are_a_glory_at_night() {
        let l = Look::of(&load(&loader(), OURS).unwrap());
        for (c, want) in [
            (l.text, 0xDDE5E8),
            (l.soft, 0xA9B8BD),
            (l.faint, 0x7D919A),
            (l.dim, 0x7D919A),
            (l.base, 0x18222A),
            (l.bar, 0x293A45),
            (l.float, 0x22303A),
            (l.cursor, 0xE6CF8C),
            (l.edge, 0x5A7482),
            (l.shadow, 0x05090C),
            (l.accent, 0x7CC4EC),
            (l.ring[0], 0x6F7FD8),
            (l.ring[5], 0xA67FC4),
        ] {
            assert_eq!(c, hex(want));
        }
    }

    #[test]
    fn themes_know_if_they_are_light() {
        let loader = loader();
        let light = |n| is_light(&load(&loader, n).unwrap());
        assert!(light("github_light") && light("catppuccin_latte"));
        assert!(!light("nyxvamp-transparent") && !light("dracula") && !light(OURS));
    }
}
