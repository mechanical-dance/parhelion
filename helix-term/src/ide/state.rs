//! What ph remembers: the theme and the side panels' widths everywhere, and each project's open
//! panels, files and bottom panel height. `ph` or `ph <folder>` brings a project back; `ph <file>`
//! only opens that file and leaves the project's memory alone, so using ph to write a commit message can't replace it.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use helix_core::{coords_at_pos, pos_at_coords, Position, Selection};
use helix_view::{align_view, editor::Action, theme::Loader, Align, Editor, Theme};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use super::{frame::Frame, look};

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    /// The panels that are open.
    panels: Vec<String>,
    /// The file in the focused split.
    current: usize,
    /// How tall the bottom panel was left here, whatever it showed.
    bottom_height: Option<u16>,
    files: Vec<File>,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
    path: PathBuf,
    line: usize,
    column: usize,
}

/// The bottom's height was here too, once: it is each project's own now.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Sizes {
    left: Option<u16>,
    right: Option<u16>,
}

/// Something kept in a file, written only when it changed.
struct Kept<T> {
    file: PathBuf,
    saved: Option<T>,
    now: Option<T>,
}

impl<T: Clone + PartialEq + Serialize + DeserializeOwned> Kept<T> {
    fn read(file: PathBuf) -> Self {
        let saved: Option<T> = fs::read_to_string(&file)
            .ok()
            .and_then(|s| toml::from_str(&s).ok());
        Self {
            file,
            now: saved.clone(),
            saved,
        }
    }

    fn save(&mut self) {
        if self.now == self.saved {
            return;
        }
        let Some(text) = self.now.as_ref().and_then(|v| toml::to_string(v).ok()) else {
            return;
        };
        match write(&self.file, &text) {
            Ok(()) => self.saved = self.now.clone(),
            Err(err) => log::warn!("could not write {}: {err}", self.file.display()),
        }
    }
}

fn write(file: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(file, text)
}

/// Does nothing until it is started, so tests never touch the user's files.
#[derive(Default)]
pub struct Memory {
    dir: Option<PathBuf>,
    sizes: Option<Kept<Sizes>>,
    /// Only when ph was started for a project.
    project: Option<Kept<Project>>,
    theme: Option<String>,
    _flag: Option<Flag>,
}

impl Frame {
    /// Start remembering in `dir`, and take up what was remembered. `project` is the project's
    /// folder, if ph was started for one.
    pub fn remember_in(&mut self, dir: PathBuf, project: Option<&Path>) {
        let sizes = Kept::<Sizes>::read(dir.join("panel-sizes.toml"));
        if let Some(s) = &sizes.now {
            self.set_sizes([s.left, s.right, None]);
        }
        let project = project.map(|path| {
            let name = path.to_string_lossy().replace(['/', '\\', ':'], "%");
            let kept = Kept::<Project>::read(dir.join("projects").join(name + ".toml"));
            if let Some(p) = &kept.now {
                self.reopen(&p.panels);
                let [left, right, _] = self.sizes();
                self.set_sizes([left, right, p.bottom_height]);
            }
            kept
        });
        self.memory = Memory {
            dir: Some(dir),
            sizes: Some(sizes),
            project,
            theme: None,
            _flag: Flag::raise(),
        };
    }

    /// Start a project: with nothing remembered about it, the files show and have focus.
    /// False when ph wasn't started for a project.
    pub fn start_project(&mut self) -> bool {
        let Some(project) = &self.memory.project else {
            return false;
        };
        if project.now.is_none() {
            self.toggle("files");
        }
        true
    }

    /// Open the project's files again. True when there were any.
    pub fn reopen_files(&self, editor: &mut Editor) -> bool {
        let Some(project) = self.memory.project.as_ref().and_then(|p| p.now.as_ref()) else {
            return false;
        };
        let mut current = None;
        for (i, file) in project.files.iter().enumerate() {
            if !file.path.is_file() {
                continue;
            }
            let Ok(id) = editor.open(&file.path, Action::Load) else {
                continue;
            };
            let view = editor.tree.focus;
            let doc = doc_mut!(editor, &id);
            let at = Position::new(file.line, file.column);
            let at = pos_at_coords(doc.text().slice(..), at, true);
            doc.set_selection(view, Selection::point(at));
            if i == project.current || current.is_none() {
                current = Some(id);
            }
        }
        let Some(id) = current else { return false };
        editor.switch(id, Action::Replace);
        let (view, doc) = current!(editor);
        align_view(doc, view, Align::Center);
        true
    }

    /// Note how things are now. Nothing is written yet.
    pub(super) fn note(&mut self, editor: &Editor) {
        let Some(dir) = &self.memory.dir else { return };
        // A theme that is only being looked at isn't the user's choice yet.
        if editor.last_theme.is_none() {
            let name = editor.theme.name();
            if self.memory.theme.as_deref() != Some(name) {
                // The first one seen is the one ph started with.
                if self.memory.theme.is_some() {
                    if let Err(err) = write(&dir.join("last-theme"), name) {
                        log::warn!("could not remember the theme: {err}");
                    }
                }
                self.memory.theme = Some(name.into());
            }
        }
        let [left, right, bottom_height] = self.sizes();
        let sizes = Sizes { left, right };
        let panels = self.open_ids();
        if let Some(kept) = &mut self.memory.sizes {
            kept.now = Some(sizes);
        }
        let Some(kept) = &mut self.memory.project else {
            return;
        };
        let focused = editor
            .tree
            .try_get(editor.tree.focus)
            .map(|v| (v.id, v.doc));
        let mut now = Project {
            panels,
            bottom_height,
            ..Default::default()
        };
        for doc in editor.documents() {
            let Some(path) = doc.path().filter(|p| !super::git::is_message(p)) else {
                continue;
            };
            let selection = focused
                .and_then(|(view, _)| doc.selections().get(&view))
                .or_else(|| doc.selections().values().next());
            let text = doc.text().slice(..);
            let at = selection.map_or(Position::default(), |s| {
                coords_at_pos(text, s.primary().cursor(text))
            });
            if focused.is_some_and(|(_, id)| id == doc.id()) {
                now.current = now.files.len();
            }
            now.files.push(File {
                path: path.to_path_buf(),
                line: at.row,
                column: at.col,
            });
        }
        kept.now = Some(now);
    }

    /// Write what changed.
    pub(super) fn save(&mut self) {
        if let Some(kept) = &mut self.memory.sizes {
            kept.save();
        }
        if let Some(kept) = &mut self.memory.project {
            kept.save();
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.save();
    }
}

/// The theme used last. The first time, the one the old ph used last, else our own.
pub fn last_theme(loader: &Loader) -> Option<Theme> {
    let old = helix_loader::cache_dir()
        .with_file_name("helix")
        .join("last-theme");
    [helix_loader::data_dir().join("last-theme"), old]
        .iter()
        .filter_map(|file| fs::read_to_string(file).ok())
        .chain([look::OURS.to_string()])
        .find_map(|name| look::load(loader, name.trim()))
}

/// Hammerspoon only sends Cmd+[ and Cmd+] to a ph that has this file, so there is one for as long
/// as ph runs.
struct Flag(PathBuf);

impl Flag {
    fn raise() -> Option<Self> {
        let session = std::env::var("ZELLIJ_SESSION_NAME").ok()?;
        let pane = std::env::var("ZELLIJ_PANE_ID").ok()?;
        let file = helix_loader::cache_dir()
            .with_file_name("helix-ide")
            .join("panel-focus")
            .join(format!("{session}.terminal_{pane}"));
        write(&file, "").ok()?;
        Some(Self(file))
    }
}

impl Drop for Flag {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `note` does, without an editor.
    fn noted(f: &mut Frame) {
        let [left, right, bottom_height] = f.sizes();
        let sizes = Sizes { left, right };
        let project = Project {
            panels: f.open_ids(),
            bottom_height,
            ..Default::default()
        };
        f.memory.sizes.as_mut().unwrap().now = Some(sizes);
        if let Some(kept) = &mut f.memory.project {
            kept.now = Some(project);
        }
    }

    #[test]
    fn panels_and_sizes_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let here = Path::new("/some/project");
        let open = |project: Option<&Path>| {
            let mut f = Frame::default();
            f.remember_in(dir.path().into(), project);
            f
        };
        let mut f = open(Some(here));
        f.reopen(&["files".into(), "terminal".into()]);
        f.set_sizes([Some(31), Some(52), Some(13)]);
        noted(&mut f);
        drop(f);

        let f = open(Some(here));
        assert_eq!(f.sizes(), [Some(31), Some(52), Some(13)]);
        assert_eq!(f.open_ids(), ["files", "terminal"]);
        // Another project has the same widths, its own panels and no height yet; a single file
        // has no panels.
        for project in [Some(Path::new("/another")), None] {
            let f = open(project);
            assert_eq!(f.sizes(), [Some(31), Some(52), None]);
            assert!(f.open_ids().is_empty());
        }
        // Each project keeps its own.
        let mut f = open(Some(Path::new("/another")));
        f.set_sizes([Some(31), Some(52), Some(20)]);
        noted(&mut f);
        drop(f);
        assert_eq!(open(Some(Path::new("/another"))).sizes()[2], Some(20));
        assert_eq!(open(Some(here)).sizes()[2], Some(13));
    }

    #[test]
    fn files_from_before_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let sizes = dir.path().join("panel-sizes.toml");
        let project = dir.path().join("projects").join("%some%project.toml");
        fs::write(sizes, "left = 30\nright = 50\nbottom = 12\n").unwrap();
        let old = "panels = [\"files\", \"git\"]\ncurrent = 0\n\n\
                   [[files]]\npath = \"/some/project/a\"\nline = 3\ncolumn = 1\n";
        write(&project, old).unwrap();
        let mut f = Frame::default();
        f.remember_in(dir.path().into(), Some(Path::new("/some/project")));
        // The one height all projects shared is let go: the bottom opens as if for the first time.
        assert_eq!(f.sizes(), [Some(30), Some(50), None]);
        assert_eq!(f.open_ids(), ["files", "git"]);
        let kept = f.memory.project.as_ref().unwrap().now.as_ref().unwrap();
        assert_eq!((kept.files.len(), kept.files[0].line), (1, 3));
    }

    #[test]
    fn a_new_project_starts_in_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let start = |project: Option<&Path>| {
            let mut f = Frame::default();
            f.set_screen(helix_view::graphics::Rect::new(0, 0, 170, 48));
            f.remember_in(dir.path().into(), project);
            let started = f.start_project();
            (started, f.open_ids(), f.focused_id())
        };
        let here = Path::new("/some/project");
        assert_eq!(
            start(Some(here)),
            (true, vec!["files".to_string()], Some("files"))
        );
        // A single file is not a project.
        assert_eq!(start(None), (false, Vec::new(), None));

        // What was remembered wins, even if it is nothing.
        let mut f = Frame::default();
        f.remember_in(dir.path().into(), Some(here));
        f.memory.project.as_mut().unwrap().now = Some(Project::default());
        drop(f);
        assert_eq!(start(Some(here)), (true, Vec::new(), None));
    }

    #[test]
    fn a_broken_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("panel-sizes.toml"), "left = nonsense").unwrap();
        let mut f = Frame::default();
        f.remember_in(dir.path().into(), None);
        assert_eq!(f.sizes(), [None; 3]);
    }
}
