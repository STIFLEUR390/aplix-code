//! Daemon: one process, many sessions, one lease per session.

pub mod client;
pub mod rate;
pub mod rpc;
pub mod server;
pub mod session;
pub mod worktree;

pub use client::{Client, SessionEvent};
pub use rate::RateLimiter;
pub use rpc::Error as RpcError;
pub use server::{Config, ServerHandle, serve};
pub use session::SessionHandle;
pub use worktree::Worktree;
