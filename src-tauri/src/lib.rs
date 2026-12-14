//! Tauri backend: sidecar daemon, IPC bridge, PTY terminal.
//!
//! The webview never talks to the engine: it invokes JSON-RPC methods through
//! this bridge and listens to `aplix://event/<window>`.

// The MCP bridge is an execution surface: refuse to compile it into a release.
#[cfg(all(feature = "dev-tools", not(debug_assertions)))]
compile_error!("feature `dev-tools` (MCP bridge) must never be enabled in a release build");

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use aplix_daemon::Client;
use portable_pty::{Child as PtyChild, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, Window};

struct TerminalSession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn PtyChild + Send>,
}

struct AppState {
    socket: PathBuf,
    daemon_child: Mutex<Option<Child>>,
    clients: Mutex<HashMap<String, Arc<Client>>>,
    terminals: Mutex<HashMap<String, TerminalSession>>,
}

fn aplix_binary() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("APLIX_BIN")
        && Path::new(&path).is_file()
    {
        return Some(PathBuf::from(path));
    }
    // Dev: the workspace build of the CLI.
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    for candidate in [
        manifest.join("../target/debug/aplix"),
        manifest.join("../target/release/aplix"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    // Bundled sidecar next to the app binary.
    if let Ok(exe) = std::env::current_exe() {
        for name in ["aplix", "aplix.exe"] {
            let candidate = exe.with_file_name(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(unix)]
fn socket_is_live(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}

#[cfg(not(unix))]
fn socket_is_live(_socket: &Path) -> bool {
    // shortcut: the daemon socket is Unix-only until the Windows named pipe
    false
}

fn start_daemon(state: &AppState) -> Result<(), String> {
    if socket_is_live(&state.socket) {
        return Ok(());
    }
    let binary = aplix_binary()
        .ok_or("cannot find the `aplix` binary (set APLIX_BIN or build aplix-code-cli)")?;
    let child = Command::new(&binary)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", binary.display()))?;
    if let Ok(mut stored) = state.daemon_child.lock() {
        *stored = Some(child);
    }
    for _ in 0..100 {
        if socket_is_live(&state.socket) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(format!(
        "the daemon did not open {} in time",
        state.socket.display()
    ))
}

async fn client_for(
    app: &AppHandle,
    state: &AppState,
    label: &str,
) -> Result<Arc<Client>, String> {
    if let Some(client) = state
        .clients
        .lock()
        .map_err(|_| "client map poisoned")?
        .get(label)
        .cloned()
    {
        return Ok(client);
    }
    let client = Arc::new(
        Client::connect(&state.socket)
            .await
            .map_err(|error| format!("cannot connect to the daemon: {error}"))?,
    );
    state
        .clients
        .lock()
        .map_err(|_| "client map poisoned")?
        .insert(label.to_string(), client.clone());
    forward_events(app.clone(), label.to_string(), client.clone());
    Ok(client)
}

fn forward_events(app: AppHandle, label: String, client: Arc<Client>) {
    let mut events = client.subscribe();
    tokio::spawn(async move {
        while let Ok(entry) = events.recv().await {
            // Mirror agent shell commands into the terminal pane.
            if let aplix_engine::Event::ToolStart { name, args_view, .. } = &entry.event
                && name == "bash"
            {
                let line = format!("\r\n\x1b[33m$ {args_view}\x1b[0m\r\n");
                let _ = app.emit(&format!("aplix://terminal/{label}"), line.into_bytes());
            }
            let _ = app.emit(
                &format!("aplix://event/{label}"),
                serde_json::json!({"session": entry.session, "event": entry.event}),
            );
        }
    });
}

// region:    --- Session bridge

#[tauri::command]
async fn status(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
) -> Result<Value, String> {
    let connected = client_for(&app, &state, window.label()).await.is_ok();
    Ok(json!({"socket": state.socket, "connected": connected}))
}

#[tauri::command]
async fn list_sessions(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    cwd: String,
) -> Result<Value, String> {
    call(&app, &state, window.label(), "session.list", json!({"cwd": cwd})).await
}

#[tauri::command]
async fn create_session(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    cwd: String,
    mode: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    review: Option<bool>,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "session.create",
        json!({
            "cwd": cwd,
            "mode": mode,
            "provider": provider,
            "model": model,
            "review": review.unwrap_or(true),
        }),
    )
    .await
}

#[tauri::command]
async fn attach(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    session: String,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "session.attach",
        json!({"id": session}),
    )
    .await
}

#[tauri::command]
async fn prompt(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    session: String,
    text: String,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "session.prompt",
        json!({"id": session, "text": text}),
    )
    .await
}

#[tauri::command]
async fn cancel(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    session: String,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "session.cancel",
        json!({"id": session}),
    )
    .await
}

#[tauri::command]
async fn approve(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    session: String,
    approval_id: String,
    decision: String,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "approval.respond",
        json!({"id": session, "approval_id": approval_id, "decision": decision}),
    )
    .await
}

#[tauri::command]
async fn review_list(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    session: String,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "review.list",
        json!({"id": session}),
    )
    .await
}

#[tauri::command]
async fn review_accept(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    session: String,
    change_id: u64,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "review.accept",
        json!({"id": session, "change_id": change_id}),
    )
    .await
}

#[tauri::command]
async fn review_reject(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    session: String,
    change_id: u64,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "review.reject",
        json!({"id": session, "change_id": change_id}),
    )
    .await
}

#[tauri::command]
async fn review_accept_all(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    session: String,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "review.accept_all",
        json!({"id": session}),
    )
    .await
}

#[tauri::command]
async fn review_reject_all(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    session: String,
) -> Result<Value, String> {
    call(
        &app,
        &state,
        window.label(),
        "review.reject_all",
        json!({"id": session}),
    )
    .await
}

async fn call(
    app: &AppHandle,
    state: &AppState,
    label: &str,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    client_for(app, state, label)
        .await?
        .call(method, params)
        .await
        .map_err(|error| error.message)
}

// endregion: --- Session bridge

// region:    --- Files

#[tauri::command]
fn read_file(root: String, path: String) -> Result<String, String> {
    let jail = aplix_tools::Jail::new(PathBuf::from(&root)).map_err(|error| error.to_string())?;
    let resolved = jail.resolve(&path, false).map_err(|error| error.to_string())?;
    std::fs::read_to_string(&resolved).map_err(|error| error.to_string())
}

#[tauri::command]
fn save_file(root: String, path: String, content: String) -> Result<(), String> {
    let jail = aplix_tools::Jail::new(PathBuf::from(&root)).map_err(|error| error.to_string())?;
    let resolved = jail.resolve(&path, true).map_err(|error| error.to_string())?;
    if let Some(parent) = resolved.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(&resolved, content).map_err(|error| error.to_string())?;
    let written = resolved.canonicalize().map_err(|error| error.to_string())?;
    jail.verify(&written, &path).map_err(|error| error.to_string())
}

#[tauri::command]
fn project_dir() -> Result<String, String> {
    std::env::current_dir()
        .map(|path| path.display().to_string())
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn open_project(app: AppHandle, path: String) -> Result<String, String> {
    let label = format!("project-{}", std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0));
    let encoded: String = path
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect();
    WebviewWindowBuilder::new(&app, &label, WebviewUrl::App(format!("index.html?project={encoded}").into()))
        .title(format!("Aplix Code · {path}"))
        .inner_size(1280.0, 800.0)
        .build()
        .map_err(|error| error.to_string())?;
    Ok(label)
}

// endregion: --- Files

// region:    --- Terminal

#[tauri::command]
fn terminal_start(
    app: AppHandle,
    state: State<'_, AppState>,
    window: Window,
    cwd: String,
    rows: u16,
    cols: u16,
) -> Result<(), String> {
    let label = window.label().to_string();
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: rows.max(4),
            cols: cols.max(20),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| error.to_string())?;
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
    let mut command = CommandBuilder::new(&shell);
    command.arg("-l");
    command.cwd(cwd);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| error.to_string())?;
    drop(pair.slave);
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| error.to_string())?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|error| error.to_string())?;
    let event_name = format!("aplix://terminal/{label}");
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let _ = app.emit(&event_name, buffer[..read].to_vec());
                }
            }
        }
    });
    if let Ok(mut terminals) = state.terminals.lock() {
        if let Some(mut previous) = terminals.remove(&label) {
            let _ = previous.child.kill();
        }
        terminals.insert(
            label,
            TerminalSession {
                master: pair.master,
                writer,
                child,
            },
        );
    }
    Ok(())
}

#[tauri::command]
fn terminal_write(
    state: State<'_, AppState>,
    window: Window,
    data: String,
) -> Result<(), String> {
    let label = window.label();
    let mut terminals = state.terminals.lock().map_err(|_| "terminals poisoned")?;
    let terminal = terminals
        .get_mut(label)
        .ok_or("no terminal for this window")?;
    terminal
        .writer
        .write_all(data.as_bytes())
        .map_err(|error| error.to_string())?;
    terminal.writer.flush().map_err(|error| error.to_string())
}

#[tauri::command]
fn terminal_resize(
    state: State<'_, AppState>,
    window: Window,
    rows: u16,
    cols: u16,
) -> Result<(), String> {
    let label = window.label();
    let terminals = state.terminals.lock().map_err(|_| "terminals poisoned")?;
    let terminal = terminals.get(label).ok_or("no terminal for this window")?;
    terminal
        .master
        .resize(PtySize {
            rows: rows.max(4),
            cols: cols.max(20),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| error.to_string())
}

// endregion: --- Terminal

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let socket = aplix_store::data_dir().join("daemon.sock");
    let state = AppState {
        socket,
        daemon_child: Mutex::new(None),
        clients: Mutex::new(HashMap::new()),
        terminals: Mutex::new(HashMap::new()),
    };

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(state);

    #[cfg(all(feature = "dev-tools", debug_assertions))]
    // Localhost only: the control WebSocket is unauthenticated.
    let builder = builder.plugin(
        tauri_plugin_mcp_bridge::Builder::new()
            .bind_address("127.0.0.1")
            .base_port(9223)
            .build(),
    );

    builder
        .setup(|app| {
            let state = app.state::<AppState>();
            if let Err(error) = start_daemon(&state) {
                eprintln!("aplix desktop: {error}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            status,
            list_sessions,
            create_session,
            attach,
            prompt,
            cancel,
            approve,
            review_list,
            review_accept,
            review_reject,
            review_accept_all,
            review_reject_all,
            read_file,
            save_file,
            project_dir,
            open_project,
            terminal_start,
            terminal_write,
            terminal_resize
        ])
        .build(tauri::generate_context!())
        .expect("error while building the Tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event
                && let Some(state) = app.try_state::<AppState>()
                && let Ok(mut child) = state.daemon_child.lock()
                && let Some(mut child) = child.take()
            {
                let _ = child.kill();
            }
        });
}
