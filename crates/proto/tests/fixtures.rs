use std::path::Path;

use aplix_proto::{
    ChatOptions, FixtureProvider, ModelRef, Provider, ProviderEvent, Request, Role, StopReason,
    Turn,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn request() -> Request {
    Request {
        system: vec![],
        tools: vec![],
        turns: vec![Turn::text(Role::User, "lis a et b")],
        model: ModelRef {
            provider: "fixture".into(),
            model: "fixture".into(),
        },
        options: ChatOptions::default(),
    }
}

async fn replay(path: &Path) -> Vec<ProviderEvent> {
    let provider = FixtureProvider::from_file(path).unwrap_or_else(|e| panic!("{e}"));
    let (tx, mut rx) = mpsc::channel(32);
    provider
        .stream(request(), tx, CancellationToken::new())
        .await
        .expect("replay");
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    events
}

/// Each protocol directory replays the same normalized cases with no network:
/// text, two tool calls, a signed reasoning and usage.
#[tokio::test]
async fn every_protocol_fixture_replays_a_complete_stream() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for protocol in ["openai", "openai_resp", "anthropic", "gemini"] {
        let events = replay(&root.join(protocol).join("stream.json")).await;
        assert!(events.len() >= 6, "{protocol}: {events:?}");

        let text: String = events
            .iter()
            .filter_map(|event| match event {
                ProviderEvent::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Je lis les deux fichiers.", "{protocol}");

        let reasoning = events.iter().find_map(|event| match event {
            ProviderEvent::Reasoning { signature, .. } => signature.clone(),
            _ => None,
        });
        assert_eq!(reasoning.as_deref(), Some("sig-42"), "{protocol}");

        let calls = events
            .iter()
            .filter(|event| matches!(event, ProviderEvent::ToolCall { .. }))
            .count();
        assert_eq!(calls, 2, "{protocol}");

        let usage = events.iter().find_map(|event| match event {
            ProviderEvent::Usage(usage) => Some(*usage),
            _ => None,
        });
        assert_eq!(usage.map(|u| u.cached), Some(900), "{protocol}");

        assert!(
            matches!(
                events.last(),
                Some(ProviderEvent::Done {
                    stop: StopReason::ToolUse
                })
            ),
            "{protocol}"
        );
    }
}

/// A truncated stream still ends cleanly: the engine sees a normal end.
#[tokio::test]
async fn truncated_fixtures_end_without_a_done_event() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for protocol in ["openai", "openai_resp", "anthropic", "gemini"] {
        let events = replay(&root.join(protocol).join("truncated.json")).await;
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, ProviderEvent::Done { .. }))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ProviderEvent::Text { .. }))
        );
    }
}

/// A stream recorded once from a real OpenAI-compatible endpoint, replayed
/// offline. Regenerate it with `APLIX_RECORD_FIXTURE=… aplix -p …`.
#[tokio::test]
async fn replays_a_recorded_live_stream() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/openai/recorded-live.json");
    let events = replay(&path).await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ProviderEvent::Text { text } if !text.is_empty()))
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ProviderEvent::Usage(_)))
    );
}

/// Real captures from an OpenAI-compatible gateway speaking three protocols.
/// Each one contains at least one tool call; replaying needs no network.
#[tokio::test]
async fn replays_recorded_tool_streams_for_every_supported_protocol() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for protocol in ["openai", "anthropic", "openai_resp"] {
        let events = replay(&root.join(protocol).join("recorded-tools.json")).await;
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ProviderEvent::ToolCall { .. })),
            "{protocol}: no tool call in the recording"
        );
        assert!(
            matches!(events.last(), Some(ProviderEvent::Done { .. })),
            "{protocol}: no done event"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ProviderEvent::Usage(_))),
            "{protocol}: usage was not captured"
        );
    }
}
