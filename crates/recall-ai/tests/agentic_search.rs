use recall_ai::{AgenticSearcher, AskEvent, AskOptions};
use recall_core::{IndexDb, RecallConfig, SyncEngine};
use recall_protocol::*;
use recall_providers::ProviderRegistry;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct SeedProvider;

impl SessionProvider for SeedProvider {
    fn manifest(&self) -> ProviderManifest {
        ProviderManifest {
            id: "codex".into(),
            display_name: "Codex".into(),
            version: "0.1.0".into(),
            surfaces: vec![ClientSurface::Cli],
            capabilities: vec![Capability::ArchivedSessions],
            is_external: false,
        }
    }
    fn detect(&self, _: &[PathBuf]) -> DetectResult {
        DetectResult {
            available: true,
            roots: Vec::new(),
            detail: "seed".into(),
        }
    }
    fn list_changes(&self, _: Option<&SyncCursor>) -> anyhow::Result<ChangeSet> {
        Ok(ChangeSet {
            upserted: vec![
                SessionMeta {
                    uid: "codex:t1".into(),
                    provider_id: "codex".into(),
                    native_id: "t1".into(),
                    client_surface: ClientSurface::Cli,
                    parent_uid: None,
                    is_subagent: false,
                    title: "Fix TLS certificate rotation".into(),
                    preview: "Rotated CA bundle".into(),
                    workspace_path: "/tmp/public-app".into(),
                    git_branch: "main".into(),
                    model: "gpt-5".into(),
                    agent_name: String::new(),
                    is_archived: true,
                    archived_at_ms: Some(1_796_000_000_000),
                    is_pinned: false,
                    tags: Vec::new(),
                    created_at_ms: 1_796_000_000_000,
                    updated_at_ms: 1_796_000_100_000,
                    message_count: 1,
                    locator: SessionLocator {
                        kind: "mem".into(),
                        primary_path: String::new(),
                        secondary_path: None,
                        key: Some("t1".into()),
                        extra: BTreeMap::new(),
                    },
                    watermark: "w1".into(),
                    capabilities: Vec::new(),
                },
                SessionMeta {
                    uid: "codex:secret-ws".into(),
                    provider_id: "codex".into(),
                    native_id: "secret-ws".into(),
                    client_surface: ClientSurface::Cli,
                    parent_uid: None,
                    is_subagent: false,
                    title: "TLS secret repo".into(),
                    preview: "Should be ignored".into(),
                    workspace_path: "/tmp/private-vault".into(),
                    git_branch: "main".into(),
                    model: "gpt-5".into(),
                    agent_name: String::new(),
                    is_archived: false,
                    archived_at_ms: None,
                    is_pinned: false,
                    tags: Vec::new(),
                    created_at_ms: 1_796_000_000_000,
                    updated_at_ms: 1_796_000_200_000,
                    message_count: 1,
                    locator: SessionLocator {
                        kind: "mem".into(),
                        primary_path: String::new(),
                        secondary_path: None,
                        key: Some("secret-ws".into()),
                        extra: BTreeMap::new(),
                    },
                    watermark: "w1".into(),
                    capabilities: Vec::new(),
                },
            ],
            deleted_uids: Vec::new(),
            next_cursor: SyncCursor::default(),
        })
    }
    fn fetch_turns(&self, loc: &SessionLocator, _: Option<u32>) -> anyhow::Result<Vec<Turn>> {
        if loc.key.as_deref() == Some("t1") {
            Ok(vec![Turn {
                turn_index: 1,
                role: TurnRole::Assistant,
                timestamp_ms: 1_796_000_050_000,
                text: "Root cause was expired intermediate CA; test key sk-secret1234567890abcdef1234 was removed.".into(),
                tool_calls: Vec::new(),
                files: Vec::new(),
            }])
        } else {
            Ok(vec![Turn {
                turn_index: 1,
                role: TurnRole::Assistant,
                timestamp_ms: 1_796_000_150_000,
                text: "Private vault TLS notes.".into(),
                tool_calls: Vec::new(),
                files: Vec::new(),
            }])
        }
    }
    fn watch_targets(&self) -> Vec<WatchSpec> {
        Vec::new()
    }
}

#[tokio::test]
async fn test_agentic_search_tool_loop_redaction_and_ignore() {
    let dir = std::env::temp_dir().join(format!("recall-ai-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("index.db");

    {
        let mut db = IndexDb::open(&db_path).unwrap();
        let seed: Arc<dyn SessionProvider> = Arc::new(SeedProvider);
        SyncEngine::sync_providers(&mut db, &[seed], false).unwrap();
    }

    // Mock OpenAI-compatible server validating redaction & ignore rules
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let step_counter = Arc::new(AtomicUsize::new(0));
    let saw_redacted = Arc::new(AtomicUsize::new(0));
    let saw_ignored = Arc::new(AtomicUsize::new(0));

    let sc = step_counter.clone();
    let sr = saw_redacted.clone();
    let si = saw_ignored.clone();

    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let n = sock.read(&mut buf).await.unwrap();
            let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
            let body_str = req_str.split("\r\n\r\n").nth(1).unwrap_or("");
            if body_str.contains("[REDACTED_API_KEY]")
                && !body_str.contains("sk-secret1234567890abcdef1234")
            {
                sr.fetch_add(1, Ordering::Relaxed);
            }
            if body_str.contains("private-vault") {
                si.fetch_add(1, Ordering::Relaxed);
            }

            let call_num = sc.fetch_add(1, Ordering::Relaxed);
            let payload: Value = if call_num == 0 {
                json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": null,
                            "tool_calls": [{
                                "id": "call_1",
                                "type": "function",
                                "function": {
                                    "name": "search_sessions",
                                    "arguments": "{\"queries\":[\"TLS\",\"CA\"]}"
                                }
                            }]
                        }
                    }]
                })
            } else {
                json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": "The TLS failure was caused by an expired intermediate CA [codex · Fix TLS certificate rotation · Turn #1]."
                        }
                    }]
                })
            };

            let body = serde_json::to_string(&payload).unwrap();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        }
    });

    let mut cfg = RecallConfig::default();
    cfg.llm.api_base = format!("http://{}/v1", addr);
    cfg.llm.api_key = "test-key".into();
    cfg.llm.model = "mock-model".into();
    cfg.llm.redact_before_send = true;
    cfg.ai_ignore_workspaces = vec!["private-vault".into()];

    let registry = ProviderRegistry::load(&cfg);
    let searcher = AgenticSearcher::new(cfg);

    let mut events = Vec::new();
    let resp = searcher
        .ask(
            &db_path,
            &registry,
            &AskOptions {
                question: "Why did TLS fail?".into(),
                ..Default::default()
            },
            |ev| events.push(ev),
        )
        .await
        .unwrap();

    server.await.unwrap();

    assert!(resp.answer.contains("expired intermediate CA"));
    assert_eq!(resp.citations.len(), 1);
    assert_eq!(resp.citations[0].uid, "codex:t1");
    assert!(saw_redacted.load(Ordering::Relaxed) >= 1);
    assert_eq!(saw_ignored.load(Ordering::Relaxed), 0);
    assert!(events
        .iter()
        .any(|e| matches!(e, AskEvent::ToolCall { name, .. } if name == "search_sessions")));

    let _ = std::fs::remove_dir_all(&dir);
}
