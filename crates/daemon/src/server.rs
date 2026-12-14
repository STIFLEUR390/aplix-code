use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use aplix_engine::{Decision, Engine, Event, Mode, Policy};
use aplix_proto::{GenaiProvider, MockProvider, ModelRef, Protocol, SharedProvider};
use aplix_store::{SessionStore, StoreError};
use aplix_tools::Registry;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, broadcast, mpsc};
use tokio_util::sync::CancellationToken;

use crate::rpc::{self, Error, Request};
use crate::session::SessionHandle;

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

impl Config {
    pub fn from_env() -> Result<Self, std::io::Error> {
        let socket = aplix_store::data_dir().join("daemon.sock");
        let mock_script: Option<PathBuf> =
            std::env::var("APLIX_MOCK_SCRIPT").ok().map(PathBuf::from);
        let provider = std::env::var("APLIX_PROVIDER").unwrap_or_else(|_| {
            if mock_script.is_some() {
                "mock"
            } else {
                "openai"
            }
            .to_string()
        });
        let default_model = std::env::var("APLIX_MODEL").unwrap_or_else(|_| {
            if provider == "mock" {
                "mock"
            } else {
                "gpt-4o-mini"
            }
            .to_string()
        });
        Ok(Self {
            socket,
            sessions_root: aplix_store::sessions_root(),
            worktrees_root: aplix_store::data_dir().join("worktrees"),
            provider,
            default_model,
            base_url: std::env::var("APLIX_BASE_URL").ok(),
            mock_script,
            default_mode: Mode::Ask,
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
    sessions: Mutex<HashMap<String, Arc<SessionHandle>>>,
    next_connection: AtomicU64,
    mode: Mutex<Mode>,
    model: Mutex<String>,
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
    let _ = std::fs::remove_file(&config.socket);
    let listener = UnixListener::bind(&config.socket)?;
    set_private(&config.socket)?;
    let token_file = token_path(&config.socket);
    std::fs::write(&token_file, &config.token)?;
    set_private(&token_file)?;

    let state = Arc::new(State {
        mode: Mutex::new(config.default_mode),
        model: Mutex::new(config.default_model.clone()),
        sessions: Mutex::new(HashMap::new()),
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
        let result = dispatch(&state, connection, &mut authenticated, &out_tx, request).await;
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

async fn dispatch(
    state: &Arc<State>,
    connection: u64,
    authenticated: &mut bool,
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
        "session.create" => session_create(state, request.params).await,
        "session.list" => {
            let sessions = state.sessions.lock().await;
            let mut list = sessions
                .values()
                .map(|session| session_json(session.as_ref()))
                .collect::<Vec<_>>();
            list.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
            Ok(json!(list))
        }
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
            subscribe(&session, out.clone());
            Ok(json!({"lease": leased}))
        }
        "session.prompt" => {
            let id = string_param(&request.params, "id")?;
            let text = string_param(&request.params, "text")?;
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
                "allow" | "yes" | "y" => Decision::Allow,
                "always" | "a" => Decision::Allow,
                _ => Decision::Deny("refused by client".into()),
            };
            session.decide(decision);
            Ok(json!({"ok": true}))
        }
        "config.get" => Ok(json!({
            "mode": state.mode.lock().await.as_str(),
            "model": state.model.lock().await.clone(),
            "provider": state.config.provider,
        })),
        "config.set" => {
            if let Some(mode) = request.params["mode"].as_str() {
                let parsed = Mode::parse(mode)
                    .ok_or_else(|| Error::invalid_params(format!("unknown mode `{mode}`")))?;
                *state.mode.lock().await = parsed;
            }
            if let Some(model) = request.params["model"].as_str() {
                *state.model.lock().await = model.to_string();
            }
            Ok(json!({"ok": true}))
        }
        "worktree.create" => {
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
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            if out.send(rpc::notification(&event)).await.is_err() {
                break;
            }
        }
    });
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
    })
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
    let mode = match params["mode"].as_str() {
        Some(mode) => Mode::parse(mode)
            .ok_or_else(|| Error::invalid_params(format!("unknown mode `{mode}`")))?,
        None => *state.mode.lock().await,
    };
    let provider_name = params["provider"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| state.config.provider.clone());
    let default_model = state.model.lock().await.clone();
    let model = params["model"]
        .as_str()
        .map(str::to_string)
        .unwrap_or(default_model);

    let provider: SharedProvider = if provider_name == "mock" {
        let script = state
            .config
            .mock_script
            .as_ref()
            .ok_or_else(|| Error::internal("mock provider without APLIX_MOCK_SCRIPT"))?;
        let provider = MockProvider::from_file(script).map_err(Error::internal)?;
        Arc::new(provider)
    } else {
        let protocol = Protocol::parse(&provider_name)
            .ok_or_else(|| Error::invalid_params(format!("unknown provider `{provider_name}`")))?;
        Arc::new(
            GenaiProvider::from_env(protocol, model.clone(), state.config.base_url.clone())
                .map_err(|error| Error::internal(error.to_string()))?,
        )
    };

    let session =
        SessionStore::create_in(&state.config.sessions_root, &workspace).map_err(store_error)?;
    let id = session.id().to_string();
    let engine = Engine::new(
        provider,
        Registry::new(),
        Policy::for_workspace(mode, &workspace),
        session,
        workspace.clone(),
        ModelRef {
            provider: provider_name,
            model: model.clone(),
        },
    )
    .map_err(|error| Error::internal(error.to_string()))?;

    let handle = SessionHandle::spawn(id.clone(), workspace.clone(), engine, mode, model);
    state.sessions.lock().await.insert(id.clone(), handle);
    Ok(json!({"id": id, "workspace": workspace}))
}

fn store_error(error: StoreError) -> Error {
    Error::internal(error.to_string())
}

/// Broadcasting helper used by tests: send an event to every subscriber.
pub fn try_broadcast(sender: &broadcast::Sender<Event>, event: Event) {
    let _ = sender.send(event);
}
