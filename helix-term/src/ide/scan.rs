//! A scan of the whole project: asks the language servers already running for it about files
//! that aren't open. No server is started, and no file is opened in the editor.
//!
//! Most servers only answer for files they have been told are open, so files are shown to the
//! server a few at a time, asked about and closed again. A server that can answer for the whole
//! workspace at once is asked that too, and whichever is done first counts.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, SystemTime},
};

use futures_util::future::join_all;
use helix_core::{
    diagnostic::DiagnosticProvider,
    syntax::{self, config::LanguageServerFeature as Feature},
    Rope,
};
use helix_lsp::{lsp, util::lsp_pos_to_pos, Client, OffsetEncoding};
use helix_view::Editor;
use parking_lot::{Mutex, MutexGuard};
use tokio::task::JoinHandle;

/// No more of a project than this is looked at.
pub const MAX_FILES: usize = 5000;
/// Larger files are left out: they are rarely written by hand.
const MAX_SIZE: u64 = 1024 * 1024;
/// How many files one server has open at once.
const AT_ONCE: usize = 4;
/// After this many batches in a row without any answer a server isn't asked further.
const MAX_LATE: usize = 2;

/// One thing a server said about a file.
#[derive(Clone)]
pub struct Found {
    pub diagnostic: lsp::Diagnostic,
    pub provider: DiagnosticProvider,
    pub encoding: OffsetEncoding,
    /// The column in characters, where the file's text was at hand to count it.
    pub column: Option<usize>,
}

#[derive(Default)]
pub struct State {
    pub files: BTreeMap<PathBuf, Vec<Found>>,
    /// Questions answered, out of how many. One is about one file for one server.
    pub done: usize,
    pub total: usize,
    pub finished: bool,
    /// Files may have changed since.
    pub stale: bool,
    /// The folder is too big a place to be a project.
    pub refused: bool,
    /// There were more files than [`MAX_FILES`].
    pub capped: bool,
    pub failed: usize,
    /// How many servers could be asked, and the names of those that couldn't.
    pub servers: usize,
    pub unasked: Vec<String>,
    /// Goes up with every change to the above.
    pub change: u64,
    /// When the files looked at had last been written.
    seen: Vec<(PathBuf, Option<SystemTime>)>,
}

pub struct Scan {
    pub root: PathBuf,
    state: Arc<Mutex<State>>,
    task: Option<JoinHandle<()>>,
    /// Ends the search for files, which can't be aborted and which quitting waits for.
    given_up: Arc<AtomicBool>,
}

impl Drop for Scan {
    /// Giving a scan up closes what it had open at the servers.
    fn drop(&mut self) {
        self.given_up.store(true, Ordering::Relaxed);
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

#[cfg(feature = "integration")]
thread_local! {
    static ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Tests share one working directory, so each says which project it means.
#[cfg(feature = "integration")]
pub fn set_project(dir: PathBuf) {
    ROOT.set(Some(dir));
}

/// The project being worked in, as for Helix's own pickers.
fn project() -> PathBuf {
    #[cfg(feature = "integration")]
    if let Some(dir) = ROOT.with_borrow(Clone::clone) {
        return dir;
    }
    helix_loader::find_workspace().0
}

impl Scan {
    pub fn start(editor: &Editor) -> Self {
        let root = helix_stdx::path::canonicalize(project());
        let state = Arc::new(Mutex::new(State::default()));
        let home = helix_stdx::path::home_dir().ok();
        if root.parent().is_none() || home.is_some_and(|h| h == root) {
            let mut s = state.lock();
            (s.refused, s.finished) = (true, true);
            drop(s);
            return Self {
                root,
                state,
                task: None,
                given_up: Default::default(),
            };
        }
        let clients: Vec<Arc<Client>> = editor
            .language_servers
            .iter_clients()
            .filter(|c| c.is_initialized())
            .cloned()
            .collect();
        let loader = editor.syn_loader.load_full();
        let given_up = Arc::new(AtomicBool::new(false));
        let task = tokio::spawn(run(
            root.clone(),
            clients,
            loader,
            state.clone(),
            given_up.clone(),
        ));
        Self {
            root,
            state,
            task: Some(task),
            given_up,
        }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock()
    }

    pub fn mark_stale(&self) {
        let mut s = self.state.lock();
        s.stale = true;
        s.change += 1;
    }

    /// Look, in the background, whether a file was written since it was asked about.
    pub fn check(&self) {
        let state = self.state.clone();
        tokio::task::spawn_blocking(move || {
            let seen = state.lock().seen.clone();
            if seen.iter().any(|(path, then)| written(path) != *then) {
                let mut s = state.lock();
                s.stale = true;
                s.change += 1;
                drop(s);
                helix_event::request_redraw();
            }
        });
    }
}

fn written(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The files one server is to be asked about, each with its language.
struct Job {
    client: Arc<Client>,
    files: Vec<(PathBuf, String)>,
}

#[derive(Default)]
struct Plan {
    jobs: Vec<Job>,
    unasked: BTreeSet<String>,
    seen: Vec<(PathBuf, Option<SystemTime>)>,
    capped: bool,
}

/// The server of this name that was started for the closest folder around the file.
fn server_for<'a>(clients: &'a [Arc<Client>], name: &str, path: &Path) -> Option<&'a Arc<Client>> {
    clients
        .iter()
        .filter(|c| c.name() == name)
        .filter_map(|c| {
            let around = c.folders().into_iter().map(helix_stdx::path::canonicalize);
            let depth = around
                .filter(|f| path.starts_with(f))
                .map(|f| f.components().count())
                .max()?;
            Some((depth, c))
        })
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, c)| c)
}

/// Which files of the project each server takes. Ignored and hidden files are left alone.
fn plan(
    root: &Path,
    clients: &[Arc<Client>],
    loader: &syntax::Loader,
    given_up: &AtomicBool,
) -> Plan {
    let mut plan = Plan::default();
    let walk = ignore::WalkBuilder::new(root)
        .require_git(false)
        .max_filesize(Some(MAX_SIZE))
        .sort_by_file_path(Path::cmp)
        .build();
    for entry in walk.flatten() {
        if given_up.load(Ordering::Relaxed) {
            break;
        }
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        let Some(language) = loader.language_for_filename(path) else {
            continue;
        };
        let config = loader.language(language).config();
        let mut taken = false;
        for server in &config.language_servers {
            if !server.has_feature(Feature::Diagnostics) {
                continue;
            }
            let Some(client) = server_for(clients, &server.name, path) else {
                continue;
            };
            if !server.has_feature(Feature::PullDiagnostics)
                || !client.supports_feature(Feature::PullDiagnostics)
            {
                plan.unasked.insert(server.name.clone());
                continue;
            }
            if plan.seen.len() == MAX_FILES {
                plan.capped = true;
                return plan;
            }
            taken = true;
            let id = config
                .language_server_language_id
                .clone()
                .unwrap_or_else(|| config.language_id.clone());
            let file = (path.to_path_buf(), id);
            match plan.jobs.iter_mut().find(|j| j.client.id() == client.id()) {
                Some(job) => job.files.push(file),
                None => plan.jobs.push(Job {
                    client: client.clone(),
                    files: vec![file],
                }),
            }
        }
        if taken {
            plan.seen.push((path.to_path_buf(), written(path)));
        }
    }
    plan
}

async fn run(
    root: PathBuf,
    clients: Vec<Arc<Client>>,
    loader: Arc<syntax::Loader>,
    state: Arc<Mutex<State>>,
    given_up: Arc<AtomicBool>,
) {
    let search = move || plan(&root, &clients, &loader, &given_up);
    let planned = tokio::task::spawn_blocking(search).await;
    let Ok(plan) = planned else {
        state.lock().finished = true;
        return;
    };
    {
        let mut s = state.lock();
        s.total = plan.jobs.iter().map(|j| j.files.len()).sum();
        s.servers = plan.jobs.len();
        s.unasked = plan.unasked.into_iter().collect();
        s.capped = plan.capped;
        s.seen = plan.seen;
        s.change += 1;
    }
    helix_event::request_redraw();
    join_all(plan.jobs.into_iter().map(|job| ask(job, &state))).await;
    let mut s = state.lock();
    s.finished = true;
    s.change += 1;
    drop(s);
    helix_event::request_redraw();
}

fn identifier(client: &Client) -> Option<Arc<str>> {
    match client.capabilities().diagnostic_provider.as_ref()? {
        lsp::DiagnosticServerCapabilities::Options(options) => options.identifier.clone(),
        lsp::DiagnosticServerCapabilities::RegistrationOptions(options) => {
            options.diagnostic_options.identifier.clone()
        }
    }
}

fn found(client: &Client, items: Vec<lsp::Diagnostic>, text: Option<&Rope>) -> Vec<Found> {
    let provider = DiagnosticProvider::Lsp {
        server_id: client.id(),
        identifier: identifier(client),
    };
    let encoding = client.offset_encoding();
    let column = |at: lsp::Position| {
        let text = text?;
        let pos = lsp_pos_to_pos(text, at, encoding)?;
        Some(pos - text.line_to_char(text.char_to_line(pos)))
    };
    items
        .into_iter()
        .map(|diagnostic| Found {
            column: column(diagnostic.range.start),
            diagnostic,
            provider: provider.clone(),
            encoding,
        })
        .collect()
}

/// Everything one server has to say about its files.
async fn ask(job: Job, state: &Mutex<State>) {
    let Job { client, files } = job;
    let answered = AtomicUsize::new(0);
    // A batch at a time: a server may give up its answers when a file is opened or closed.
    let sweep = async {
        let mut late = 0;
        for batch in files.chunks(AT_ONCE) {
            let answers = ask_batch(client.clone(), batch.to_vec()).await;
            let gone = answers.iter().any(|(_, a)| matches!(a, Answer::Gone));
            let silent = answers.iter().all(|(_, a)| matches!(a, Answer::Late));
            late = if silent { late + 1 } else { 0 };
            let mut s = state.lock();
            for (path, answer) in answers {
                match answer {
                    Answer::Said(found) if !found.is_empty() => {
                        s.files.entry(path).or_default().extend(found);
                    }
                    Answer::Said(_) => {}
                    _ => s.failed += 1,
                }
                answered.fetch_add(1, Ordering::Relaxed);
                s.done += 1;
            }
            // Asking on would take as long again for every batch.
            if gone || late == MAX_LATE {
                let left = files.len() - answered.swap(files.len(), Ordering::Relaxed);
                s.failed += left;
                s.done += left;
                s.change += 1;
                return;
            }
            s.change += 1;
            drop(s);
            helix_event::request_redraw();
        }
    };

    let Some(workspace) = client.workspace_diagnostic() else {
        return sweep.await;
    };
    let mut sweep = std::pin::pin!(sweep);
    let report = tokio::select! {
        answer = workspace => answer,
        () = &mut sweep => return,
    };
    let report = match report {
        Ok(lsp::WorkspaceDiagnosticReportResult::Report(report)) => report.items,
        Ok(lsp::WorkspaceDiagnosticReportResult::Partial(report)) => report.items,
        Err(err) => {
            log::info!("{} did not answer for the workspace: {err}", client.name());
            return sweep.await;
        }
    };
    // It answered for everything, so what the sweep has so far is not needed.
    let ours: HashSet<&PathBuf> = files.iter().map(|(path, _)| path).collect();
    let mut all = Vec::new();
    for document in report {
        let lsp::WorkspaceDocumentDiagnosticReport::Full(full) = document else {
            continue;
        };
        let Ok(path) = full.uri.to_file_path() else {
            continue;
        };
        let items = full.full_document_diagnostic_report.items;
        if ours.contains(&path) && !items.is_empty() {
            let text = tokio::fs::read_to_string(&path).await.ok();
            let text = text.map(|t| Rope::from(t.as_str()));
            all.push((path, found(&client, items, text.as_ref())));
        }
    }
    let mut s = state.lock();
    for had in s.files.values_mut() {
        had.retain(|f| f.provider.language_server_id() != Some(client.id()));
    }
    for (path, found) in all {
        s.files.entry(path).or_default().extend(found);
    }
    s.files.retain(|_, all| !all.is_empty());
    s.done += files.len() - answered.load(Ordering::Relaxed);
    s.change += 1;
}

/// What came of asking about a file.
enum Answer<T> {
    Said(T),
    None,
    /// Nothing within the time a request may take.
    Late,
    /// The server has ended. What it is asked from then on is never answered.
    Gone,
}

/// A file a server was shown for the length of a batch.
struct Borrowed(Arc<Client>, lsp::Url);

impl Drop for Borrowed {
    fn drop(&mut self) {
        self.0.give_back(&self.1);
    }
}

/// What the server says about some files. The files are all shown before the first question, and closed after the last answer.
async fn ask_batch(
    client: Arc<Client>,
    batch: Vec<(PathBuf, String)>,
) -> Vec<(PathBuf, Answer<Vec<Found>>)> {
    let mut held = Vec::new();
    let mut shown = Vec::new();
    let mut answers = Vec::new();
    for (path, language) in batch {
        let bytes = tokio::fs::read(&path).await.ok();
        let (Some(bytes), Ok(uri)) = (bytes, lsp::Url::from_file_path(&path)) else {
            answers.push((path, Answer::None));
            continue;
        };
        let text = String::from_utf8(bytes).ok();
        let Some(text) = text.filter(|t| !t.contains('\0')) else {
            answers.push((path, Answer::Said(Vec::new())));
            continue;
        };
        let rope = Rope::from(text.as_str());
        // A file the editor has open is asked about as the editor has it.
        if client.borrow_document(&uri, text, language) {
            held.push(Borrowed(client.clone(), uri.clone()));
        }
        shown.push((path, uri, rope));
    }
    let asked = shown.into_iter().map(|(path, uri, text)| {
        let client = client.clone();
        async move {
            let answer = match pull(&client, uri).await {
                Answer::Said(items) => Answer::Said(found(&client, items, Some(&text))),
                Answer::None => Answer::None,
                Answer::Late => Answer::Late,
                Answer::Gone => Answer::Gone,
            };
            (path, answer)
        }
    });
    answers.extend(join_all(asked).await);
    drop(held);
    answers
}

async fn pull(client: &Client, uri: lsp::Url) -> Answer<Vec<lsp::Diagnostic>> {
    for attempt in 1..=5 {
        let id = lsp::TextDocumentIdentifier::new(uri.clone());
        let Some(request) = client.text_document_diagnostic(id, None) else {
            return Answer::None;
        };
        match request.await {
            Ok(lsp::DocumentDiagnosticReportResult::Report(
                lsp::DocumentDiagnosticReport::Full(report),
            )) => return Answer::Said(report.full_document_diagnostic_report.items),
            Ok(_) => return Answer::Said(Vec::new()),
            // "Content modified" and "server cancelled": ask again in a moment.
            Err(helix_lsp::Error::Rpc(err)) if matches!(err.code.code(), -32802 | -32801) => {
                tokio::time::sleep(Duration::from_millis(200 * attempt)).await;
            }
            Err(err) => {
                log::info!("{} on {uri}: {err}", client.name());
                return match err {
                    helix_lsp::Error::StreamClosed => Answer::Gone,
                    helix_lsp::Error::Timeout(_) => Answer::Late,
                    _ => Answer::None,
                };
            }
        }
    }
    Answer::None
}
