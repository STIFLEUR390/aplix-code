//! JSON-RPC 2.0 envelopes, one object per line over a Unix socket.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Serialize)]
pub struct Response {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct Error {
    pub code: i64,
    pub message: String,
}

impl Error {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new(-32601, format!("unknown method `{method}`"))
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(-32602, message)
    }

    pub fn unauthorized() -> Self {
        Self::new(401, "authentication required")
    }

    pub fn lease_required(session: &str) -> Self {
        Self::new(
            403,
            format!("session `{session}` is leased by another client"),
        )
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(-32000, message)
    }
}

impl From<Error> for RpcError {
    fn from(error: Error) -> Self {
        RpcError {
            code: error.code,
            message: error.message,
        }
    }
}

pub fn response(id: Value, result: Result<Value, Error>) -> Response {
    match result {
        Ok(value) => Response {
            jsonrpc: "2.0",
            id,
            result: Some(value),
            error: None,
        },
        Err(error) => Response {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(error.into()),
        },
    }
}

/// Events are tagged with their session: one connection can observe several.
pub fn notification(session: &str, event: &aplix_engine::Event) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "event",
        "params": {"session": session, "event": event},
    })
    .to_string()
}
