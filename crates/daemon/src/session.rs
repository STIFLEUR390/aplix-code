use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use aplix_engine::{Decision, Engine, Event};
use aplix_tools::ReviewQueue;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

pub struct SessionInfo {
    pub mode: aplix_engine::Mode,
    pub model: String,
    pub turns: usize,
    pub busy: bool,
}

pub(crate) enum Command {
    Prompt {
        text: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Cancel,
    Decision(Decision),
    Shutdown,
}

/// A live session: one engine, one workspace, one event broadcast.
pub struct SessionHandle {
    pub id: String,
    pub workspace: PathBuf,
    pub events: broadcast::Sender<Event>,
    pub lease: Mutex<Option<u64>>,
    pub info: Arc<Mutex<SessionInfo>>,
    pub review: Option<Arc<ReviewQueue>>,
    command: mpsc::Sender<Command>,
}

impl SessionHandle {
    pub fn spawn(
        id: String,
        workspace: PathBuf,
        engine: Engine,
        mode: aplix_engine::Mode,
        model: String,
        review: Option<Arc<ReviewQueue>>,
    ) -> Arc<Self> {
        let (events, _) = broadcast::channel(256);
        let (command, commands) = mpsc::channel(16);
        let info = Arc::new(Mutex::new(SessionInfo {
            mode,
            model,
            turns: engine.turns().len(),
            busy: false,
        }));
        let handle = Arc::new(Self {
            id: id.clone(),
            workspace,
            events: events.clone(),
            lease: Mutex::new(None),
            info: info.clone(),
            review,
            command,
        });
        tokio::spawn(run(engine, events, info, commands));
        handle
    }

    pub async fn prompt(&self, text: String) -> Result<(), String> {
        let (reply, wait) = oneshot::channel();
        self.command
            .send(Command::Prompt { text, reply })
            .await
            .map_err(|_| "session task is gone".to_string())?;
        wait.await
            .unwrap_or_else(|_| Err("session task is gone".into()))
    }

    pub fn cancel(&self) {
        let _ = self.command.try_send(Command::Cancel);
    }

    pub fn decide(&self, decision: Decision) {
        let _ = self.command.try_send(Command::Decision(decision));
    }

    pub fn shutdown(&self) {
        let _ = self.command.try_send(Command::Shutdown);
    }

    pub fn is_leased_to(&self, connection: u64) -> bool {
        self.lease
            .lock()
            .map(|lease| *lease == Some(connection))
            .unwrap_or(false)
    }

    pub fn release(&self, connection: u64) {
        if let Ok(mut lease) = self.lease.lock()
            && *lease == Some(connection)
        {
            *lease = None;
        }
    }

    pub fn lease_snapshot(&self) -> Option<u64> {
        self.lease.lock().ok().and_then(|lease| *lease)
    }
}

async fn run(
    mut engine: Engine,
    events: broadcast::Sender<Event>,
    info: Arc<Mutex<SessionInfo>>,
    mut commands: mpsc::Receiver<Command>,
) {
    while let Some(command) = commands.recv().await {
        match command {
            Command::Prompt { text, reply } => {
                let busy = info.lock().map(|info| info.busy).unwrap_or(false);
                if busy {
                    let _ = reply.send(Err("session is busy".into()));
                    continue;
                }
                let _ = reply.send(Ok(()));
                run_one(&mut engine, &text, &events, &info, &mut commands).await;
            }
            Command::Shutdown => break,
            Command::Cancel | Command::Decision(_) => {}
        }
    }
    let _ = events.send(Event::Error {
        code: "closed".into(),
        message: "session closed".into(),
    });
}

async fn run_one(
    engine: &mut Engine,
    text: &str,
    events: &broadcast::Sender<Event>,
    info: &Arc<Mutex<SessionInfo>>,
    commands: &mut mpsc::Receiver<Command>,
) {
    if let Ok(mut info) = info.lock() {
        info.busy = true;
    }
    let cancel = CancellationToken::new();
    let (event_tx, mut event_rx) = mpsc::channel(128);
    let (decision_tx, mut decision_rx) = mpsc::channel(4);
    let mut turn = Box::pin(engine.run_turn(text, &event_tx, &mut decision_rx, &cancel));

    loop {
        tokio::select! {
            result = &mut turn => {
                if let Err(error) = result {
                    let _ = events.send(Event::Error {
                        code: "turn".into(),
                        message: error.to_string(),
                    });
                }
                break;
            }
            event = event_rx.recv() => {
                if let Some(event) = event {
                    let _ = events.send(event);
                }
            }
            command = commands.recv() => match command {
                Some(Command::Cancel) => cancel.cancel(),
                Some(Command::Decision(decision)) => {
                    let _ = decision_tx.send(decision).await;
                }
                Some(Command::Prompt { reply, .. }) => {
                    let _ = reply.send(Err("session is busy".into()));
                }
                Some(Command::Shutdown) | None => {
                    cancel.cancel();
                    break;
                }
            }
        }
    }
    // The select may see the turn complete while events are still queued.
    while let Ok(event) = event_rx.try_recv() {
        let _ = events.send(event);
    }
    drop(turn);
    if let Ok(mut info) = info.lock() {
        info.busy = false;
        info.turns = engine.turns().len();
    }
}
