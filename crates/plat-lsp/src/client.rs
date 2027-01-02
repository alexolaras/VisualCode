use std::collections::HashMap;
use std::io;
use std::iter;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use futures_util::future::try_join_all;
use plat_model::{H128, LineCol};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::sync::{RwLock, Semaphore, mpsc, oneshot, watch};
use tokio::time::{sleep, timeout};

use crate::codec::{frame, read_message};
use crate::protocol::{
    CONTENT_MODIFIED, Definition, DefinitionParams, Definitions, Incoming, LogMessage,
    METHOD_NOT_FOUND, Notification, Outcome, REQUEST_FAILED, Request, Response, ResponseError,
    SERVER_CANCELLED, ServerStatus, TextDocument,
};
use crate::workspace::{Place, RelPath, Workspace, folder_uri};

/// Positions to look up in one version of one file.
#[derive(Clone, Debug)]
pub struct Batch {
    pub file: RelPath,
    /// The version the positions were taken from, as [`H128::of_source`].
    pub content: H128,
    /// Columns count UTF-16 units.
    pub positions: Vec<LineCol>,
}

/// What came of looking up one position.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Answer {
    /// Usually one place. Several for things like overloads.
    Found(Vec<Location>),
    /// The server answered, and it knows no definition.
    NotFound,
    /// There is no answer. Never treat this as [`Answer::NotFound`].
    Failed(Failure),
}

/// Where a definition is, usually just its name. Columns count UTF-16 units.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Location {
    pub place: Place,
    pub start: LineCol,
    pub end: LineCol,
}

#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum Failure {
    #[error("the server refused with error {code}: {message}")]
    Refused { code: i64, message: String },
    #[error("the server did not answer in time")]
    TimedOut,
    #[error("the connection to the server is gone")]
    Gone,
    #[error("the server sent an answer we cannot read: {0}")]
    Unreadable(String),
}

/// The file changed after the batch was made, so its positions mean nothing any more.
#[derive(Clone, Copy, PartialEq, Eq, Debug, thiserror::Error)]
#[error("the file has changed since the batch was made")]
pub struct Stale;

/// Which version of a file the server should work with.
#[derive(Clone, Debug)]
pub enum Change {
    /// The one on disk, which is this text.
    ///
    /// Only for files that have not changed since the server started, or that it was told about
    /// with [`Client::notice`]. Servers notice changes on disk in their own time, and until then
    /// they answer from the old version without saying so. If a server does not listen to us, send
    /// later versions as text.
    Disk { file: RelPath, text: String },
    /// This text, whatever is on disk.
    Text { file: RelPath, language: &'static str, text: String },
    /// None. There is no such file, or not any more.
    Gone { file: RelPath },
}

/// What has happened to a file on the disk. The numbers are those of the protocol.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Event {
    Created = 1,
    Changed = 2,
    Deleted = 3,
}

#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// Sent when the server starts.
    pub options: Value,
    /// What to answer when the server asks for its configuration: an object with an entry for
    /// each section.
    pub configuration: Value,
    /// Requests to make before anything else, for servers that need more than the protocol offers.
    pub setup: Vec<(&'static str, Value)>,
    /// Folders besides the workspace that the server may load its helpers from.
    pub folders: Vec<Utf8PathBuf>,
    pub readiness: Readiness,
}

/// How to know that the server has loaded the workspace.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Readiness {
    /// It loads what it needs before it answers.
    #[default]
    Immediate,
    /// It says so with `experimental/serverStatus`. Until then it may answer
    /// "no definition" for things it has not loaded yet.
    WhenQuiescent,
    /// It sends this notification, even if it could not load anything. What went wrong is only
    /// in its log, in messages that contain one of `problems`.
    WhenNotified { method: &'static str, problems: &'static [&'static str] },
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Requests in flight at once. Servers refuse what they cannot queue.
    pub window: usize,
    /// How often to ask in total when the server refuses for a passing reason.
    pub attempts: u32,
    /// Pause before asking again. Doubles each time, up to `max_delay`.
    pub first_delay: Duration,
    pub max_delay: Duration,
    /// The first answer may have to wait until a large project is loaded.
    pub timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            window: 64,
            attempts: 25,
            first_delay: Duration::from_millis(2),
            max_delay: Duration::from_millis(128),
            timeout: Duration::from_secs(120),
        }
    }
}

/// How the server is doing. Everything except `ready: true` with no problems
/// deserves the user's attention.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Status {
    /// The workspace is loaded, so "no definition" can be believed.
    pub ready: bool,
    /// How often the server has loaded the workspace. It does so again when a
    /// manifest changes, and then earlier answers may be out of date.
    pub loads: u32,
    /// What the server says is wrong, such as a dependency it cannot find.
    pub problems: Vec<String>,
    /// Why the connection ended. No answers come after this.
    pub gone: Option<String>,
}

impl Status {
    fn loaded(&mut self) {
        self.loads += u32::from(!self.ready);
        self.ready = true;
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("cannot run {program}: {source}")]
    Spawn { program: String, source: io::Error },
    #[error("the server did not start: {failure}\n{stderr}")]
    Initialize { failure: Failure, stderr: String },
    #[error("the server cannot look up definitions")]
    Unsupported,
}

/// A connection to a language server. Clones share the connection.
#[derive(Clone)]
pub struct Client {
    shared: Arc<Shared>,
}

struct Shared {
    workspace: Workspace,
    settings: Settings,
    limits: Limits,
    /// Unbounded on purpose. If the reader ever had to wait here while the
    /// server waits for us to read, both would wait forever.
    outgoing: mpsc::UnboundedSender<Vec<u8>>,
    /// Requests waiting for a reply. `None` once the connection is gone.
    pending: Mutex<Option<HashMap<i64, oneshot::Sender<Reply>>>>,
    next_id: AtomicI64,
    window: Semaphore,
    /// What the server sees. Queries hold the read half while they run, so
    /// taking the write half waits until none is running.
    documents: RwLock<HashMap<RelPath, Document>>,
    status: watch::Sender<Status>,
}

struct Document {
    content: H128,
    /// The version last sent. `None` if the server reads the file from disk.
    open: Option<i32>,
}

type Reply = Result<Box<RawValue>, ResponseError>;

impl Client {
    /// Performs the handshake over the given streams.
    pub async fn connect(
        input: impl AsyncRead + Send + Unpin + 'static,
        output: impl AsyncWrite + Send + Unpin + 'static,
        workspace: Workspace,
        settings: Settings,
        limits: Limits,
    ) -> Result<Client, StartError> {
        let (outgoing, messages) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            workspace,
            settings,
            limits,
            outgoing,
            pending: Mutex::new(Some(HashMap::new())),
            next_id: AtomicI64::new(1),
            window: Semaphore::new(limits.window),
            documents: RwLock::default(),
            status: watch::Sender::default(),
        });
        // Weak, so that dropping the last client closes the connection.
        tokio::spawn(write_messages(output, messages, Arc::downgrade(&shared)));
        tokio::spawn(read_messages(input, Arc::downgrade(&shared)));

        let client = Client { shared };
        client.initialize().await?;
        Ok(client)
    }

    async fn initialize(&self) -> Result<(), StartError> {
        let Shared { workspace, settings, .. } = &*self.shared;
        let root = workspace.root_uri();
        let folder = |(uri, path): (String, &Utf8Path)| json!({ "uri": uri, "name": path.file_name().unwrap_or("workspace") });
        let helpers = settings.folders.iter().map(|path| (folder_uri(path), path.as_path()));
        let folders = iter::once((root.clone(), workspace.root())).chain(helpers).map(folder);
        let params = json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "plat", "version": env!("CARGO_PKG_VERSION") },
            "rootUri": root,
            "workspaceFolders": folders.collect::<Value>(),
            "initializationOptions": settings.options,
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "window": { "workDoneProgress": true },
                "workspace": { "configuration": true, "workspaceFolders": true },
                "textDocument": { "definition": { "linkSupport": false } },
                "experimental": { "serverStatusNotification": true },
            },
        });

        #[derive(Deserialize)]
        struct InitializeResult {
            capabilities: Capabilities,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Capabilities {
            #[serde(default)]
            definition_provider: Value,
        }
        let failed = |failure| StartError::Initialize { failure, stderr: String::new() };
        let reply = self.request("initialize", params).await.map_err(failed)?;
        let result: InitializeResult = read(&reply).map_err(failed)?;
        if matches!(result.capabilities.definition_provider, Value::Null | Value::Bool(false)) {
            return Err(StartError::Unsupported);
        }
        self.shared.notify("initialized", json!({}));
        for (method, params) in &settings.setup {
            self.request(method, params).await.map_err(failed)?;
        }
        if settings.readiness == Readiness::Immediate {
            self.shared.status.send_modify(Status::loaded);
        }
        Ok(())
    }

    pub fn workspace(&self) -> &Workspace {
        &self.shared.workspace
    }

    pub fn status(&self) -> watch::Receiver<Status> {
        self.shared.status.subscribe()
    }

    /// Waits until the server has loaded the workspace.
    pub async fn ready(&self) -> Result<(), Failure> {
        let mut status = self.status();
        let settled = status.wait_for(|status| status.ready || status.gone.is_some()).await;
        match settled {
            Ok(status) if status.gone.is_none() => Ok(()),
            _ => Err(Failure::Gone),
        }
    }

    /// Tells the server what has happened on the disk, once no query is running, so that it reads
    /// those files again. What it has as text stays as it is until [`Client::sync`] changes that.
    pub async fn notice<'a>(&self, events: impl IntoIterator<Item = (&'a RelPath, Event)>) {
        let change = |(file, event): (&RelPath, Event)| json!({ "uri": self.shared.workspace.uri(file), "type": event as u8 });
        let changes: Vec<Value> = events.into_iter().map(change).collect();
        if !changes.is_empty() {
            let _documents = self.shared.documents.write().await;
            self.shared.notify("workspace/didChangeWatchedFiles", json!({ "changes": changes }));
        }
    }

    /// Changes what the server sees, once no query is running.
    ///
    /// Queries that start later see the new versions. Unfinished batches for a
    /// changed file end as [`Stale`].
    pub async fn sync(&self, changes: impl IntoIterator<Item = Change>) {
        let mut documents = self.shared.documents.write().await;
        for change in changes {
            match change {
                Change::Disk { file, text } => {
                    let uri = self.shared.workspace.uri(&file);
                    let content = H128::of_source(text.as_bytes());
                    let before = documents.insert(file, Document { content, open: None });
                    if let Some(Document { content: before, open: Some(version) }) = before {
                        // After closing, rust-analyzer goes on with the text it had until it has
                        // read the file again. So that text must be the right one already.
                        if before != content {
                            self.shared.change(&uri, version + 1, &text);
                        }
                        self.shared.notify(
                            "textDocument/didClose",
                            json!({ "textDocument": { "uri": uri } }),
                        );
                    }
                }
                Change::Text { file, language, text } => {
                    let uri = self.shared.workspace.uri(&file);
                    let content = H128::of_source(text.as_bytes());
                    let known = documents.get(&file);
                    let before = known.and_then(|known| Some((known.open?, known.content)));
                    if before.is_some_and(|(_, before)| before == content) {
                        continue;
                    }
                    let version = before.map_or(1, |(version, _)| version + 1);
                    documents.insert(file, Document { content, open: Some(version) });
                    if version == 1 {
                        let document = json!({ "uri": uri, "languageId": language, "version": version, "text": text });
                        self.shared
                            .notify("textDocument/didOpen", json!({ "textDocument": document }));
                    } else {
                        self.shared.change(&uri, version, &text);
                    }
                }
                Change::Gone { file } => {
                    let uri = self.shared.workspace.uri(&file);
                    if let Some(Document { open: Some(_), .. }) = documents.remove(&file) {
                        self.shared.notify(
                            "textDocument/didClose",
                            json!({ "textDocument": { "uri": uri } }),
                        );
                    }
                }
            }
        }
    }

    /// Looks up what is at every position of a batch. The answers are in the same order.
    ///
    /// Waits until the server is ready. Fails as a whole if the file is not,
    /// or no longer, at the version the batch was made from.
    pub async fn definitions(&self, batch: &Batch) -> Result<Vec<Answer>, Stale> {
        self.look_up("textDocument/definition", batch).await
    }

    /// The same for what implements or overrides the member at each position. That can include the
    /// member itself.
    pub async fn implementations(&self, batch: &Batch) -> Result<Vec<Answer>, Stale> {
        self.look_up("textDocument/implementation", batch).await
    }

    async fn look_up(&self, method: &'static str, batch: &Batch) -> Result<Vec<Answer>, Stale> {
        let uri = self.shared.workspace.uri(&batch.file);
        loop {
            if let Err(failure) = self.ready().await {
                return Ok(vec![Answer::Failed(failure); batch.positions.len()]);
            }
            let loads = self.shared.status.borrow().loads;
            let lookups = batch.positions.iter().map(|&at| self.locate(method, batch, &uri, at));
            let answers = try_join_all(lookups).await?;
            // While a server loads the workspace again, it denies what it knew a
            // moment ago. Those answers are worthless, so ask again afterwards.
            let status = self.shared.status.borrow();
            if status.ready && status.loads == loads {
                return Ok(answers);
            }
        }
    }

    async fn locate(
        &self,
        method: &'static str,
        batch: &Batch,
        uri: &str,
        at: LineCol,
    ) -> Result<Answer, Stale> {
        let Shared { limits, window, documents, .. } = &*self.shared;
        let mut delay = limits.first_delay;
        for attempt in 1.. {
            let outcome = {
                let _slot = window.acquire().await.expect("the window is never closed");
                let documents = documents.read().await;
                if documents
                    .get(&batch.file)
                    .is_none_or(|document| document.content != batch.content)
                {
                    return Err(Stale);
                }
                let params =
                    DefinitionParams { text_document: TextDocument { uri }, position: at.into() };
                self.request(method, params).await
            };
            let failure = match outcome.and_then(|reply| read(&reply)) {
                Ok(definitions) => return Ok(self.answer(definitions)),
                Err(failure) => failure,
            };
            let passing = matches!(
                failure,
                Failure::Refused { code: CONTENT_MODIFIED | SERVER_CANCELLED | REQUEST_FAILED, .. }
            );
            if !passing || attempt == limits.attempts {
                return Ok(Answer::Failed(failure));
            }
            sleep(delay).await;
            delay = (delay * 2).min(limits.max_delay);
        }
        unreachable!("the loop only ends by returning")
    }

    fn answer(&self, definitions: Option<Definitions>) -> Answer {
        let definitions = match definitions {
            None => Vec::new(),
            Some(Definitions::One(definition)) => vec![definition],
            Some(Definitions::Many(definitions)) => definitions,
        };
        if definitions.is_empty() {
            return Answer::NotFound;
        }
        let locate = |definition| {
            let (uri, range) = match definition {
                Definition::Location { uri, range } => (uri, range),
                Definition::Link { target_uri, target_selection_range } => {
                    (target_uri, target_selection_range)
                }
            };
            let place = self.shared.workspace.locate(&uri);
            Location { place, start: range.start.into(), end: range.end.into() }
        };
        Answer::Found(definitions.into_iter().map(locate).collect())
    }

    /// Makes a request that is not part of the protocol, for servers that offer more.
    pub async fn ask<T: DeserializeOwned>(
        &self,
        method: &'static str,
        params: Value,
    ) -> Result<T, Failure> {
        let _slot = self.shared.window.acquire().await.expect("the window is never closed");
        read(&self.request(method, params).await?)
    }

    /// Tells the server something that is not part of the protocol. Nobody confirms it.
    pub fn tell(&self, method: &'static str, params: Value) {
        self.shared.notify(method, params);
    }

    /// Tells everyone who has this client that the process is gone. Without this, they would only
    /// find out once its last output has been read.
    pub(crate) fn disconnect(&self) {
        self.shared.disconnect("the server was stopped".to_owned());
    }

    /// Asks the server to finish. The process is gone, or about to be, afterwards.
    pub(crate) async fn shut_down(&self) {
        if self.request("shutdown", Value::Null).await.is_ok() {
            self.shared.notify("exit", Value::Null);
        }
    }

    async fn request(
        &self,
        method: &'static str,
        params: impl Serialize,
    ) -> Result<Box<RawValue>, Failure> {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, reply) = oneshot::channel();
        match &mut *self.shared.pending() {
            Some(pending) => pending.insert(id, sender),
            None => return Err(Failure::Gone),
        };
        let in_flight = InFlight { shared: &self.shared, id };
        self.shared.send(&Request { jsonrpc: "2.0", id, method, params });
        let reply = timeout(self.shared.limits.timeout, reply).await;
        drop(in_flight);
        match reply {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(ResponseError { code, message }))) => Err(Failure::Refused { code, message }),
            Ok(Err(_)) => Err(Failure::Gone),
            Err(_) => Err(Failure::TimedOut),
        }
    }
}

/// Tells the server to stop working on a request that nobody waits for any
/// more, because it timed out or its batch was dropped.
struct InFlight<'a> {
    shared: &'a Shared,
    id: i64,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        let unanswered =
            self.shared.pending().as_mut().and_then(|pending| pending.remove(&self.id));
        if unanswered.is_some() {
            self.shared.notify("$/cancelRequest", json!({ "id": self.id }));
        }
    }
}

/// `[loader] [project] It failed` becomes `It failed`.
fn without_tags(mut message: &str) -> &str {
    while message.starts_with('[')
        && let Some((_, rest)) = message.split_once("] ")
    {
        message = rest;
    }
    message
}

fn read<'a, T: Deserialize<'a>>(reply: &'a RawValue) -> Result<T, Failure> {
    serde_json::from_str(reply.get()).map_err(|error| Failure::Unreadable(error.to_string()))
}

impl Shared {
    fn pending(&self) -> MutexGuard<'_, Option<HashMap<i64, oneshot::Sender<Reply>>>> {
        // No code panics while holding the lock, so the map is never half changed.
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, message: &impl Serialize) {
        // Fails only when the writer has stopped. The reader reports that.
        let _ = self.outgoing.send(frame(message));
    }

    fn notify(&self, method: &'static str, params: Value) {
        self.send(&Notification { jsonrpc: "2.0", method, params });
    }

    fn change(&self, uri: &str, version: i32, text: &str) {
        let document = json!({ "uri": uri, "version": version });
        let changes = json!([{ "text": text }]);
        self.notify(
            "textDocument/didChange",
            json!({ "textDocument": document, "contentChanges": changes }),
        );
    }

    fn receive(&self, body: &[u8]) -> serde_json::Result<()> {
        let message: Incoming = serde_json::from_slice(body)?;
        match (message.id, message.method) {
            (Some(id), Some(method)) => {
                let outcome = self.answer_server(&method, message.params);
                self.send(&Response { jsonrpc: "2.0", id, outcome });
            }
            (None, Some(method)) => self.hear(&method, message.params),
            (Some(id), None) => {
                let waiting = id
                    .get()
                    .parse()
                    .ok()
                    .and_then(|id: i64| self.pending().as_mut().and_then(|p| p.remove(&id)));
                let reply = match (message.error, message.result) {
                    (Some(error), _) => Err(error),
                    (None, Some(result)) => Ok(result.to_owned()),
                    (None, None) => Ok(RawValue::NULL.to_owned()),
                };
                if let Some(waiting) = waiting {
                    // The asker may have given up in the meantime.
                    let _ = waiting.send(reply);
                }
            }
            (None, None) => tracing::warn!("message from the server with neither id nor method"),
        }
        Ok(())
    }

    /// Servers ask questions too, and some wait for the reply before they go on.
    fn answer_server(&self, method: &str, params: Option<&RawValue>) -> Outcome {
        match method {
            "workspace/configuration" => {
                #[derive(Deserialize)]
                struct Params {
                    items: Vec<Item>,
                }
                #[derive(Deserialize)]
                struct Item {
                    #[serde(default)]
                    section: Option<String>,
                }
                let items =
                    params.and_then(|params| serde_json::from_str::<Params>(params.get()).ok());
                let settings = |item: &Item| {
                    let section = item.section.as_deref().unwrap_or_default();
                    self.settings.configuration.get(section).cloned().unwrap_or(Value::Null)
                };
                Outcome::Result(
                    items.map_or(json!([]), |params| params.items.iter().map(settings).collect()),
                )
            }
            "client/registerCapability"
            | "client/unregisterCapability"
            | "window/showMessageRequest"
            | "window/workDoneProgress/create" => Outcome::Result(Value::Null),
            _ => {
                tracing::debug!(method, "the server asked for something we do not support");
                let message = format!("{method} is not supported");
                Outcome::Error(ResponseError { code: METHOD_NOT_FOUND, message })
            }
        }
    }

    fn hear(&self, method: &str, params: Option<&RawValue>) {
        let params = params.map_or("null", RawValue::get);
        if let Readiness::WhenNotified { method: loaded, problems } = self.settings.readiness {
            if method == loaded {
                self.status.send_modify(Status::loaded);
            } else if method == "window/logMessage"
                && let Ok(LogMessage { message }) = serde_json::from_str(params)
                && problems.iter().any(|problem| message.contains(problem))
            {
                // The server may try again, and then says the same thing twice.
                let problem = without_tags(&message);
                self.status.send_if_modified(|status| {
                    let is_new = !status.problems.iter().any(|known| known == problem);
                    if is_new {
                        status.problems.push(problem.to_owned());
                    }
                    is_new
                });
            }
        }
        match method {
            "experimental/serverStatus" => match serde_json::from_str::<ServerStatus>(params) {
                Ok(server) => self.status.send_modify(|status| {
                    if server.quiescent {
                        status.loaded()
                    } else {
                        status.ready = false
                    }
                    let problem =
                        (server.health != "ok").then(|| server.message.unwrap_or(server.health));
                    status.problems = Vec::from_iter(problem);
                }),
                Err(error) => tracing::warn!(%error, params, "unreadable server status"),
            },
            "window/logMessage" | "window/showMessage" => tracing::debug!(method, params),
            _ => {}
        }
    }

    fn disconnect(&self, reason: String) {
        // Dropping the senders wakes everyone who waits for a reply.
        if self.pending().take().is_some() {
            tracing::info!(reason, "language server connection ended");
            self.status.send_modify(|status| status.gone = Some(reason));
        }
    }
}

async fn write_messages(
    mut output: impl AsyncWrite + Unpin,
    mut messages: mpsc::UnboundedReceiver<Vec<u8>>,
    shared: Weak<Shared>,
) {
    while let Some(message) = messages.recv().await {
        let mut written = output.write_all(&message).await;
        if messages.is_empty() && written.is_ok() {
            written = output.flush().await;
        }
        if let Err(error) = written {
            if let Some(shared) = shared.upgrade() {
                shared.disconnect(format!("cannot write to the server: {error}"));
            }
            return;
        }
    }
    // The last client is gone. Closing the stream tells the server to exit.
    let _ = output.shutdown().await;
}

async fn read_messages(input: impl AsyncRead + Unpin, shared: Weak<Shared>) {
    let mut input = BufReader::with_capacity(1 << 16, input);
    let mut body = Vec::new();
    let reason = loop {
        match read_message(&mut input, &mut body).await {
            Ok(true) => {}
            Ok(false) => break "the server closed the connection".to_owned(),
            Err(error) => break format!("cannot read from the server: {error}"),
        }
        let Some(shared) = shared.upgrade() else { return };
        if let Err(error) = shared.receive(&body) {
            break format!("the server sent something that is not a message: {error}");
        }
    };
    if let Some(shared) = shared.upgrade() {
        shared.disconnect(reason);
    }
}
