//! The Problems panel and the status bar, with a real language server behind them
//! (`fake_server.py`, which needs `python3`).

use std::{path::Path, path::PathBuf, process::Command, time::Instant};

use helix_view::editor::LspConfig;
use tempfile::TempDir;

use super::*;

/// A project of two files that have problems, and ph with the first one open.
struct Project {
    dir: TempDir,
    ph: Ph,
}

const ONE: &str = "fine\n  bad one\nmeh two\nbad three\n";
const TWO: &str = "meh\n";

fn server() -> helix_core::syntax::Loader {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/test/ide/fake_server.py");
    test_syntax_loader(Some(format!(
        r#"
        [language-server.ph-fake]
        command = "python3"
        args = [{0:?}]

        [[language]]
        name = "phfake"
        scope = "source.phfake"
        file-types = ["phfake"]
        language-servers = ["ph-fake"]

        [language-server.ph-quiet]
        command = "python3"
        args = [{0:?}, "quiet"]

        [[language]]
        name = "phpair"
        scope = "source.phpair"
        file-types = ["phpair"]
        language-servers = ["ph-quiet", "ph-fake"]

        [language-server.ph-slow]
        command = "python3"
        args = [{0:?}, "slow"]

        [[language]]
        name = "phslow"
        scope = "source.phslow"
        file-types = ["phslow"]
        language-servers = ["ph-slow"]

        [language-server.ph-pull]
        command = "python3"
        args = [{0:?}, "pull"]

        [[language]]
        name = "phpull"
        scope = "source.phpull"
        file-types = ["phpull"]
        roots = [".phroot"]
        language-servers = ["ph-pull"]

        [language-server.ph-ws]
        command = "python3"
        args = [{0:?}, "workspace"]

        [[language]]
        name = "phws"
        scope = "source.phws"
        file-types = ["phws"]
        roots = [".phroot"]
        language-servers = ["ph-ws"]

        [language-server.ph-held]
        command = "python3"
        args = [{0:?}, "held"]

        [[language]]
        name = "phheld"
        scope = "source.phheld"
        file-types = ["phheld"]
        roots = [".phroot"]
        language-servers = ["ph-held"]

        [language-server.ph-stuck]
        command = "python3"
        args = [{0:?}, "stuck"]

        [[language]]
        name = "phstuck"
        scope = "source.phstuck"
        file-types = ["phstuck"]
        roots = [".phroot"]
        language-servers = ["ph-stuck"]

        [language-server.ph-crash]
        command = "python3"
        args = [{0:?}, "crash"]

        [[language]]
        name = "phcrash"
        scope = "source.phcrash"
        file-types = ["phcrash"]
        roots = [".phroot"]
        language-servers = ["ph-crash"]

        [language-server.ph-dead]
        command = "python3"
        args = [{0:?}, "dead"]

        [[language]]
        name = "phdead"
        scope = "source.phdead"
        file-types = ["phdead"]
        language-servers = ["ph-dead"]

        [language-server.ph-push]
        command = "python3"
        args = [{0:?}]

        [[language]]
        name = "phpush"
        scope = "source.phpush"
        file-types = ["phpush"]
        roots = [".phroot"]
        language-servers = ["ph-push"]
        "#,
        script.display().to_string()
    )))
}

/// ph's own status line and, unlike other tests, language servers.
fn config(statusline: &str) -> Config {
    let settings = helix_term::ide::config::over(
        helix_term::ide::config::settings(),
        toml::from_str(statusline).unwrap(),
    );
    let ours: helix_view::editor::Config = settings.try_into().unwrap();
    let mut config = test_config();
    config.editor.statusline = ours.statusline;
    config.editor.lsp = LspConfig {
        enable: true,
        ..Default::default()
    };
    config.editor.idle_timeout = Duration::from_millis(30);
    config
}

impl Ph {
    async fn with(app: AppBuilder, config: Config, w: u16, h: u16) -> Self {
        let (send, events) = tokio::sync::mpsc::unbounded_channel();
        let app = app.with_config(config).with_lang_loader(server());
        let mut ph = Self {
            app: app.build().unwrap(),
            send,
            events: UnboundedReceiverStream::new(events),
            project: tempfile::tempdir().unwrap(),
        };
        let root = ph.project.path().canonicalize().unwrap();
        ph.frame().set_root(&root);
        ph.size(w, h).await;
        ph
    }

    /// Wait for what a server or git has to say.
    async fn until(&mut self, what: &str, done: impl Fn(&mut Self) -> bool) {
        let from = Instant::now();
        while !done(self) {
            assert!(
                from.elapsed() < Duration::from_secs(15),
                "no {what}:\n{}",
                self.screen().join("\n")
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
            self.keys("<F12>").await;
        }
    }

    async fn see(&mut self, text: &str) {
        self.until(text, |ph| ph.shows(text)).await;
    }

    async fn gone(&mut self, text: &str) {
        self.until(&format!("end of {text}"), |ph| !ph.shows(text))
            .await;
    }

    /// Where the cursor is: file, line, column, counted from one.
    fn place(&self) -> (String, usize, usize) {
        let (view, doc) = helix_view::current_ref!(self.app.editor);
        let text = doc.text().slice(..);
        let at = doc.selection(view.id).primary().cursor(text);
        let line = text.char_to_line(at);
        let name = doc.path().unwrap().file_name().unwrap();
        (
            name.to_string_lossy().into_owned(),
            line + 1,
            at - text.line_to_char(line) + 1,
        )
    }

    /// The text of the row that is marked as selected.
    fn picked(&mut self) -> String {
        let screen = self.screen();
        let row = screen.iter().find(|row| row.starts_with('▎'));
        row.expect("a selected row").trim_end().to_string()
    }

    /// Whether a file's title is on the screen, open or folded. The name ends its path.
    fn title(&mut self, mark: char, name: &str) -> bool {
        let screen = self.screen();
        screen
            .iter()
            .any(|row| row.contains(mark) && row.contains(&format!("{name}  ")))
    }

    fn row(&mut self, text: &str) -> String {
        let y = self.find(text).1 as usize;
        self.screen()[y].clone()
    }
}

async fn project(w: u16, h: u16) -> Project {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str| -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    let one = file("one.phfake", ONE);
    let two = file("two.phfake", TWO);
    let app = AppBuilder::new().with_file(one, None);
    let mut ph = Ph::with(app, config(""), w, h).await;
    ph.keys(&format!(":open {}<ret>", two.display())).await;
    ph.keys(":buffer-previous<ret>").await;
    ph.see("●2 ●2").await;
    Project { dir, ph }
}

#[tokio::test(flavor = "multi_thread")]
async fn problems_are_listed_by_file_and_type() -> anyhow::Result<()> {
    // Short, so that the panel shows fewer rows than there are.
    let Project { mut ph, .. } = project(120, 18).await;
    ph.keys("<F4>").await;
    assert!(ph.shows("F4 Problems 4"), "{}", ph.screen().join("\n"));
    let order = [
        "one.phfake  2 errors, 1 warning",
        "Errors 2",
        "● 2:3",
        "● 4:1",
        "Warnings 1",
        "● 3:1",
    ];
    let rows: Vec<_> = order.iter().map(|t| ph.find(t).1).collect();
    assert!(rows.windows(2).all(|w| w[0] < w[1]), "{rows:?}");
    assert!(ph.row("● 2:3").contains("this is bad"));
    assert!(ph.row("● 2:3").trim_end().ends_with("fake"));
    assert!(ph.shows("enter go there  a fix  f fix file  i ignore"));
    // The list is taller than the panel, so the second file is further down.
    ph.keys("G").await;
    assert!(ph.picked().contains("● 1:1"), "{}", ph.picked());
    assert!(ph.shows("two.phfake  1 warning"));
    ph.keys("g").await;
    assert!(ph.picked().contains("one.phfake"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_move_fold_and_jump() -> anyhow::Result<()> {
    // Short, so that the panel shows fewer rows than there are.
    let Project { mut ph, .. } = project(120, 18).await;
    ph.keys("<F4>").await;
    for (keys, row) in [
        ("j", "Errors"),
        ("jj", "4:1"),
        ("k", "2:3"),
        ("<down><down>", "Warnings"),
        ("<up>", "4:1"),
        ("<pagedown>", "1:1"),
        ("<pageup>", "Errors"),
        ("jj", "4:1"),
        ("<end>", "1:1"),
        ("<home>", "one.phfake"),
    ] {
        ph.keys(keys).await;
        assert!(ph.picked().contains(row), "{keys}: {}", ph.picked());
    }

    // Tab folds the type the row is in, and the file.
    ph.keys("jj<tab>").await;
    assert!(ph.picked().contains("▸ Errors 2"), "{}", ph.picked());
    assert!(!ph.shows("● 2:3"));
    ph.keys("<tab>").await;
    assert!(ph.shows("● 2:3"));
    ph.keys("g<tab>").await;
    assert!(ph.picked().starts_with("▎▸") && ph.picked().contains("one.phfake  "));
    assert!(!ph.shows("Errors") && ph.shows("two.phfake"));
    ph.keys("<tab>").await;
    // Shift+Tab folds every file, and then everything opens again.
    ph.keys("<S-tab>").await;
    assert!(ph.title('▸', "one.phfake") && ph.title('▸', "two.phfake"));
    ph.keys("<S-tab>").await;
    assert!(ph.title('▾', "one.phfake") && ph.shows("● 2:3"));

    // Enter on a title folds it; on a problem it goes there.
    ph.keys("gj<ret>").await;
    assert!(ph.picked().contains("▸ Errors"));
    ph.keys("<ret>j<ret>").await;
    assert_eq!(ph.focused(), None);
    assert_eq!(ph.place(), ("one.phfake".into(), 2, 3));
    ph.keys("<F4>G<ret>").await;
    assert_eq!(ph.place(), ("two.phfake".into(), 1, 1));
    // The jump can be taken back.
    ph.keys("<C-o>").await;
    assert_eq!(ph.place().0, "one.phfake");
    ph.keys("<F4><esc>").await;
    assert_eq!(ph.focused(), None);
    assert!(ph.shows("F4 Problems"), "it stays open");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fixes_the_problem_f_the_file_and_i_ignores_it() -> anyhow::Result<()> {
    let Project { mut ph, dir } = project(120, 40).await;
    // Fix: the server's actions, at the problem.
    ph.keys("<F4>jj").await;
    ph.keys("a").await;
    assert_eq!(ph.focused(), None);
    ph.see("Say good instead").await;
    ph.keys("<ret>").await;
    ph.until("the fix", |ph| ph.text().contains("  good one"))
        .await;
    ph.see("●1 ●2").await;

    // Ignore: only the action that silences it, so it is done at once.
    ph.keys("<F4>").await;
    ph.keys("gjji").await;
    ph.until("the comment", |ph| ph.text().contains("bad three # noqa"))
        .await;
    ph.gone("●1 ●2").await;
    assert!(!ph.shows("Say good instead"));

    // Fix file: from the other file, which it then shows.
    ph.keys("u").await;
    ph.see("●1 ●2").await;
    ph.keys("<F4>Gf").await;
    assert_eq!(ph.place().0, "two.phfake");
    ph.keys("<F4>gf").await;
    assert_eq!(ph.place().0, "one.phfake");
    ph.until("the fixes", |ph| ph.text().contains("good three"))
        .await;
    drop(dir);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_commands_work_without_the_panel() -> anyhow::Result<()> {
    let Project { mut ph, .. } = project(120, 40).await;
    ph.keys("2ggll:ignore-diagnostic<ret>").await;
    ph.until("the comment", |ph| ph.text().contains("bad one # noqa"))
        .await;
    ph.keys("gg:ignore-diagnostic<ret>").await;
    ph.see("No ignore action offered here").await;
    ph.keys(":fix-all<ret>").await;
    ph.until("the fix", |ph| ph.text().contains("good three"))
        .await;
    Ok(())
}

/// For Python the user has a type checker first and a linter with the fixes second.
#[tokio::test(flavor = "multi_thread")]
async fn fix_all_asks_every_server() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("one.phpair");
    std::fs::write(&file, ONE)?;
    let app = AppBuilder::new().with_file(file, None);
    let mut ph = Ph::with(app, config(""), 100, 30).await;
    ph.see("●2 ●1").await;
    ph.keys("<F4>f").await;
    ph.until("the fixes", |ph| {
        ph.text().contains("good one") && ph.text().contains("good three")
    })
    .await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mouse_jumps_folds_and_has_a_menu() -> anyhow::Result<()> {
    let Project { mut ph, .. } = project(120, 40).await;
    ph.keys("<F4>").await;
    // Room for the whole list.
    for _ in 0..6 {
        ph.keys("<C-S-up>").await;
    }
    ph.keys("<esc>").await;

    let (x, y) = ph.find("● 4:1");
    ph.click(LEFT, x + 8, y).await;
    assert_eq!(ph.focused(), None, "one click goes there");
    assert_eq!(ph.place(), ("one.phfake".into(), 4, 1));

    let (x, y) = ph.find("▾ Errors");
    ph.click(LEFT, x + 2, y).await;
    assert_eq!(ph.focused(), Some("problems"));
    assert!(!ph.shows("● 2:3"));
    ph.click(LEFT, x + 2, y).await;
    assert!(ph.shows("● 2:3"));

    // While typing, a click goes there and typing ends.
    ph.keys("<esc>i").await;
    let (x, y) = ph.find("● 1:1");
    ph.click(LEFT, x, y).await;
    assert_eq!(ph.editor().mode(), Mode::Normal);
    assert_eq!(ph.place().0, "two.phfake");

    // The wheel moves through the list.
    let below = ph.side(Side::Bottom).bottom() - 1;
    ph.click(LEFT, x, below).await;
    ph.keys("<F4>").await;
    ph.keys("<F4>g").await;
    let y = ph.side(Side::Bottom).y + 2;
    ph.mouse(Kind::ScrollDown, 10, y).await;
    assert!(ph.picked().contains("4:1"), "{}", ph.picked());
    ph.mouse(Kind::ScrollUp, 10, y).await;
    assert!(ph.picked().contains("one.phfake"));

    // Right-click selects and offers what the keys do.
    let (x, y) = ph.find("● 2:3");
    ph.click(RIGHT, x, y).await;
    for label in ["Go there", "Fix all in this file", "Ignore this rule"] {
        assert!(ph.shows(label), "{label}");
    }
    assert!(ph.picked().contains("2:3"));
    let (mx, my) = ph.find("Go there");
    ph.click(LEFT, mx, my).await;
    assert_eq!(ph.focused(), None);
    assert_eq!(ph.place(), ("one.phfake".into(), 2, 3));

    // O is the same from the keyboard, and Fold keeps the panel.
    ph.keys("<F4>gO").await;
    assert!(ph.shows("Fold or unfold all") && !ph.shows("Go there"));
    let (mx, my) = ph.find("Fold  ");
    ph.click(LEFT, mx, my).await;
    assert!(ph.title('▸', "one.phfake"), "{}", ph.screen().join("\n"));
    assert_eq!(ph.focused(), Some("problems"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_status_bar_is_the_prototypes() -> anyhow::Result<()> {
    let Project { mut ph, .. } = project(120, 40).await;
    ph.keys("2ggll").await;
    let row = ph.row("NOR");
    assert!(row.starts_with(" NOR  "), "{row:?}");
    assert!(row.contains("●2 ●2  ph-fake ok"), "{row:?}");
    assert!(row.ends_with("2:3  40%  phfake  utf-8 "), "{row:?}");
    // Parts drop out as room runs out: the server first, then all but the place.
    ph.size(48, 20).await;
    let row = ph.row("NOR");
    assert!(!row.contains("ph-fake") && row.contains("utf-8"), "{row:?}");
    ph.size(32, 20).await;
    let row = ph.row("NOR");
    assert!(!row.contains("utf-8") && row.contains("2:3"), "{row:?}");
    ph.size(12, 20).await;
    assert!(ph.shows("NOR"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_status_bar_counts_several_selections() -> anyhow::Result<()> {
    let Project { mut ph, .. } = project(120, 40).await;
    assert!(!ph.row("NOR").contains("sel"));
    ph.keys("%<A-s>").await;
    let row = ph.row("NOR");
    assert!(row.contains("ph-fake ok"), "{row:?}");
    assert!(row.contains(" 1/4 sels  1:4  "), "{row:?}");
    // The server goes first, then the count, then all but the place.
    ph.size(50, 20).await;
    let row = ph.row("NOR");
    assert!(
        !row.contains("ph-fake") && row.contains("1/4 sels  1:4  "),
        "{row:?}"
    );
    ph.size(42, 20).await;
    let row = ph.row("NOR");
    assert!(!row.contains("sels") && row.contains("utf-8"), "{row:?}");
    ph.size(120, 40).await;
    ph.keys(",").await;
    assert!(!ph.row("NOR").contains("sel"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_starts_slowly_and_repeats_itself() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("one.phslow");
    std::fs::write(&file, ONE)?;
    let app = AppBuilder::new().with_file(file, None);
    let mut ph = Ph::with(app, config(""), 100, 40).await;
    ph.see("ph-slow starting").await;
    ph.see("ph-slow ok").await;
    ph.see("●4 ●2").await;
    // The same problem twice in one place doesn't hold the selection.
    ph.keys("<F4>gjj").await;
    assert!(ph.picked().contains("2:3"), "{}", ph.picked());
    ph.keys("j").await;
    assert!(ph.picked().contains("2:3"), "{}", ph.picked());
    ph.keys("j").await;
    assert!(ph.picked().contains("4:1"), "{}", ph.picked());
    ph.keys("kk").await;
    assert!(ph.picked().contains("2:3"), "{}", ph.picked());
    ph.keys("k").await;
    assert!(ph.picked().contains("Errors"), "{}", ph.picked());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_users_own_parts_still_work() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("one.phfake");
    std::fs::write(&file, ONE)?;
    let parts = r#"
    [statusline]
    left = ["mode", "file-base-name", "problems", "language-server"]
    right = ["position"]
    "#;
    let app = AppBuilder::new().with_file(file, None);
    let mut ph = Ph::with(app, config(parts), 100, 30).await;
    ph.see("●2 ●1").await;
    let row = ph.row("NOR");
    assert!(row.contains("one.phfake  ●2 ●1 ph-fake ok"), "{row:?}");
    Ok(())
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(done.status.success(), "git {args:?}: {done:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn git_is_read_and_followed() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (remote, work) = (dir.path().join("remote"), dir.path().join("work"));
    std::fs::create_dir_all(&work)?;
    git(dir.path(), &["init", "--bare", "-b", "trunk", "remote"]);
    git(&work, &["init", "-b", "trunk"]);
    std::fs::write(work.join("a.txt"), "a\n")?;
    git(&work, &["add", "."]);
    git(&work, &["commit", "-m", "a"]);
    git(
        &work,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&work, &["push", "-u", "origin", "trunk"]);

    let app = AppBuilder::new().with_file(work.join("a.txt"), None);
    let mut ph = Ph::with(app, config(""), 100, 30).await;
    ph.see("trunk").await;

    // Saved here.
    ph.keys("ix<esc>:w<ret>").await;
    ph.see("trunk ~1").await;
    // Committed elsewhere, then pushed.
    git(&work, &["commit", "-am", "b"]);
    ph.see("trunk ↑1").await;
    git(&work, &["push"]);
    ph.gone("↑1").await;
    // Another branch, checked out elsewhere.
    git(&work, &["checkout", "-b", "side"]);
    ph.see("side").await;
    Ok(())
}

/// A project to scan: the files it is given, one that is ignored and one that is hidden, and ph
/// with the first file open.
async fn folder(files: &[(&str, &str)]) -> Project {
    // Inside ph's own working tree, as a project is: a server started for a file elsewhere is
    // given the working directory as its root.
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let extension = files[0].0.rsplit('.').next().unwrap();
    let ignored = format!("ignored.{extension}");
    let hidden = format!(".hidden.{extension}");
    let extra = [
        (".phroot", ""),
        (".gitignore", "ignored.*\n"),
        (&ignored, "bad\n"),
        (&hidden, "bad\n"),
    ];
    for (name, text) in files.iter().copied().chain(extra) {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    helix_term::ide::set_project(dir.path().into());
    let app = AppBuilder::new().with_file(dir.path().join(files[0].0), None);
    let ph = Ph::with(app, config(""), 120, 40).await;
    Project { dir, ph }
}

impl Project {
    /// What the server wrote down about one file.
    fn log(&self, about: &str) -> Vec<String> {
        let log = std::fs::read_to_string(self.dir.path().join(".fake-log")).unwrap_or_default();
        log.lines()
            .filter(|l| l.ends_with(about))
            .map(|l| l.split(' ').next().unwrap().to_string())
            .collect()
    }

    /// Whether a file has been opened and never closed. Helix may open one twice while its server
    /// starts.
    fn kept(&self, about: &str) -> bool {
        let log = self.log(about);
        !log.is_empty() && log.iter().all(|l| l == "open")
    }

    /// Wait until the server has written this down about a file, and nothing else.
    async fn logged(&mut self, about: &str, what: &[&str]) {
        let from = Instant::now();
        while self.log(about) != what {
            assert!(
                from.elapsed() < Duration::from_secs(15),
                "{about}: {:?}, not {what:?}",
                self.log(about)
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
            self.ph.keys("<F12>").await;
        }
    }

    /// Room for the whole list.
    async fn tall(&mut self) {
        self.ph.keys("<F4>").await;
        for _ in 0..10 {
            self.ph.keys("<C-S-up>").await;
        }
    }
}

const PULLED: [(&str, &str); 3] = [
    ("a.phpull", "bad\n"),
    ("sub/b.phpull", "é😀 bad\nmeh\n"),
    ("sub/c.phpull", "fine\n  bad\n"),
];

#[tokio::test(flavor = "multi_thread")]
async fn p_scans_the_project_and_goes_back() -> anyhow::Result<()> {
    let mut project = folder(&PULLED).await;
    project.ph.see("●1").await;
    project.tall().await;
    let ph = &mut project.ph;
    assert!(ph.shows("F4 Problems 1 "), "{}", ph.screen().join("\n"));
    assert!(ph.shows("p whole project"));
    assert!(!ph.shows("b.phpull"));
    // Nothing is looked at until asked.
    assert_eq!(project.log("b.phpull"), Vec::<String>::new());

    let ph = &mut project.ph;
    ph.keys("p").await;
    ph.see("Problems 4 in project").await;
    assert!(ph.shows("p open files  r rescan"));
    assert!(ph.title('▾', "b.phpull") && ph.title('▾', "c.phpull"));
    assert!(!ph.shows("ignored.phpull") && !ph.shows("hidden.phpull"));
    // The status bar stays with what is open.
    assert!(
        ph.row("NOR").contains("●1  ph-pull ok"),
        "{}",
        ph.row("NOR")
    );
    // Shown and taken back; what the editor has open is left alone.
    assert_eq!(project.log("b.phpull"), ["open", "close"]);
    assert_eq!(project.log("c.phpull"), ["open", "close"]);
    assert!(project.kept("a.phpull"));
    assert_eq!(project.log("ignored.phpull"), Vec::<String>::new());
    assert_eq!(
        project.ph.app.editor.documents().count(),
        1,
        "no buffers for them"
    );

    let ph = &mut project.ph;
    ph.keys("p").await;
    assert!(ph.shows("Problems 1 ") && !ph.shows("in project"));
    assert!(!ph.shows("b.phpull"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn enter_opens_a_file_and_the_keys_act_on_it() -> anyhow::Result<()> {
    let mut project = folder(&PULLED).await;
    project.ph.see("●1").await;
    project.tall().await;
    let ph = &mut project.ph;
    ph.keys("p").await;
    ph.see("4 in project").await;

    // The server counts in UTF-16; the column shown and the cursor count characters.
    let (x, y) = ph.find("● 1:4");
    ph.click(LEFT, x, y).await;
    assert_eq!(ph.focused(), None);
    assert_eq!(ph.place(), ("b.phpull".into(), 1, 4));
    // Now it is open, it counts as open, and it stays listed once.
    ph.see("●2 ●1").await;
    ph.keys("<F4>").await;
    ph.see("4 in project").await;
    // Opening it took it over from the scan.
    assert_eq!(project.log("b.phpull"), ["open", "close", "open"]);

    // Fix, ignore and fix file, each in a file that isn't open.
    let ph = &mut project.ph;
    ph.keys("G").await;
    assert!(ph.picked().contains("● 2:3"), "{}", ph.picked());
    ph.keys("a").await;
    ph.see("Say good instead").await;
    ph.keys("<ret>").await;
    ph.until("the fix", |ph| ph.text().contains("  good")).await;
    assert_eq!(ph.place().0, "c.phpull");
    ph.keys("u:buffer-close!<ret>").await;

    ph.keys("<F4>Gi").await;
    ph.until("the comment", |ph| ph.text().contains("bad # noqa"))
        .await;
    assert_eq!(ph.place().0, "c.phpull");
    ph.keys("u:buffer-close!<ret>").await;

    ph.keys("<F4>Gf").await;
    ph.until("the fixes", |ph| ph.text().contains("  good"))
        .await;
    assert_eq!(ph.place().0, "c.phpull");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_answers_for_the_whole_workspace() -> anyhow::Result<()> {
    let mut project = folder(&[("a.phws", "bad\n"), ("b.phws", "bad\nmeh\n")]).await;
    project.ph.see("ph-ws ok").await;
    project.tall().await;
    let ph = &mut project.ph;
    ph.keys("p").await;
    ph.see("in project").await;
    assert!(ph.title('▾', "b.phws"), "{}", ph.screen().join("\n"));
    assert!(!ph.shows("unanswered"));
    assert_eq!(project.log("workspace"), ["workspace"]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_request_that_is_held_is_cancelled() -> anyhow::Result<()> {
    let mut project = folder(&[("a.phheld", "bad\n"), ("b.phheld", "meh\n")]).await;
    project.ph.see("ph-held ok").await;
    project.tall().await;
    project.ph.keys("p").await;
    project.ph.see("2 in project").await;
    for _ in 0..100 {
        if !project.log("cancel").is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert_eq!(project.log("cancel"), ["cancel"]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_blocks_nothing_and_can_be_given_up() -> anyhow::Result<()> {
    let mut project = folder(&[("a.phstuck", "one\n"), ("b.phstuck", "two\n")]).await;
    project.ph.see("ph-stuck ok").await;
    project.tall().await;
    let ph = &mut project.ph;
    ph.keys("p").await;
    ph.see("project, scanning 0%").await;
    assert!(ph.shows("Scanning the project…"));
    ph.keys("<esc>ityped <esc>").await;
    assert!(ph.text().starts_with("typed one"));
    ph.keys("<F4>p").await;
    assert!(ph.shows("p whole project") && !ph.shows("scanning"));
    for _ in 0..100 {
        if project.log("b.phstuck").len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert_eq!(project.log("b.phstuck"), ["open", "close"]);
    assert!(project.kept("a.phstuck"));
    Ok(())
}

/// The scan has every file open at the server here, and the server never answers.
#[tokio::test(flavor = "multi_thread")]
async fn the_editor_takes_files_over_from_a_scan() -> anyhow::Result<()> {
    let files = [
        ("a.phstuck", "one\n"),
        ("b.phstuck", "two\n"),
        ("c.phstuck", "three\n"),
    ];
    let mut project = folder(&files).await;
    project.ph.see("ph-stuck ok").await;
    project.tall().await;
    let there = |name: &str| project.dir.path().join(name).display().to_string();
    let (b, d) = (there("b.phstuck"), there("d.phstuck"));
    let ph = &mut project.ph;
    ph.keys("p").await;
    ph.see("project, scanning 0%").await;
    project.logged("c.phstuck", &["open"]).await;

    // Opened, changed, saved and closed again, all while the scan goes on.
    let ph = &mut project.ph;
    ph.keys(&format!("<esc>:open {b}<ret>ix<esc>:w<ret>")).await;
    project
        .logged("b.phstuck", &["open", "close", "open"])
        .await;
    // Renamed: closed under the old name, open under the new one.
    project.ph.keys(&format!(":move {d}<ret>")).await;
    project
        .logged("b.phstuck", &["open", "close", "open", "close"])
        .await;
    project.logged("d.phstuck", &["open"]).await;

    // Giving the scan up closes what only the scan had.
    project.ph.keys("<F4>p").await;
    project.logged("c.phstuck", &["open", "close"]).await;
    assert_eq!(project.log("d.phstuck"), ["open"]);
    assert!(project.kept("a.phstuck"));
    assert_eq!(project.log("b.phstuck").len(), 4);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_dies_or_restarts_during_a_scan() -> anyhow::Result<()> {
    let names: Vec<String> = (0..30).map(|i| format!("x{i:02}.phcrash")).collect();
    let mut files = vec![("a.phcrash", "bad\n")];
    files.extend(names.iter().map(|name| (name.as_str(), "bad\n")));
    let mut project = folder(&files).await;
    project.ph.see("ph-crash ok").await;
    project.tall().await;
    let ph = &mut project.ph;
    ph.keys("p").await;
    ph.see("in project, some unanswered").await;
    // The bar doesn't go on saying that it is fine.
    ph.gone("ph-crash ok").await;

    let mut project = folder(&[("a.phstuck", "one\n"), ("b.phstuck", "two\n")]).await;
    project.ph.see("ph-stuck ok").await;
    project.tall().await;
    project.ph.keys("p").await;
    project.logged("b.phstuck", &["open"]).await;
    project.ph.keys("<esc>:lsp-restart<ret>").await;
    // The new server isn't shown what the scan had open.
    project.ph.see("some unanswered").await;
    project.ph.see("ph-stuck ok").await;
    assert_eq!(
        project
            .log("b.phstuck")
            .iter()
            .filter(|l| *l == "open")
            .count(),
        1
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_never_starts_isnt_said_to_be_starting() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("one.phdead");
    std::fs::write(&file, ONE)?;
    let app = AppBuilder::new().with_file(file, None);
    let mut ph = Ph::with(app, config(""), 100, 30).await;
    ph.gone("ph-dead").await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_only_publishes_is_named() -> anyhow::Result<()> {
    let mut project = folder(&[("a.phpush", "bad\n"), ("b.phpush", "bad\n")]).await;
    project.ph.see("●1").await;
    project.tall().await;
    let ph = &mut project.ph;
    ph.keys("p").await;
    ph.see("1 in project, ph-push not asked").await;
    assert!(!ph.shows("b.phpush"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_says_when_it_may_be_out_of_date() -> anyhow::Result<()> {
    let mut project = folder(&[("a.phpull", "one\n"), ("b.phpull", "bad\n")]).await;
    project.ph.see("ph-pull ok").await;
    project.tall().await;
    let ph = &mut project.ph;
    ph.keys("p").await;
    ph.see("1 in project").await;
    assert!(!ph.shows("out of date"));
    ph.keys("<esc>ix<esc>:w<ret>").await;
    ph.see("1 in project, out of date").await;
    ph.keys("<F4>r").await;
    ph.gone("out of date").await;

    // Written by something else, noticed when ph gets the focus back.
    ph.see("1 in project").await;
    std::fs::write(project.dir.path().join("b.phpull"), "bad\nbad\n")?;
    let ph = &mut project.ph;
    ph.send.send(Ok(Event::FocusIn))?;
    ph.see("1 in project, out of date").await;
    ph.keys("r").await;
    ph.see("2 in project").await;
    assert!(!ph.shows("out of date"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_and_the_menu_scan_too() -> anyhow::Result<()> {
    let mut project = folder(&[("a.phpull", "one\n"), ("b.phpull", "bad\n")]).await;
    project.ph.see("ph-pull ok").await;
    let ph = &mut project.ph;
    ph.keys(":scan-project<ret>").await;
    ph.see("1 in project").await;
    assert_eq!(ph.focused(), Some("problems"));
    ph.keys("p").await;
    assert!(ph.shows("No problems in open files"));

    // There is no row, and the menu still offers it.
    let (x, y) = ph.find("No problems in open files");
    ph.click(RIGHT, x, y).await;
    let (x, y) = ph.find("Scan the whole project");
    ph.click(LEFT, x, y).await;
    ph.see("1 in project").await;
    let (x, y) = ph.find("● 1:1");
    ph.click(RIGHT, x, y).await;
    assert!(ph.shows("Open files only") && ph.shows("Scan again"));
    Ok(())
}

/// What is folded in the split with focus, by the number of the first line.
fn folded(ph: &Ph) -> Vec<usize> {
    let (view, doc) = helix_view::current_ref!(ph.app.editor);
    let hidden = doc.hidden(view.id).iter();
    hidden.map(|f| doc.text().char_to_line(f.start)).collect()
}

const FOLDS: &str = "one {\n  bad\n}\ntwo {\n  fine\n  bad\n}\nend\n";

#[tokio::test(flavor = "multi_thread")]
async fn a_jump_to_a_problem_opens_the_fold_it_is_in() -> anyhow::Result<()> {
    let mut project = folder(&[("a.phpull", FOLDS), ("b.phpull", FOLDS)]).await;
    project.ph.see("●2").await;
    project.tall().await;
    let ph = &mut project.ph;
    ph.keys("<esc>zM").await;
    assert_eq!(folded(ph), [1, 4]);
    // By Enter, and by a click.
    ph.keys("<F4>gj").await;
    while !ph.picked().contains("● 6:3") {
        ph.keys("j").await;
    }
    ph.keys("<ret>").await;
    assert_eq!(ph.place(), ("a.phpull".into(), 6, 3));
    assert_eq!(folded(ph), [1], "the other stays folded");
    let (x, y) = ph.find("● 2:3");
    ph.click(LEFT, x, y).await;
    assert_eq!(ph.place(), ("a.phpull".into(), 2, 3));
    assert_eq!(folded(ph), [0usize; 0]);

    // From a scan, in a file that was opened before and has folds, but isn't in sight.
    ph.keys(&format!(
        ":open {}<ret>zM",
        project.dir.path().join("b.phpull").display()
    ))
    .await;
    assert_eq!(folded(ph), [1, 4]);
    ph.keys(":buffer-previous<ret>zM").await;
    assert_eq!(ph.place().0, "a.phpull");
    ph.keys("<F4>p").await;
    ph.see("4 in project").await;
    let rows = ph.screen();
    let rows = rows.iter().enumerate().filter(|(_, r)| r.contains("● 6:3"));
    let last = rows.map(|(y, _)| y).max().unwrap() as u16;
    let (x, _) = ph.find("● 6:3");
    ph.click(LEFT, x, last).await;
    assert_eq!(ph.focused(), None);
    assert_eq!(ph.place(), ("b.phpull".into(), 6, 3));
    assert_eq!(folded(ph), [1]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fix_in_a_fold_opens_it() -> anyhow::Result<()> {
    let mut project = folder(&[("a.phpull", FOLDS)]).await;
    project.ph.see("●2").await;
    let ph = &mut project.ph;
    ph.keys("zM").await;
    // The server changes both lines, which are hidden.
    ph.keys("<F4>gjf").await;
    ph.until("the fixes", |ph| !ph.text().contains("bad")).await;
    assert_eq!(folded(ph), [0usize; 0]);
    assert!(ph
        .text()
        .contains("one {\n  good\n}\ntwo {\n  fine\n  good\n}\nend\n"));
    Ok(())
}
