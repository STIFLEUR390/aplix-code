//! IR, providers and the wire mapping. The only crate allowed to know a
//! vendor protocol.

pub mod estimate;
pub mod factory;
pub mod fixture;
pub mod genai;
pub mod harness;
pub mod ir;
pub mod mock;
pub mod provider;

pub use estimate::EstimatingProvider;
pub use factory::{ProviderSettings, build as build_provider};
pub use fixture::{Fixture, FixtureProvider, RecordingProvider};
pub use genai::{GenaiProvider, Protocol};
pub use harness::{CallFormat, Harness};
pub use ir::{
    Block, ChatOptions, Effect, ModelRef, Request, Role, StopReason, ToolSpec, Turn, Usage,
};
pub use mock::{MockProvider, MockScript, MockStep, MockToolCall};
pub use provider::{Provider, ProviderError, ProviderEvent, SharedProvider};
