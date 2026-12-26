//! A scan of the whole project: asks the language servers already running for it about files
//! that aren't open. No server is started, and no file is opened in the editor.
//!
//! Most servers only answer for files they have been told are open, so each file is shown to
//! the server, asked about and closed again, a few at a time. A server that can answer for the
//! whole workspace at once is asked that too, and whichever is done first counts.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, SystemTime},
};

use futures_util::{
    future::join_all,
    stream::{self, StreamExt},
};
use helix_core::{
    diagnostic::DiagnosticProvider,
    syntax::{self, config::LanguageServerFeature as Feature},
};
use helix_lsp::{lsp, Client, OffsetEncoding};
use helix_view::Editor;
use parking_lot::{Mutex, MutexGuard};
use tokio::task::JoinHandle;

/// No more of a project than this is looked at.
pub const MAX_FILES: usize = 5000;
/// Larger files are left out: they are rarely written by hand.
const MAX_SIZE: u64 = 1024 * 1024;
/// How many files one server has open at once.
const AT_ONCE: usize = 4;

/// One thing a server said about a file.
#[derive(Clone)]
pub struct Found {
    pub diagnostic: lsp::Diagnostic,
    pub provider: DiagnosticProvider,
    pub encoding: OffsetEncoding,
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
}

impl Drop for Scan {
    /// Giving a scan up closes what it had open at the servers.
    fn drop(&mut self) {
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
            };
        }
        let clients: Vec<Arc<Client>> = editor
            .language_servers
            .iter_clients()
            .filter(|c| c.is_initialized())
            .cloned()
            .collect();
        let loader = editor.syn_loader.load_full();
        let task = tokio::spawn(run(root.clone(), clients, loader, state.clone()));
        Self {
            root,
            state,
            task: Some(task),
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
fn plan(root: &Path, clients: &[Arc<Client>], loader: &syntax::Loader) -> Plan {
    let mut plan = Plan::default();
    let walk = ignore::WalkBuilder::new(root)
        .require_git(false)
        .max_filesize(Some(MAX_SIZE))
        .sort_by_file_path(Path::cmp)
        .build();
    for entry in walk.flatten() {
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
) {
    let planned = tokio::task::spawn_blocking(move || plan(&root, &clients, &loader)).await;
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

fn found(client: &Client, items: Vec<lsp::Diagnostic>) -> Vec<Found> {
    let provider = DiagnosticProvider::Lsp {
        server_id: client.id(),
        identifier: identifier(client),
    };
    items
        .into_iter()
        .map(|diagnostic| Found {
            diagnostic,
            provider: provider.clone(),
            encoding: client.offset_encoding(),
        })
        .collect()
}

/// Everything one server has to say about its files.
async fn ask(job: Job, state: &Mutex<State>) {
    let Job { client, files } = job;
    let answered = AtomicUsize::new(0);
    let answers = stream::iter(files.clone())
        .map(|(path, language)| {
            let client = client.clone();
            async move {
                let items = ask_file(&client, &path, &language).await;
                (path, items)
            }
        })
        .buffer_unordered(AT_ONCE);
    let sweep = async {
        let mut answers = std::pin::pin!(answers);
        while let Some((path, items)) = answers.next().await {
            let mut s = state.lock();
            match items {
                Some(items) if !items.is_empty() => {
                    let all = s.files.entry(path).or_default();
                    all.extend(found(&client, items));
                }
                Some(_) => {}
                None => s.failed += 1,
            }
            answered.fetch_add(1, Ordering::Relaxed);
            s.done += 1;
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
    let mut s = state.lock();
    for all in s.files.values_mut() {
        all.retain(|f| f.provider.language_server_id() != Some(client.id()));
    }
    for document in report {
        let lsp::WorkspaceDocumentDiagnosticReport::Full(full) = document else {
            continue;
        };
        let Ok(path) = full.uri.to_file_path() else {
            continue;
        };
        let items = full.full_document_diagnostic_report.items;
        if ours.contains(&path) && !items.is_empty() {
            s.files
                .entry(path)
                .or_default()
                .extend(found(&client, items));
        }
    }
    s.files.retain(|_, all| !all.is_empty());
    s.done += files.len() - answered.load(Ordering::Relaxed);
    s.change += 1;
}

/// A file a server was shown for the length of one question.
struct Borrowed<'a>(&'a Client, lsp::Url);

impl Drop for Borrowed<'_> {
    fn drop(&mut self) {
        self.0.give_back(&self.1);
    }
}

/// What the server says about one file. None when it wouldn't say.
async fn ask_file(client: &Client, path: &Path, language: &str) -> Option<Vec<lsp::Diagnostic>> {
    let uri = lsp::Url::from_file_path(path).ok()?;
    let bytes = tokio::fs::read(path).await.ok()?;
    let Ok(text) = String::from_utf8(bytes) else {
        return Some(Vec::new());
    };
    if text.contains('\0') {
        return Some(Vec::new());
    }
    // A file the editor has open is asked about as the editor has it.
    let _held = client
        .borrow_document(&uri, text, language.into())
        .then(|| Borrowed(client, uri.clone()));
    for attempt in 1..=3 {
        let id = lsp::TextDocumentIdentifier::new(uri.clone());
        match client.text_document_diagnostic(id, None)?.await {
            Ok(lsp::DocumentDiagnosticReportResult::Report(
                lsp::DocumentDiagnosticReport::Full(report),
            )) => return Some(report.full_document_diagnostic_report.items),
            Ok(_) => return Some(Vec::new()),
            // "Content modified" and "server cancelled": ask again in a moment.
            Err(helix_lsp::Error::Rpc(err)) if matches!(err.code.code(), -32802 | -32801) => {
                tokio::time::sleep(Duration::from_millis(200 * attempt)).await;
            }
            Err(err) => {
                log::info!("{} on {}: {err}", client.name(), path.display());
                return None;
            }
        }
    }
    None
}
