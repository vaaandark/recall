use recall_core::{IndexDb, SearchRequest, SyncEngine};
use recall_protocol::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

struct MockProvider {
    sessions: Vec<SessionMeta>,
    turns: BTreeMap<String, Vec<Turn>>,
}

impl SessionProvider for MockProvider {
    fn manifest(&self) -> ProviderManifest {
        ProviderManifest {
            id: "mock".to_string(),
            display_name: "Mock IDE".to_string(),
            version: "0.1.0".to_string(),
            surfaces: vec![ClientSurface::Ide, ClientSurface::Cli],
            capabilities: vec![Capability::ArchivedSessions, Capability::Resume],
            is_external: false,
        }
    }

    fn detect(&self, _override_roots: &[PathBuf]) -> DetectResult {
        DetectResult {
            available: true,
            roots: Vec::new(),
            detail: "mock".to_string(),
        }
    }

    fn list_changes(&self, _cursor: Option<&SyncCursor>) -> anyhow::Result<ChangeSet> {
        Ok(ChangeSet {
            upserted: self.sessions.clone(),
            deleted_uids: Vec::new(),
            next_cursor: SyncCursor {
                value: "1".to_string(),
                updated_at_ms: 1_700_000_000_000,
            },
        })
    }

    fn fetch_turns(
        &self,
        locator: &SessionLocator,
        _from_turn: Option<u32>,
    ) -> anyhow::Result<Vec<Turn>> {
        let key = locator.key.clone().unwrap_or_default();
        Ok(self.turns.get(&key).cloned().unwrap_or_default())
    }

    fn watch_targets(&self) -> Vec<WatchSpec> {
        Vec::new()
    }
}

fn temp_db_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("recall-test-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("index.db")
}

#[test]
fn test_sync_incremental_and_filtered_search() {
    let db_path = temp_db_path("sync-search");
    let mut db = IndexDb::open(&db_path).unwrap();

    let s1 = SessionMeta {
        uid: "mock:sess-1".into(),
        provider_id: "mock".into(),
        native_id: "sess-1".into(),
        client_surface: ClientSurface::Cli,
        parent_uid: None,
        is_subagent: false,
        title: "Debug Redis Connection Pool Timeout".into(),
        preview: "Investigating MaxIdleConns exhaustion".into(),
        workspace_path: "/Users/dev/my-service".into(),
        git_branch: "fix/redis-pool".into(),
        model: "gpt-5".into(),
        agent_name: String::new(),
        is_archived: true,
        archived_at_ms: Some(1_700_000_000_000),
        is_pinned: false,
        tags: vec!["redis".into()],
        created_at_ms: 1_700_000_000_000,
        updated_at_ms: 1_700_000_100_000,
        message_count: 2,
        locator: SessionLocator {
            kind: "mock".into(),
            primary_path: String::new(),
            secondary_path: None,
            key: Some("sess-1".into()),
            extra: BTreeMap::new(),
        },
        watermark: "v1".into(),
        capabilities: vec![Capability::ArchivedSessions, Capability::Resume],
    };

    let s2 = SessionMeta {
        uid: "mock:sess-2".into(),
        provider_id: "mock".into(),
        native_id: "sess-2".into(),
        client_surface: ClientSurface::Subagent,
        parent_uid: Some("mock:sess-1".into()),
        is_subagent: true,
        title: "Subagent log inspection".into(),
        preview: "Checking worker metrics".into(),
        workspace_path: "/Users/dev/other-repo".into(),
        git_branch: "main".into(),
        model: "gpt-5".into(),
        agent_name: "inspector".into(),
        is_archived: false,
        archived_at_ms: None,
        is_pinned: false,
        tags: Vec::new(),
        created_at_ms: 1_700_000_200_000,
        updated_at_ms: 1_700_000_300_000,
        message_count: 1,
        locator: SessionLocator {
            kind: "mock".into(),
            primary_path: String::new(),
            secondary_path: None,
            key: Some("sess-2".into()),
            extra: BTreeMap::new(),
        },
        watermark: "v1".into(),
        capabilities: vec![Capability::Subagents],
    };

    let mut turns = BTreeMap::new();
    turns.insert(
        "sess-1".into(),
        vec![
            Turn {
                turn_index: 1,
                role: TurnRole::User,
                timestamp_ms: 1_700_000_000_000,
                text: "Why does ConnectionPoolManager hit Redis i/o timeout under load?".into(),
                tool_calls: Vec::new(),
                files: vec!["pkg/redis/client.go".into()],
            },
            Turn {
                turn_index: 2,
                role: TurnRole::Assistant,
                timestamp_ms: 1_700_000_050_000,
                text: "Root cause: MaxIdleConns was set to 2 while burst concurrency exceeded 64."
                    .into(),
                tool_calls: Vec::new(),
                files: vec!["pkg/redis/client.go".into()],
            },
        ],
    );
    turns.insert(
        "sess-2".into(),
        vec![Turn {
            turn_index: 1,
            role: TurnRole::Assistant,
            timestamp_ms: 1_700_000_250_000,
            text: "Metrics look healthy after pool resize.".into(),
            tool_calls: Vec::new(),
            files: Vec::new(),
        }],
    );

    let provider: Arc<dyn SessionProvider> = Arc::new(MockProvider {
        sessions: vec![s1, s2],
        turns,
    });

    // First sync writes both sessions
    let rep1 = SyncEngine::sync_providers(&mut db, std::slice::from_ref(&provider), false).unwrap();
    assert_eq!(rep1.total_updated, 2);
    assert!(rep1.total_chunks >= 2);

    // Second incremental sync skips both unchanged sessions via watermark
    let rep2 = SyncEngine::sync_providers(&mut db, std::slice::from_ref(&provider), false).unwrap();
    assert_eq!(rep2.total_updated, 0);
    assert_eq!(rep2.providers[0].skipped_unchanged, 2);

    // CamelCase identifier sub-token search + archived filter
    let hits = db
        .search(&SearchRequest {
            query: "@archived idle conns".into(),
            limit: 10,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].session.uid, "mock:sess-1");
    assert!(hits[0].session.is_archived);

    // Exclude subagents filter
    let non_sub = db
        .search(&SearchRequest {
            query: "no:subagent".into(),
            limit: 10,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(non_sub.len(), 1);
    assert_eq!(non_sub[0].session.uid, "mock:sess-1");

    // Deletion removes session & FTS entries cleanly
    db.delete_sessions(&["mock:sess-1".into()]).unwrap();
    let after_del = db
        .search(&SearchRequest {
            query: "MaxIdleConns".into(),
            limit: 10,
            ..Default::default()
        })
        .unwrap();
    assert!(after_del.is_empty());

    let _ = std::fs::remove_dir_all(db_path.parent().unwrap());
}

#[test]
fn test_active_sessions_outrank_archived_sessions() {
    let db_path = temp_db_path("active-priority");
    let mut db = IndexDb::open(&db_path).unwrap();

    let make_sess = |id: &str, archived: bool, updated_ms: i64| SessionMeta {
        uid: format!("mock:{}", id),
        provider_id: "mock".into(),
        native_id: id.into(),
        client_surface: ClientSurface::Ide,
        parent_uid: None,
        is_subagent: false,
        title: "Sidecar Canary Rollout Plan".into(),
        preview: "Sidecar rollout notes".into(),
        workspace_path: "/Users/dev/demo".into(),
        git_branch: "main".into(),
        model: "gpt-5".into(),
        agent_name: String::new(),
        is_archived: archived,
        archived_at_ms: if archived { Some(updated_ms) } else { None },
        is_pinned: false,
        tags: Vec::new(),
        created_at_ms: updated_ms,
        updated_at_ms: updated_ms,
        message_count: 1,
        locator: SessionLocator {
            kind: "mock".into(),
            primary_path: String::new(),
            secondary_path: None,
            key: Some(id.into()),
            extra: BTreeMap::new(),
        },
        watermark: "v1".into(),
        capabilities: vec![Capability::ArchivedSessions],
    };

    // Archived session is slightly newer than active session, with identical content.
    let archived_sess = make_sess("archived-1", true, 1_700_000_500_000);
    let active_sess = make_sess("active-1", false, 1_700_000_400_000);

    let mut turns = BTreeMap::new();
    for key in ["archived-1", "active-1"] {
        turns.insert(
            key.into(),
            vec![Turn {
                turn_index: 1,
                role: TurnRole::Assistant,
                timestamp_ms: 1_700_000_400_000,
                text: "Sidecar canary rollout checklist and dual-track config.".into(),
                tool_calls: Vec::new(),
                files: Vec::new(),
            }],
        );
    }

    let provider: Arc<dyn SessionProvider> = Arc::new(MockProvider {
        sessions: vec![archived_sess, active_sess],
        turns,
    });
    SyncEngine::sync_providers(&mut db, std::slice::from_ref(&provider), false).unwrap();

    // Recent list puts active sessions ahead of archived sessions.
    let recent = db
        .search(&SearchRequest {
            query: String::new(),
            limit: 10,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(recent[0].session.uid, "mock:active-1");
    assert_eq!(recent[1].session.uid, "mock:archived-1");

    // Lexical search boosts active sessions over equally-matching archived sessions.
    let hits = db
        .search(&SearchRequest {
            query: "sidecar canary".into(),
            limit: 10,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(hits[0].session.uid, "mock:active-1");
    assert!(!hits[0].session.is_archived);

    let _ = std::fs::remove_dir_all(db_path.parent().unwrap());
}
