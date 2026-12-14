use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use aplix_engine::Event;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::rpc::Error;
use crate::server::token_path;

type Pending = std::sync::Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, Error>>>>>;

#[derive(Debug, Clone)]
pub struct SessionEvent {
    pub session: String,
    pub event: Event,
}

/// JSON-RPC client with background routing: responses resolve their call,
/// notifications feed the event broadcast.
pub struct Client {
    out: mpsc::Sender<String>,
    pending: Pending,
    events: broadcast::Sender<SessionEvent>,
    next: AtomicU64,
}

impl Client {
    pub async fn connect(socket: &Path) -> Result<Self, std::io::Error> {
        let token = std::fs::read_to_string(token_path(socket)).unwrap_or_default();
        Self::connect_with_token(socket, token.trim()).await
    }

    pub async fn connect_with_token(socket: &Path, token: &str) -> Result<Self, std::io::Error> {
        let stream = UnixStream::connect(socket).await?;
        let (read, mut write) = stream.into_split();
        let (out, mut out_rx) = mpsc::channel::<String>(256);
        tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                if write.write_all(line.as_bytes()).await.is_err()
                    || write.write_all(b"\n").await.is_err()
                {
                    break;
                }
            }
        });

        let pending: Pending = std::sync::Arc::new(Mutex::new(HashMap::new()));
        let (events, _) = broadcast::channel(256);
        let reader_pending = pending.clone();
        let reader_events = events.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(method) = value["method"].as_str() {
                    if method == "event"
                        && let Some(session) = value["params"]["session"].as_str()
                        && let Ok(event) =
                            serde_json::from_value::<Event>(value["params"]["event"].clone())
                    {
                        let _ = reader_events.send(SessionEvent {
                            session: session.to_string(),
                            event,
                        });
                    }
                    continue;
                }
                let Some(id) = value["id"].as_u64() else {
                    continue;
                };
                let Some(sender) = reader_pending.lock().ok().and_then(|mut p| p.remove(&id))
                else {
                    continue;
                };
                if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
                    let error = Error::new(
                        error["code"].as_i64().unwrap_or(-32000),
                        error["message"].as_str().unwrap_or("rpc error"),
                    );
                    let _ = sender.send(Err(error));
                } else {
                    let _ = sender.send(Ok(value["result"].clone()));
                }
            }
        });

        let client = Self {
            out,
            pending,
            events,
            next: AtomicU64::new(1),
        };
        client
            .call("auth", json!({"token": token}))
            .await
            .map_err(|error| std::io::Error::other(error.message))?;
        Ok(client)
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        if let Ok(mut pending) = self.pending.lock() {
            pending.insert(id, sender);
        }
        let request = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.out
            .send(request.to_string())
            .await
            .map_err(|_| Error::new(-32000, "daemon connection is closed"))?;
        receiver
            .await
            .map_err(|_| Error::new(-32000, "daemon dropped the request"))?
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionEvent> {
        self.events.subscribe()
    }

    pub fn socket_path(&self) -> PathBuf {
        PathBuf::new()
    }
}
