use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use aplix_engine::{CompactAt, Decision, Engine, Harness, Mode, Policy};
use aplix_proto::{ModelRef, ProviderSettings, SharedProvider};
use aplix_store::{SessionStore, StoreError};
use aplix_tools::{Registry, ReviewQueue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

use crate::rate::RateLimiter;
use crate::rpc::{self, Error, Request};
use crate::session::SessionHandle;

const PROMPT_LIMIT: usize = 30;
const CREATE_LIMIT: usize = 20;
const WORKTREE_LIMIT: usize = 10;
const RATE_WINDOW: Duration = Duration::from_secs(60);

/// Everything the daemon needs to create sessions.
#[derive(Clone)]
pub struct Config {
    pub socket: PathBuf,
    pub sessions_root: PathBuf,
    pub worktrees_root: PathBuf,
    pub provider: String,
    pub default_model: String,
    pub base_url: Option<String>,
    pub mock_script: Option<PathBuf>,
    pub default_mode: Mode,
    pub token: String,
}

#[derive(Debug, Clone)]
struct Settings {
    provider: String,
    model: String,
    base_url: Option<String>,
    mode: Mode,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Persisted {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
}

fn persisted_path() -> PathBuf {
    aplix_store::config_dir().join("config.json")
}

fn load_persisted() -> Persisted {
    std::fs::read_to_string(persisted_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

impl Settings {
    fn persist(&self) -> std::io::Result<()> {
        let persisted = Persisted {
            provider: Some(self.provider.clone()),
            model: Some(self.model.clone()),
            base_url: self.base_url.clone(),
            mode: Some(self.mode.as_str().to_string()),
        };
        let path = persisted_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(&persisted)?)
    }
}

impl Config {
    pub fn from_env() -> Result<Self, std::io::Error> {
        let persisted = load_persisted();
        let socket = aplix_store::data_dir().join("daemon.sock");
        let mock_script: Option<PathBuf> =
            std::env::var("APLIX_MOCK_SCRIPT").ok().map(PathBuf::from);
        let provider = std::env::var("APLIX_PROVIDER")
            .ok()
            .or(persisted.provider)
            .unwrap_or_else(|| {
                if mock_script.is_some() {
                    "mock"
                } else {
                    "openai"
                }
                .to_string()
            });
        let default_model = std::env::var("APLIX_MODEL")
            .ok()
            .or(persisted.model)
            .unwrap_or_else(|| {
                if provider == "mock" {
                    "mock"
                } else {
                    "gpt-4o-mini"
                }
                .to_string()
            });
        let base_url = std::env::var("APLIX_BASE_URL").ok().or(persisted.base_url);
        let default_mode = persisted
            .mode
            .as_deref()
            .and_then(Mode::parse)
            .unwrap_or(Mode::Ask);
        Ok(Self {
            socket,
            sessions_root: aplix_store::sessions_root(),
            worktrees_root: aplix_store::data_dir().join("worktrees"),
            provider,
            default_model,
            base_url,
            mock_script,
            default_mode,
            token: new_token(),
        })
    }
}

pub fn new_token() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}-{}", std::process::id())
}

struct State {
    config: Config,
    settings: Mutex<Settings>,
    sessions: Mutex<HashMap<String, Arc<SessionHandle>>>,
    limiter: RateLimiter,
    next_connection: AtomicU64,
}

pub struct ServerHandle {
    pub socket: PathBuf,
    pub token: String,
    shutdown: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl ServerHandle {
    pub async fn shutdown(self) {
        self.shutdown.cancel();
        let _ = self.task.await;
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_file(token_path(&self.socket));
    }
}

pub fn token_path(socket: &Path) -> PathBuf {
    let mut path = socket.as_os_str().to_os_string();
    path.push(".token");
    PathBuf::from(path)
}

/// Bind the socket (0600), write the token (0600) and serve until shutdown.
pub async fn serve(config: Config) -> Result<ServerHandle, std::io::Error> {
    if let Some(parent) = config.socket.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Never unlink a socket another daemon is listening on.
    if UnixStream::connect(&config.socket).await.is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "a daemon is already listening on this socket",
        ));
    }
    let _ = std::fs::remove_file(&config.socket);
    let listener = UnixListener::bind(&config.socket)?;
    set_private(&config.socket)?;
    let token_file = token_path(&config.socket);
    std::fs::write(&token_file, &config.token)?;
    set_private(&token_file)?;

    let settings = Settings {
        provider: config.provider.clone(),
        model: config.default_model.clone(),
        base_url: config.base_url.clone(),
        mode: config.default_mode,
    };
    let state = Arc::new(State {
        settings: Mutex::new(settings),
        sessions: Mutex::new(HashMap::new()),
        limiter: RateLimiter::new(),
        next_connection: AtomicU64::new(1),
        config,
    });
    let shutdown = CancellationToken::new();
    let token = state.config.token.clone();
    let socket = state.config.socket.clone();
    let token_child = shutdown.clone();
    let state_for_loop = state.clone();
    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = token_child.cancelled() => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let connection = state_for_loop.next_connection.fetch_add(1, Ordering::Relaxed);
                    let state = state_for_loop.clone();
                    tokio::spawn(async move {
                        if let Err(error) = handle_connection(stream, connection, state).await {
                            tracing::debug!("connection {connection} ended: {error}");
                        }
                    });
                }
            }
        }
    });
    Ok(ServerHandle {
        socket,
        token,
        shutdown,
        task,
    })
}

fn set_private(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

async fn handle_connection(
    stream: UnixStream,
    connection: u64,
    state: Arc<State>,
) -> Result<(), std::io::Error> {
    let (read, write) = stream.into_split();
    let (out_tx, mut out_rx) = mpsc::channel::<String>(256);
    tokio::spawn(async move {
        let mut write = write;
        while let Some(line) = out_rx.recv().await {
            if write.write_all(line.as_bytes()).await.is_err()
                || write.write_all(b"\n").await.is_err()
            {
                break;
            }
        }
    });

    let mut lines = BufReader::new(read).lines();
    let mut authenticated = false;
    // One event forwarder per session: attaching twice on the same connection
    // must not duplicate the stream.
    let mut subscribed = std::collections::HashSet::new();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let request: Request = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => {
                let response =
                    rpc::response(Value::Null, Err(Error::invalid_params(error.to_string())));
                let _ = out_tx
                    .send(serde_json::to_string(&response).unwrap_or_default())
                    .await;
                continue;
            }
        };
        let id = request.id.clone().unwrap_or(Value::Null);
        let result = dispatch(
            &state,
            connection,
            &mut authenticated,
            &mut subscribed,
            &out_tx,
            request,
        )
        .await;
        let response = rpc::response(id, result);
        let _ = out_tx
            .send(serde_json::to_string(&response).unwrap_or_default())
            .await;
    }

    // Releasing the lease on disconnect is what lets another client take over.
    let sessions = state.sessions.lock().await;
    for session in sessions.values() {
        session.release(connection);
    }
    Ok(())
}

fn rate_limited(state: &State, key: String, max: usize) -> Result<(), Error> {
    if state.limiter.check(&key, max, RATE_WINDOW) {
        Ok(())
    } else {
        Err(Error::new(429, format!("rate limited: {key}")))
    }
}

async fn dispatch(
    state: &Arc<State>,
    connection: u64,
    authenticated: &mut bool,
    subscribed: &mut std::collections::HashSet<String>,
    out: &mpsc::Sender<String>,
    request: Request,
) -> Result<Value, Error> {
    if request.method == "auth" {
        let token = request.params["token"].as_str().unwrap_or_default();
        if token == state.config.token {
            *authenticated = true;
            return Ok(json!({"ok": true}));
        }
        return Err(Error::unauthorized());
    }
    if !*authenticated {
        return Err(Error::unauthorized());
    }

    match request.method.as_str() {
        "ping" => Ok(json!("pong")),
        "session.create" => {
            rate_limited(state, "session.create".into(), CREATE_LIMIT)?;
            session_create(state, request.params).await
        }
        "session.list" => session_list(state, &request.params).await,
        "session.get" => {
            let id = string_param(&request.params, "id")?;
            let sessions = state.sessions.lock().await;
            let session = sessions
                .get(&id)
                .ok_or_else(|| Error::invalid_params(format!("unknown session `{id}`")))?;
            Ok(session_json(session))
        }
        "session.attach" => {
            let id = string_param(&request.params, "id")?;
            let takeover = request.params["takeover"].as_bool().unwrap_or(false);
            let sessions = state.sessions.lock().await;
            let session = sessions
                .get(&id)
                .ok_or_else(|| Error::invalid_params(format!("unknown session `{id}`")))?
                .clone();
            let mut lease = session
                .lease
                .lock()
                .map_err(|_| Error::internal("lease poisoned"))?;
            let leased = match *lease {
                Some(owner) if owner != connection && !takeover => false,
                _ => {
                    *lease = Some(connection);
                    true
                }
            };
            drop(lease);
            if subscribed.insert(id.clone()) {
                subscribe(&session, out.clone());
            }
            Ok(json!({"lease": leased}))
        }
        "session.prompt" => {
            let id = string_param(&request.params, "id")?;
            let text = string_param(&request.params, "text")?;
            rate_limited(state, format!("prompt:{id}"), PROMPT_LIMIT)?;
            let session = live_session(state, &id, connection).await?;
            session.prompt(text).await.map_err(Error::internal)?;
            Ok(json!({"accepted": true}))
        }
        "session.cancel" => {
            let id = string_param(&request.params, "id")?;
            let session = live_session(state, &id, connection).await?;
            session.cancel();
            Ok(json!({"cancelled": true}))
        }
        "approval.respond" => {
            let id = string_param(&request.params, "id")?;
            let decision = request.params["decision"].as_str().unwrap_or("deny");
            let session = live_session(state, &id, connection).await?;
            let decision = match decision {
                "allow" | "yes" | "y" | "always" | "a" => Decision::Allow,
                _ => Decision::Deny("refused by client".into()),
            };
            session.decide(decision);
            Ok(json!({"ok": true}))
        }
        "config.get" => {
            let settings = state.settings.lock().await;
            Ok(json!({
                "provider": settings.provider,
                "model": settings.model,
                "base_url": settings.base_url,
                "mode": settings.mode.as_str(),
            }))
        }
        "config.set" => {
            let mut settings = state.settings.lock().await;
            if let Some(mode) = request.params["mode"].as_str() {
                settings.mode = Mode::parse(mode)
                    .ok_or_else(|| Error::invalid_params(format!("unknown mode `{mode}`")))?;
            }
            if let Some(model) = request.params["model"].as_str() {
                settings.model = model.to_string();
            }
            if let Some(provider) = request.params["provider"].as_str() {
                settings.provider = provider.to_string();
            }
            if let Some(base_url) = request.params["base_url"].as_str() {
                settings.base_url = Some(base_url.to_string());
            }
            settings
                .persist()
                .map_err(|error| Error::internal(error.to_string()))?;
            Ok(json!({"ok": true}))
        }
        "review.list" => {
            let id = string_param(&request.params, "id")?;
            let session = any_session(state, &id).await?;
            let changes = session
                .review
                .as_ref()
                .map(|queue| queue.list())
                .unwrap_or_default();
            Ok(json!(changes))
        }
        "review.accept" => {
            let id = string_param(&request.params, "id")?;
            let change_id = request.params["change_id"]
                .as_u64()
                .ok_or_else(|| Error::invalid_params("missing change_id"))?;
            let session = live_session(state, &id, connection).await?;
            let queue = session
                .review
                .as_ref()
                .ok_or_else(|| Error::invalid_params("session has no review queue"))?;
            let change = queue
                .accept(change_id)
                .map_err(|error| Error::internal(error.to_string()))?;
            Ok(json!(change))
        }
        "review.reject" => {
            let id = string_param(&request.params, "id")?;
            let change_id = request.params["change_id"]
                .as_u64()
                .ok_or_else(|| Error::invalid_params("missing change_id"))?;
            let session = live_session(state, &id, connection).await?;
            let queue = session
                .review
                .as_ref()
                .ok_or_else(|| Error::invalid_params("session has no review queue"))?;
            queue
                .reject(change_id)
                .map_err(|error| Error::internal(error.to_string()))?;
            Ok(json!({"rejected": change_id}))
        }
        "review.accept_all" => {
            let id = string_param(&request.params, "id")?;
            let session = live_session(state, &id, connection).await?;
            let queue = session
                .review
                .as_ref()
                .ok_or_else(|| Error::invalid_params("session has no review queue"))?;
            let count = queue
                .accept_all()
                .map_err(|error| Error::internal(error.to_string()))?;
            Ok(json!({"accepted": count}))
        }
        "review.reject_all" => {
            let id = string_param(&request.params, "id")?;
            let session = live_session(state, &id, connection).await?;
            let queue = session
                .review
                .as_ref()
                .ok_or_else(|| Error::invalid_params("session has no review queue"))?;
            Ok(json!({"rejected": queue.reject_all()}))
        }
        "worktree.create" => {
            rate_limited(state, "worktree.create".into(), WORKTREE_LIMIT)?;
            let cwd = string_param(&request.params, "cwd")?;
            let session_id = string_param(&request.params, "session_id")?;
            let root = state.config.worktrees_root.clone();
            let cwd = PathBuf::from(cwd);
            let worktree = tokio::task::spawn_blocking(move || {
                crate::worktree::create(&cwd, &session_id, &root)
            })
            .await
            .map_err(|error| Error::internal(error.to_string()))?
            .map_err(|error| Error::internal(error.to_string()))?;
            Ok(json!(worktree))
        }
        "worktree.remove" => {
            let cwd = string_param(&request.params, "cwd")?;
            let path = string_param(&request.params, "path")?;
            let branch = string_param(&request.params, "branch")?;
            let force = request.params["force"].as_bool().unwrap_or(false);
            tokio::task::spawn_blocking(move || {
                crate::worktree::remove(Path::new(&cwd), Path::new(&path), &branch, force)
            })
            .await
            .map_err(|error| Error::internal(error.to_string()))?
            .map_err(|error| Error::internal(error.to_string()))?;
            Ok(json!({"removed": true}))
        }
        other => Err(Error::method_not_found(other)),
    }
}

fn subscribe(session: &Arc<SessionHandle>, out: mpsc::Sender<String>) {
    let mut events = session.events.subscribe();
    let id = session.id.clone();
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            if out.send(rpc::notification(&id, &event)).await.is_err() {
                break;
            }
        }
    });
}

async fn any_session(state: &Arc<State>, id: &str) -> Result<Arc<SessionHandle>, Error> {
    let sessions = state.sessions.lock().await;
    sessions
        .get(id)
        .cloned()
        .ok_or_else(|| Error::invalid_params(format!("unknown session `{id}`")))
}

async fn live_session(
    state: &Arc<State>,
    id: &str,
    connection: u64,
) -> Result<Arc<SessionHandle>, Error> {
    let sessions = state.sessions.lock().await;
    let session = sessions
        .get(id)
        .ok_or_else(|| Error::invalid_params(format!("unknown session `{id}`")))?
        .clone();
    if !session.is_leased_to(connection) {
        return Err(Error::lease_required(id));
    }
    Ok(session)
}

fn session_json(session: &SessionHandle) -> Value {
    let info = session.info.lock().ok();
    json!({
        "id": session.id,
        "workspace": session.workspace,
        "turns": info.as_ref().map(|info| info.turns).unwrap_or(0),
        "busy": info.as_ref().map(|info| info.busy).unwrap_or(false),
        "mode": info.as_ref().map(|info| info.mode.as_str()).unwrap_or("ask"),
        "model": info.as_ref().map(|info| info.model.clone()).unwrap_or_default(),
        "leased": session.lease_snapshot().is_some(),
        "live": true,
    })
}

/// Live sessions, plus the project's on-disk sessions when `cwd` is given.
async fn session_list(state: &Arc<State>, params: &Value) -> Result<Value, Error> {
    let mut list = {
        let sessions = state.sessions.lock().await;
        sessions
            .values()
            .map(|session| session_json(session.as_ref()))
            .collect::<Vec<_>>()
    };
    if let Some(cwd) = params["cwd"].as_str()
        && let Ok(workspace) = PathBuf::from(cwd).canonicalize()
    {
        let live = list
            .iter()
            .filter_map(|entry| entry["id"].as_str().map(str::to_string))
            .collect::<Vec<_>>();
        let dir = state
            .config
            .sessions_root
            .join(aplix_store::project_hash(&workspace));
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|ext| ext != "jsonl") {
                    continue;
                }
                let id = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or_default()
                    .to_string();
                if live.contains(&id) {
                    continue;
                }
                let turns = SessionStore::open(&path)
                    .ok()
                    .and_then(|store| store.replay().ok())
                    .map(|turns| turns.len())
                    .unwrap_or(0);
                list.push(json!({
                    "id": id,
                    "workspace": workspace,
                    "turns": turns,
                    "busy": false,
                    "mode": null,
                    "model": null,
                    "leased": false,
                    "live": false,
                }));
            }
        }
    }
    list.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Ok(json!(list))
}

fn string_param(params: &Value, key: &str) -> Result<String, Error> {
    params[key]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| Error::invalid_params(format!("missing string `{key}`")))
}

async fn session_create(state: &Arc<State>, params: Value) -> Result<Value, Error> {
    let cwd = string_param(&params, "cwd")?;
    let workspace = PathBuf::from(&cwd)
        .canonicalize()
        .map_err(|error| Error::invalid_params(format!("cannot open `{cwd}`: {error}")))?;
    if !workspace.is_dir() {
        return Err(Error::invalid_params(format!("`{cwd}` is not a directory")));
    }
    let (settings_provider, settings_model, settings_base, settings_mode) = {
        let settings = state.settings.lock().await;
        (
            settings.provider.clone(),
            settings.model.clone(),
            settings.base_url.clone(),
            settings.mode,
        )
    };
    let mode = match params["mode"].as_str() {
        Some(mode) => Mode::parse(mode)
            .ok_or_else(|| Error::invalid_params(format!("unknown mode `{mode}`")))?,
        None => settings_mode,
    };
    let harness = match params["harness"].as_str() {
        Some(name) => Harness::from_name(name)
            .ok_or_else(|| Error::invalid_params(format!("unknown harness `{name}`")))?,
        None => Harness::native(),
    };
    let compact_at = match params["compact_at"].as_str() {
        Some(value) => CompactAt::parse(value)
            .ok_or_else(|| Error::invalid_params(format!("invalid compact_at `{value}`")))?,
        None => CompactAt::default(),
    };
    let provider_name = params["provider"]
        .as_str()
        .map(str::to_string)
        .unwrap_or(settings_provider);
    let model = params["model"]
        .as_str()
        .map(str::to_string)
        .unwrap_or(settings_model);
    let base_url = params["base_url"]
        .as_str()
        .map(str::to_string)
        .or(settings_base);

    // Resume / fork / continue, or a fresh session.
    let root = &state.config.sessions_root;
    let (store, resumed) = if let Some(id) = params["resume"].as_str() {
        (
            SessionStore::open_in(root, &workspace, id.trim_end_matches(".jsonl"))
                .map_err(store_error)?,
            true,
        )
    } else if let Some(id) = params["fork"].as_str() {
        let source = SessionStore::open_in(root, &workspace, id.trim_end_matches(".jsonl"))
            .map_err(store_error)?;
        (
            SessionStore::fork_in(root, &source).map_err(store_error)?,
            true,
        )
    } else if params["continue"].as_bool().unwrap_or(false) {
        match SessionStore::last_in(root, &workspace).map_err(store_error)? {
            Some(store) => (store, true),
            None => (
                SessionStore::create_in(root, &workspace).map_err(store_error)?,
                false,
            ),
        }
    } else {
        (
            SessionStore::create_in(root, &workspace).map_err(store_error)?,
            false,
        )
    };
    let id = store.id().to_string();

    // Two engines on one session file would interleave writes.
    if state.sessions.lock().await.contains_key(&id) {
        return Err(Error::invalid_params(format!(
            "session `{id}` is already live; use session.attach"
        )));
    }

    let mut provider_settings = ProviderSettings::from_env(&provider_name, &model, base_url);
    if state.config.mock_script.is_some() {
        provider_settings.mock_script = state.config.mock_script.clone();
    }
    let provider: SharedProvider =
        aplix_proto::build_provider(&provider_settings).map_err(Error::internal)?;

    // `APLIX_NO_REDUCE` is the phase-1 baseline of `scripts/measure_phase2.py`:
    // same tools, raw outputs.
    let registry = if std::env::var_os("APLIX_NO_REDUCE").is_some() {
        Registry::without_reducers()
    } else {
        Registry::new()
    };

    let engine = Engine::new(
        provider,
        registry,
        Policy::for_workspace(mode, &workspace),
        store,
        workspace.clone(),
        ModelRef {
            provider: provider_name,
            model: model.clone(),
        },
    )
    .map_err(|error| Error::internal(error.to_string()))?;

    let mut engine = engine;
    engine.harness = harness;
    engine.compact_at = compact_at;
    let review = params["review"].as_bool().unwrap_or(false).then(|| {
        let queue = Arc::new(ReviewQueue::new(workspace.clone()));
        engine.review = Some(queue.clone());
        queue
    });

    let handle = SessionHandle::spawn(id.clone(), workspace.clone(), engine, mode, model, review);
    state.sessions.lock().await.insert(id.clone(), handle);
    Ok(json!({"id": id, "workspace": workspace, "resumed": resumed}))
}

fn store_error(error: StoreError) -> Error {
    Error::internal(error.to_string())
}
