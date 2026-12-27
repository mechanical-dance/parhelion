//! The Problems panel, with a real language server behind it (`fake_server.py`, which needs
//! `python3`).

use super::*;

/// One kind of file for each way the fake server can behave.
fn servers() -> helix_core::syntax::Loader {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/test/ide/fake_server.py");
    let script = script.display().to_string();
    let mut toml = String::new();
    for (name, how) in [
        ("fake", ""),
        ("quiet", "quiet"),
        ("pull", "pull"),
        ("ws", "workspace"),
        ("held", "held"),
        ("stuck", "stuck"),
        ("crash", "crash"),
    ] {
        toml += &format!(
            r#"
            [language-server.ph-{name}]
            command = "python3"
            args = [{script:?}, {how:?}]

            [[language]]
            name = "ph{name}"
            scope = "source.ph{name}"
            file-types = ["ph{name}"]
            roots = [".phroot"]
            language-servers = ["ph-{name}"]
            "#
        );
    }
    // As for Python: a type checker first, and a linter with the fixes second.
    toml += r#"
        [[language]]
        name = "phpair"
        scope = "source.phpair"
        file-types = ["phpair"]
        language-servers = ["ph-quiet", "ph-fake"]
        "#;
    test_syntax_loader(Some(toml))
}

impl Ph {
    async fn with_servers(app: AppBuilder, w: u16, h: u16) -> Self {
        let lsp = LspConfig {
            enable: true,
            ..Default::default()
        };
        Self::start(app.with_lang_loader(servers()), lsp, w, h).await
    }

    /// The text of the row that is marked as selected.
    fn picked(&mut self) -> String {
        let screen = self.screen();
        let row = screen.iter().find(|row| row.starts_with('▎'));
        row.expect("a selected row").trim_end().to_string()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn problems_are_found_fixed_and_silenced() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (one, two) = (dir.path().join("one.phpair"), dir.path().join("two.phfake"));
    fs::write(&one, "fine\n  bad one\nmeh two\nbad three\n")?;
    fs::write(&two, "meh\n")?;
    let app = AppBuilder::new().with_file(one, None);
    let mut ph = Ph::with_servers(app, 120, 40).await;
    ph.keys(&format!(":open {}<ret>", two.display())).await;
    ph.keys(":buffer-previous<ret>").await;

    // Counted in the status bar, which gives up its parts as room runs out.
    ph.see("●2 ●2").await;
    ph.size(32, 20).await;
    let row = ph.row("NOR");
    assert!(row.contains("1:1") && !row.contains("utf-8"), "{row:?}");
    ph.size(120, 40).await;

    // Listed by file and type.
    ph.keys("zM<F4>").await;
    let order = [
        "one.phpair  2 errors, 1 warning",
        "Errors 2",
        "● 2:3",
        "● 4:1",
        "Warnings 1",
        "● 3:1",
        "two.phfake  1 warning",
    ];
    let rows: Vec<_> = order.iter().map(|t| ph.find(t).1).collect();
    assert!(rows.windows(2).all(|w| w[0] < w[1]), "{rows:?}");
    assert!(ph.row("● 2:3").contains("this is bad"));
    ph.keys("jj<tab>").await;
    assert!(ph.picked().contains("▸ Errors 2") && !ph.shows("● 2:3"));

    // Enter goes there, and opens the fold the problem is in.
    assert!(ph.shows("fine ⋯"));
    ph.keys("<tab>j<ret>").await;
    assert_eq!((ph.focused(), ph.place()), (None, (2, 3)));
    assert!(!ph.shows("fine ⋯"));

    // Fix one, and silence another.
    ph.keys("<F4>gjja").await;
    assert_eq!(ph.focused(), None);
    ph.see("Say good instead").await;
    ph.keys("<ret>").await;
    ph.until("the fix", |ph| ph.text().contains("  good one"))
        .await;
    ph.see("●1 ●2").await;
    ph.keys("<F4>gjji").await;
    ph.until("the comment", |ph| ph.text().contains("bad three # noqa"))
        .await;
    ph.gone("●1 ●2").await;

    // Fix a whole file from another one: every server is asked, not only the first.
    ph.keys("u").await;
    ph.see("●1 ●2").await;
    ph.keys("i").await;
    ph.click_on(LEFT, "● 1:1").await;
    assert_eq!(ph.name(), "two.phfake");
    assert_eq!(ph.editor().mode(), Mode::Normal, "typing has ended");
    ph.keys("<F4>gf").await;
    assert_eq!(ph.name(), "one.phpair");
    ph.until("the fixes", |ph| ph.text().contains("good three"))
        .await;
    Ok(())
}

/// A project to scan, with its first file open. Inside ph's own working tree, as a project is: a
/// server started for a file elsewhere is given the working directory as its root.
struct Project {
    dir: tempfile::TempDir,
    ph: Ph,
}

impl Project {
    /// The files as `name: text`, and one that is ignored.
    async fn new(kind: &str, files: &[(&str, &str)]) -> Self {
        // Not `CARGO_TARGET_TMPDIR`, which can be in another working tree.
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/tmp");
        fs::create_dir_all(&target).unwrap();
        let dir = tempfile::tempdir_in(target.canonicalize().unwrap()).unwrap();
        fs::write(dir.path().join(".phroot"), "").unwrap();
        fs::write(dir.path().join(".gitignore"), "ignored.*\n").unwrap();
        for (name, text) in files.iter().chain(&[("ignored", "bad\n")]) {
            let path = dir.path().join(format!("{name}.{kind}"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        helix_term::ide::set_project(dir.path().into());
        let first = dir.path().join(format!("{}.{kind}", files[0].0));
        let app = AppBuilder::new().with_file(first, None);
        let mut ph = Ph::with_servers(app, 120, 50).await;
        ph.see(&format!("{} ok", kind.replace("ph", "ph-"))).await;
        // Room for the whole list.
        ph.keys("<F4>").await;
        ph.keys(&"<C-S-up>".repeat(10)).await;
        Self { dir, ph }
    }

    /// What the server wrote down about one file.
    fn log(&self, about: &str) -> Vec<String> {
        let log = fs::read_to_string(self.dir.path().join(".fake-log")).unwrap_or_default();
        log.lines()
            .filter(|l| l.ends_with(about))
            .map(|l| l.split(' ').next().unwrap().to_string())
            .collect()
    }

    /// Wait until the server has written this down about a file, and nothing else.
    async fn logged(&mut self, about: &str, what: &[&str]) {
        let start = Instant::now();
        while self.log(about) != what {
            let log = self.log(about);
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{about}: {log:?}, not {what:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.ph.keys("<F12>").await;
        }
    }
}

/// The only test that may call `Project::new`: which folder is scanned is set for the whole
/// process.
#[test]
fn a_project_scan_shares_files_with_the_editor() -> anyhow::Result<()> {
    alone(scanned_opened_and_fixed());
    alone(edited_during_a_scan())?;
    // Servers that answer for the whole project, that never do, that only publish what is open,
    // and that die of it.
    for (kind, says) in [
        ("phws", "1 in project"),
        ("phheld", "2 in project"),
        ("phfake", "1 in project, ph-fake not asked"),
        ("phcrash", "in project, some unanswered"),
    ] {
        alone(async {
            let mut project = Project::new(kind, &[("a", "bad\n"), ("x", "bad\n")]).await;
            project.ph.keys("p").await;
            project.ph.see(says).await;
            match kind {
                "phws" => assert_eq!(project.log("workspace"), ["workspace"]),
                "phheld" => project.logged("cancel", &["cancel"]).await,
                _ => {}
            }
        });
    }
    Ok(())
}

async fn scanned_opened_and_fixed() {
    let files = [
        ("a", "bad\n"),
        ("sub/b", "é😀 bad\nmeh\n"),
        ("sub/c", "fine\n  bad\n"),
    ];
    let mut project = Project::new("phpull", &files).await;
    project.ph.see("●1").await;
    assert!(project.log("b.phpull").is_empty(), "nothing until asked");
    project.ph.keys("p").await;
    project.ph.see("Problems 4 in project").await;
    assert!(project.ph.shows("c.phpull  1 error") && !project.ph.shows("ignored"));
    assert_eq!(project.log("b.phpull"), ["open", "close"]);
    assert_eq!(project.ph.editor().documents().count(), 1, "no buffers");

    // Opened from the list, it is the editor's. The server counts in UTF-16, the cursor doesn't.
    project.ph.click_on(LEFT, "● 1:4").await;
    assert_eq!(project.ph.name(), "b.phpull");
    assert_eq!(project.ph.place(), (1, 4));
    project.ph.see("●2 ●1").await;
    project.logged("b.phpull", &["open", "close", "open"]).await;

    // A fix in a file that isn't open. Once it is saved the list may be out of date.
    let ph = &mut project.ph;
    ph.keys("<F4>").await;
    ph.see("4 in project").await;
    ph.keys("Gf").await;
    ph.until("the fix", |ph| ph.text().contains("  good")).await;
    assert_eq!(ph.name(), "c.phpull");
    ph.keys(":w<ret>").await;
    ph.see("out of date").await;
    ph.keys("<F4>r").await;
    ph.gone("out of date").await;
    ph.see("3 in project").await;
    ph.keys("p").await;
    assert!(ph.shows("Problems 3 ") && !ph.shows("in project"));
}

/// While a scan is stuck the editor goes on, and can have a file the scan has open.
async fn edited_during_a_scan() -> anyhow::Result<()> {
    let files = [("a", "one\n"), ("b", "two\n"), ("c", "three\n")];
    let mut project = Project::new("phstuck", &files).await;
    let b = project.dir.path().join("b.phstuck");
    project.ph.keys("p").await;
    project.ph.see("project, scanning 0%").await;
    project.logged("c.phstuck", &["open"]).await;
    let open = format!("<esc>:open {}<ret>ix<esc>:w<ret>", b.display());
    project.ph.keys(&open).await;
    assert_eq!(fs::read_to_string(&b)?, "xtwo\n");
    project
        .logged("b.phstuck", &["open", "close", "open"])
        .await;
    // Given up, only what the scan had is closed.
    project.ph.keys("<F4>p").await;
    assert!(!project.ph.shows("scanning"));
    project.logged("c.phstuck", &["open", "close"]).await;
    assert_eq!(project.log("b.phstuck").len(), 3);
    Ok(())
}
