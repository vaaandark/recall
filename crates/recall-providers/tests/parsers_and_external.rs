use recall_protocol::*;
use recall_providers::antigravity::AntigravityProvider;
use recall_providers::codex::CodexProvider;
use recall_providers::cursor::CursorProvider;
use recall_providers::external::ExternalProvider;
use recall_providers::opencode::OpenCodeProvider;
use rusqlite::Connection;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

fn make_temp_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("recall-prov-test-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn test_codex_zstd_archived_rollout_and_actions() {
    let root = make_temp_dir("codex");
    let archived_dir = root.join("archived_sessions");
    fs::create_dir_all(&archived_dir).unwrap();

    let rollout_path = archived_dir.join("rollout-2026-12-01T10-00-00-thread-abc-123.jsonl.zst");
    let jsonl = concat!(
        "{\"timestamp\":\"2026-12-01T10:00:00Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Fix flaky test in worker pool\"}]}}\n",
        "{\"timestamp\":\"2026-12-01T10:00:05Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Replaced sleep with channel barrier.\"}]}}\n"
    );
    {
        let f = fs::File::create(&rollout_path).unwrap();
        let mut enc = zstd::stream::write::Encoder::new(f, 3).unwrap();
        enc.write_all(jsonl.as_bytes()).unwrap();
        enc.finish().unwrap();
    }

    // Create minimal state_5.sqlite
    let state_db = root.join("state_5.sqlite");
    let conn = Connection::open(&state_db).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE threads (
            id TEXT PRIMARY KEY,
            rollout_path TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            created_at_ms INTEGER,
            updated_at_ms INTEGER,
            source TEXT NOT NULL,
            cwd TEXT NOT NULL,
            title TEXT NOT NULL,
            first_user_message TEXT NOT NULL DEFAULT '',
            archived INTEGER NOT NULL DEFAULT 0,
            archived_at INTEGER,
            git_branch TEXT,
            model TEXT,
            name TEXT,
            is_pinned INTEGER NOT NULL DEFAULT 0,
            preview TEXT NOT NULL DEFAULT '',
            agent_nickname TEXT
        );
        "#,
    )
    .unwrap();
    conn.execute(
        "INSERT INTO threads(id, rollout_path, created_at, updated_at, created_at_ms, updated_at_ms, source, cwd, title, archived, git_branch, model)
         VALUES (?1, ?2, 1796000000, 1796000100, 1796000000000, 1796000100000, 'cli', '/tmp/myrepo', 'Fix flaky worker test', 1, 'main', 'gpt-5')",
        rusqlite::params!["thread-abc-123", rollout_path.to_string_lossy().to_string()],
    )
    .unwrap();
    drop(conn);

    let prov = CodexProvider::new(vec![root.clone()]);
    assert!(prov.detect(&[]).available);

    let changes = prov.list_changes(None).unwrap();
    assert_eq!(changes.upserted.len(), 1);
    let sess = &changes.upserted[0];
    assert!(sess.is_archived);
    assert_eq!(sess.client_surface, ClientSurface::Cli);
    assert_eq!(sess.title, "Fix flaky worker test");

    let turns = prov.fetch_turns(&sess.locator, None).unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].role, TurnRole::User);
    assert!(turns[1].text.contains("channel barrier"));

    let actions = prov.list_actions(sess);
    assert!(actions.iter().any(|a| a.id == "resume_cli" && a.is_primary));
    assert!(actions.iter().any(|a| {
        a.id == "open_app"
            && matches!(&a.spec, ActionSpec::OpenUrl { url, .. } if url == "codex://threads/thread-abc-123")
    }));
    assert!(actions.iter().any(|a| a.id == "reveal_source"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_antigravity_pbtxt_and_transcript_and_actions() {
    let root = make_temp_dir("agy");
    let ann_dir = root.join("annotations");
    let brain_logs = root.join("brain/conv-1/.system_generated/logs");
    fs::create_dir_all(&ann_dir).unwrap();
    fs::create_dir_all(&brain_logs).unwrap();

    // Single-line protobuf text format as produced by Antigravity
    fs::write(
        ann_dir.join("conv-1.pbtxt"),
        r#"title:"Clean Archived Session Title"  archived:true  pinned:true  last_user_view_time:{seconds:1798144759}"#,
    )
    .unwrap();

    fs::write(
        brain_logs.join("transcript.jsonl"),
        concat!(
            "{\"step_index\":1,\"type\":\"USER_INPUT\",\"created_at\":\"2026-12-20T10:00:00Z\",\"content\":\"How do we tune pool sizing?\"}\n",
            "{\"step_index\":2,\"type\":\"PLANNER_RESPONSE\",\"created_at\":\"2026-12-20T10:00:10Z\",\"response\":\"Increase MaxOpenConns to 64.\"}\n"
        ),
    )
    .unwrap();

    let db_path = root.join("conversation_summaries.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE conversation_summaries (
            conversation_id TEXT PRIMARY KEY,
            title TEXT NOT NULL DEFAULT '',
            preview TEXT NOT NULL DEFAULT '',
            step_count INTEGER NOT NULL DEFAULT 0,
            last_modified_time DATETIME NOT NULL,
            workspace_uris TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT '',
            agent_name TEXT NOT NULL DEFAULT '',
            parent_conversation_id TEXT NOT NULL DEFAULT '',
            last_user_input_time DATETIME NOT NULL
        );
        INSERT INTO conversation_summaries VALUES (
            'conv-1', 'Fallback Title', 'Preview text', 2,
            '2026-12-20T10:00:10Z', '["file:///tmp/workspace"]',
            'CORTEX_TRAJECTORY_SOURCE_CLI', '', '', '2026-12-20T10:00:00Z'
        );
        "#,
    )
    .unwrap();
    drop(conn);

    let prov = AntigravityProvider::new(vec![root.clone()]);
    let changes = prov.list_changes(None).unwrap();
    assert_eq!(changes.upserted.len(), 1);
    let sess = &changes.upserted[0];
    assert_eq!(sess.title, "Clean Archived Session Title");
    assert!(sess.is_archived);
    assert!(sess.is_pinned);
    assert_eq!(sess.client_surface, ClientSurface::Cli);
    assert_eq!(sess.workspace_path, "/tmp/workspace");

    let turns = prov.fetch_turns(&sess.locator, None).unwrap();
    assert_eq!(turns.len(), 2);
    assert!(turns[1].text.contains("MaxOpenConns"));

    let actions = prov.list_actions(sess);
    assert_eq!(actions[0].id, "resume_cli");
    assert!(actions[0].description.contains("agy --resume conv-1"));
    assert!(actions.iter().any(|a| {
        a.id == "open_app"
            && matches!(
                &a.spec,
                ActionSpec::OpenPath {
                    clipboard_hint: Some(hint),
                    ..
                } if hint == "Clean Archived Session Title"
            )
    }));

    // App (GUI) sessions must NOT offer `agy --resume` since CLI cannot load GUI trajectories
    let mut app_sess = sess.clone();
    app_sess.client_surface = ClientSurface::App;
    let app_actions = prov.list_actions(&app_sess);
    assert_eq!(app_actions[0].id, "open_app");
    assert!(app_actions[0].is_primary);
    assert!(!app_actions.iter().any(|a| a.id == "resume_cli"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_opencode_v2_schema_and_actions() {
    let root = make_temp_dir("opencode");
    let db_path = root.join("opencode.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE session_v2 (
            id TEXT PRIMARY KEY,
            parent_id TEXT,
            directory TEXT NOT NULL,
            title TEXT,
            agent TEXT,
            model TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            time_archived INTEGER
        );
        CREATE TABLE session_message (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            type TEXT NOT NULL,
            seq INTEGER NOT NULL,
            time_created INTEGER NOT NULL,
            data TEXT NOT NULL
        );
        CREATE TABLE session_part (
            message_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL,
            type TEXT NOT NULL,
            data TEXT NOT NULL
        );
        INSERT INTO session_v2 VALUES ('oc-1', NULL, '/tmp/proj', 'Refactor API', 'build', 'claude', 1796000000000, 1796000200000, 1796000300000);
        INSERT INTO session_message VALUES ('m1', 'oc-1', 'user', 1, 1796000000000, '{"text":"Clean up handler errors"}');
        INSERT INTO session_message VALUES ('m2', 'oc-1', 'assistant', 2, 1796000100000, '{"content":[{"type":"text","text":"Unified error mapping in middleware."}]}');
        "#,
    )
    .unwrap();
    drop(conn);

    let prov = OpenCodeProvider::new(vec![db_path.clone()]);
    let changes = prov.list_changes(None).unwrap();
    assert_eq!(changes.upserted.len(), 1);
    let sess = &changes.upserted[0];
    assert!(sess.is_archived);
    assert_eq!(sess.title, "Refactor API");

    let turns = prov.fetch_turns(&sess.locator, None).unwrap();
    assert_eq!(turns.len(), 2);
    assert!(turns[1].text.contains("Unified error mapping"));

    let actions = prov.list_actions(sess);
    assert_eq!(actions[0].id, "resume_cli");
    assert!(actions[0].description.contains("opencode -s oc-1"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn test_cursor_actions_surface_order() {
    let prov = CursorProvider::new(Vec::new());
    let ide_sess = SessionMeta {
        uid: "cursor:abc".into(),
        provider_id: "cursor".into(),
        native_id: "abc".into(),
        client_surface: ClientSurface::Ide,
        parent_uid: None,
        is_subagent: false,
        title: "Auth refactor".into(),
        preview: String::new(),
        workspace_path: "/tmp/app".into(),
        git_branch: String::new(),
        model: String::new(),
        agent_name: String::new(),
        is_archived: true,
        archived_at_ms: None,
        is_pinned: false,
        tags: Vec::new(),
        created_at_ms: 0,
        updated_at_ms: 0,
        message_count: 0,
        locator: SessionLocator {
            kind: "cursor_vscdb".into(),
            primary_path: String::new(),
            secondary_path: None,
            key: Some("abc".into()),
            extra: Default::default(),
        },
        watermark: "1".into(),
        capabilities: Vec::new(),
    };
    let ide_actions = prov.list_actions(&ide_sess);
    assert_eq!(ide_actions[0].id, "open_ide");
    assert!(matches!(
        &ide_actions[0].spec,
        ActionSpec::OpenUrl { url, .. } if url == "cursor://anysphere.cursor-deeplink/agent?id=abc"
    ));
    assert!(!ide_actions.iter().any(|a| a.id == "resume_cli"));
    assert!(ide_actions.iter().any(|a| a.id == "open_workspace"));

    let mut cli_sess = ide_sess;
    cli_sess.client_surface = ClientSurface::Cli;
    let cli_actions = prov.list_actions(&cli_sess);
    assert_eq!(cli_actions[0].id, "resume_cli");
    assert!(!cli_actions.iter().any(|a| a.id == "open_ide"));
}

#[test]
fn test_external_jsonrpc_provider_roundtrip() {
    let dir = make_temp_dir("ext-plugin");
    fs::write(
        dir.join("provider.json"),
        r#"{
  "protocol_version": "1.0",
  "id": "demo-ide",
  "display_name": "Demo External IDE",
  "version": "0.1.0",
  "command": ["python3", "./adapter.py"],
  "surfaces": ["cli"],
  "capabilities": ["resume"]
}"#,
    )
    .unwrap();

    fs::write(
        dir.join("adapter.py"),
        r#"import json, sys
req = json.loads(sys.stdin.readline())
m = req["method"]
if m == "detect":
    res = {"available": True, "roots": ["/tmp"], "detail": "ok"}
elif m == "list_changes":
    res = {
        "upserted": [{
            "uid": "demo-ide:s1",
            "provider_id": "demo-ide",
            "native_id": "s1",
            "client_surface": "cli",
            "title": "External Session",
            "preview": "Hello",
            "workspace_path": "/tmp/ws",
            "is_archived": True,
            "created_at_ms": 1000,
            "updated_at_ms": 2000,
            "locator": {"kind": "mem", "primary_path": "/tmp/s1"},
            "watermark": "w1"
        }],
        "deleted_uids": [],
        "next_cursor": {"value": "2000", "updated_at_ms": 2000}
    }
elif m == "fetch_turns":
    res = [{"turn_index": 1, "role": "user", "timestamp_ms": 1000, "text": "Hello external plugin"}]
elif m == "build_resume_action":
    res = {"kind": "copy_text", "text": "demo resume s1", "display": "Copy demo resume command"}
else:
    res = []
print(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": res}))
"#,
    )
    .unwrap();

    let ext = ExternalProvider::load_from_dir(&dir).unwrap();
    assert!(ext.manifest().is_external);
    assert!(ext.detect(&[]).available);

    let changes = ext.list_changes(None).unwrap();
    assert_eq!(changes.upserted.len(), 1);
    assert!(changes.upserted[0].is_archived);

    let turns = ext.fetch_turns(&changes.upserted[0].locator, None).unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].text, "Hello external plugin");

    let actions = ext.list_actions(&changes.upserted[0]);
    assert_eq!(actions.len(), 1);

    let _ = fs::remove_dir_all(&dir);
}
