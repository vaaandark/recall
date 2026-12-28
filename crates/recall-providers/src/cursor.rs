use crate::sqlite_util::{open_readonly, parse_timestamp_to_ms, table_exists};
use anyhow::Result;
use chrono::Utc;
use recall_protocol::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use tracing::debug;

pub struct CursorProvider {
    custom_roots: Vec<PathBuf>,
}

impl CursorProvider {
    pub fn new(custom_roots: Vec<PathBuf>) -> Self {
        Self { custom_roots }
    }

    fn home_dir() -> PathBuf {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
    }

    fn state_db_path(&self) -> PathBuf {
        for r in &self.custom_roots {
            let p = r.join("state.vscdb");
            if p.exists() {
                return p;
            }
            if r.is_file() && r.file_name().and_then(|n| n.to_str()) == Some("state.vscdb") {
                return r.clone();
            }
        }
        #[cfg(target_os = "macos")]
        {
            Self::home_dir()
                .join("Library/Application Support/Cursor/User/globalStorage/state.vscdb")
        }
        #[cfg(not(target_os = "macos"))]
        {
            dirs::config_dir()
                .unwrap_or_else(Self::home_dir)
                .join("Cursor/User/globalStorage/state.vscdb")
        }
    }

    fn workspace_storage_dir(&self) -> PathBuf {
        #[cfg(target_os = "macos")]
        {
            Self::home_dir().join("Library/Application Support/Cursor/User/workspaceStorage")
        }
        #[cfg(not(target_os = "macos"))]
        {
            dirs::config_dir()
                .unwrap_or_else(Self::home_dir)
                .join("Cursor/User/workspaceStorage")
        }
    }

    fn projects_dir(&self) -> PathBuf {
        Self::home_dir().join(".cursor/projects")
    }

    fn cli_chats_dir(&self) -> PathBuf {
        Self::home_dir().join(".cursor/chats")
    }

    fn load_workspace_map(&self) -> HashMap<String, String> {
        let mut map = HashMap::new();
        let dir = self.workspace_storage_dir();
        let Ok(entries) = fs::read_dir(&dir) else {
            return map;
        };
        for entry in entries.flatten() {
            let ws_id = entry.file_name().to_string_lossy().to_string();
            let ws_json = entry.path().join("workspace.json");
            if let Ok(content) = fs::read_to_string(&ws_json) {
                if let Ok(v) = serde_json::from_str::<Value>(&content) {
                    let raw = v
                        .get("folder")
                        .or_else(|| v.get("workspace"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    if !raw.is_empty() {
                        let cleaned = decode_file_uri(raw);
                        map.insert(ws_id, cleaned);
                    }
                }
            }
        }
        map
    }

    /// Map `<composer_uuid>` -> `(transcript_jsonl_path, decoded_project_hint, is_subagent, parent_uuid)`.
    fn index_transcript_files(&self) -> HashMap<String, (PathBuf, String, bool, Option<String>)> {
        let mut map = HashMap::new();
        let root = self.projects_dir();
        let Ok(projects) = fs::read_dir(&root) else {
            return map;
        };
        for proj_entry in projects.flatten() {
            let proj_path = proj_entry.path();
            if !proj_path.is_dir() {
                continue;
            }
            let proj_name = proj_entry.file_name().to_string_lossy().to_string();
            let transcripts_dir = proj_path.join("agent-transcripts");
            let Ok(sessions) = fs::read_dir(&transcripts_dir) else {
                continue;
            };
            for sess_entry in sessions.flatten() {
                let sp = sess_entry.path();
                if sp.is_dir() {
                    let id = sess_entry.file_name().to_string_lossy().to_string();
                    let main_jsonl = sp.join(format!("{}.jsonl", id));
                    if main_jsonl.is_file() {
                        map.insert(id.clone(), (main_jsonl, proj_name.clone(), false, None));
                    }
                    let sub_dir = sp.join("subagents");
                    if let Ok(subs) = fs::read_dir(&sub_dir) {
                        for sub in subs.flatten() {
                            let sub_path = sub.path();
                            if sub_path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                                if let Some(stem) = sub_path.file_stem().and_then(|s| s.to_str()) {
                                    map.insert(
                                        stem.to_string(),
                                        (sub_path, proj_name.clone(), true, Some(id.clone())),
                                    );
                                }
                            }
                        }
                    }
                } else if sp.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                    if let Some(stem) = sp.file_stem().and_then(|s| s.to_str()) {
                        map.insert(stem.to_string(), (sp, proj_name.clone(), false, None));
                    }
                }
            }
        }
        map
    }
}

impl SessionProvider for CursorProvider {
    fn manifest(&self) -> ProviderManifest {
        ProviderManifest {
            id: "cursor".to_string(),
            display_name: "Cursor (IDE & CLI)".to_string(),
            version: "0.1.0".to_string(),
            surfaces: vec![
                ClientSurface::Ide,
                ClientSurface::Cli,
                ClientSurface::Subagent,
            ],
            capabilities: vec![
                Capability::ArchivedSessions,
                Capability::Subagents,
                Capability::Resume,
                Capability::OpenWorkspace,
            ],
            is_external: false,
        }
    }

    fn detect(&self, _override_roots: &[PathBuf]) -> DetectResult {
        let state_db = self.state_db_path();
        let proj_dir = self.projects_dir();
        let cli_dir = self.cli_chats_dir();
        let mut roots = Vec::new();
        if state_db.exists() {
            roots.push(state_db.clone());
        }
        if proj_dir.exists() {
            roots.push(proj_dir.clone());
        }
        if cli_dir.exists() {
            roots.push(cli_dir.clone());
        }
        let available = !roots.is_empty();
        let detail = if available {
            let db_size_mb = fs::metadata(&state_db)
                .map(|m| m.len() / (1024 * 1024))
                .unwrap_or(0);
            format!(
                "state.vscdb ({} MB), transcripts dir: {}",
                db_size_mb,
                proj_dir.exists()
            )
        } else {
            "Cursor local storage not found".to_string()
        };
        DetectResult {
            available,
            roots,
            detail,
        }
    }

    fn list_changes(&self, cursor: Option<&SyncCursor>) -> Result<ChangeSet> {
        let min_updated_ms: i64 = cursor
            .and_then(|c| c.value.parse::<i64>().ok())
            .unwrap_or(0);

        let ws_map = self.load_workspace_map();
        let transcript_map = self.index_transcript_files();
        let state_db = self.state_db_path();

        let mut upserted = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();
        let mut max_updated_ms = min_updated_ms;

        // 1. Incremental query on indexed `composerHeaders` (never full-scans 36GB cursorDiskKV!)
        if state_db.exists() {
            let conn = open_readonly(&state_db)?;
            if table_exists(&conn, "composerHeaders") {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT composerId, workspaceId, createdAt, lastUpdatedAt,
                           isArchived, isSubagent, value, subagentTypeName
                    FROM composerHeaders
                    WHERE lastUpdatedAt > ?1
                    ORDER BY lastUpdatedAt ASC
                    "#,
                )?;
                let rows = stmt.query_map([min_updated_ms], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                    ))
                })?;

                for row in rows {
                    let (
                        composer_id,
                        ws_id,
                        created_at,
                        last_updated,
                        is_archived_col,
                        is_subagent_col,
                        value_json,
                        subagent_type,
                    ) = row?;

                    let created_ms = parse_timestamp_to_ms(created_at.unwrap_or(0));
                    let updated_ms = parse_timestamp_to_ms(last_updated.unwrap_or(created_ms));
                    if updated_ms > max_updated_ms {
                        max_updated_ms = updated_ms;
                    }

                    let parsed_val: Value = value_json
                        .as_deref()
                        .and_then(|s| serde_json::from_str(s).ok())
                        .unwrap_or(Value::Null);

                    let title = parsed_val
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let subtitle = parsed_val
                        .get("subtitle")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let is_archived = is_archived_col.unwrap_or(0) != 0
                        || parsed_val
                            .get("isArchived")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                    let is_subagent = is_subagent_col.unwrap_or(0) != 0;

                    let mut workspace_path = ws_id
                        .as_deref()
                        .and_then(|id| ws_map.get(id))
                        .cloned()
                        .unwrap_or_default();

                    let (locator, parent_uid, file_mtime) =
                        if let Some((tpath, proj_hint, t_sub, parent_id)) =
                            transcript_map.get(&composer_id)
                        {
                            if workspace_path.is_empty() {
                                workspace_path = decode_cursor_project_hint(proj_hint);
                            }
                            let mtime = file_mtime_ms(tpath);
                            let loc = SessionLocator {
                                kind: "cursor_jsonl".to_string(),
                                primary_path: tpath.to_string_lossy().to_string(),
                                secondary_path: Some(state_db.to_string_lossy().to_string()),
                                key: Some(composer_id.clone()),
                                extra: BTreeMap::new(),
                            };
                            let p_uid = parent_id.as_ref().map(|p| make_uid("cursor", p));
                            (loc, if *t_sub { p_uid } else { None }, mtime)
                        } else {
                            let loc = SessionLocator {
                                kind: "cursor_vscdb".to_string(),
                                primary_path: state_db.to_string_lossy().to_string(),
                                secondary_path: None,
                                key: Some(composer_id.clone()),
                                extra: BTreeMap::new(),
                            };
                            (loc, None, 0)
                        };

                    let surface = if is_subagent {
                        ClientSurface::Subagent
                    } else {
                        ClientSurface::Ide
                    };

                    let display_title = if !title.is_empty() {
                        title
                    } else if !subtitle.is_empty() {
                        subtitle.clone()
                    } else {
                        format!(
                            "Cursor Session {}",
                            &composer_id[..composer_id.len().min(8)]
                        )
                    };

                    seen_ids.insert(composer_id.clone());
                    upserted.push(SessionMeta {
                        uid: make_uid("cursor", &composer_id),
                        provider_id: "cursor".to_string(),
                        native_id: composer_id.clone(),
                        client_surface: surface,
                        parent_uid,
                        is_subagent,
                        title: display_title,
                        preview: subtitle,
                        workspace_path,
                        git_branch: String::new(),
                        model: String::new(),
                        agent_name: subagent_type.unwrap_or_default(),
                        is_archived,
                        archived_at_ms: if is_archived { Some(updated_ms) } else { None },
                        is_pinned: false,
                        tags: Vec::new(),
                        created_at_ms: created_ms,
                        updated_at_ms: updated_ms,
                        message_count: 0,
                        locator,
                        watermark: format!(
                            "u:{}:a:{}:f:{}",
                            updated_ms, is_archived as i32, file_mtime
                        ),
                        capabilities: vec![Capability::OpenWorkspace, Capability::ArchivedSessions],
                    });
                }
            }
        }

        // 2. Include standalone agent-transcript JSONL files (including Cursor CLI / orphan transcripts)
        for (id, (path, proj_hint, is_subagent, parent_id)) in &transcript_map {
            if seen_ids.contains(id) {
                continue;
            }
            let mtime = file_mtime_ms(path);
            if mtime <= min_updated_ms {
                continue;
            }
            if mtime > max_updated_ms {
                max_updated_ms = mtime;
            }
            let workspace_path = decode_cursor_project_hint(proj_hint);
            let surface = if *is_subagent {
                ClientSurface::Subagent
            } else {
                ClientSurface::Cli
            };
            upserted.push(SessionMeta {
                uid: make_uid("cursor", id),
                provider_id: "cursor".to_string(),
                native_id: id.clone(),
                client_surface: surface,
                parent_uid: parent_id.as_ref().map(|p| make_uid("cursor", p)),
                is_subagent: *is_subagent,
                title: format!("Cursor Transcript {}", &id[..id.len().min(8)]),
                preview: String::new(),
                workspace_path,
                git_branch: String::new(),
                model: String::new(),
                agent_name: String::new(),
                is_archived: false,
                archived_at_ms: None,
                is_pinned: false,
                tags: Vec::new(),
                created_at_ms: mtime,
                updated_at_ms: mtime,
                message_count: 0,
                locator: SessionLocator {
                    kind: "cursor_jsonl".to_string(),
                    primary_path: path.to_string_lossy().to_string(),
                    secondary_path: None,
                    key: Some(id.clone()),
                    extra: BTreeMap::new(),
                },
                watermark: format!("f:{}", mtime),
                capabilities: vec![Capability::Resume, Capability::OpenWorkspace],
            });
        }

        // 3. Scan Cursor CLI `~/.cursor/chats/<hash>/<chat_id>/store.db` if present
        if let Ok(pattern_iter) = glob::glob(&format!(
            "{}/*/*/store.db",
            self.cli_chats_dir().to_string_lossy()
        )) {
            for store_path in pattern_iter.flatten() {
                let mtime = file_mtime_ms(&store_path);
                if mtime <= min_updated_ms {
                    continue;
                }
                let chat_id = store_path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or("cli-chat")
                    .to_string();
                if seen_ids.contains(&chat_id) {
                    continue;
                }
                if mtime > max_updated_ms {
                    max_updated_ms = mtime;
                }
                upserted.push(SessionMeta {
                    uid: make_uid("cursor", &chat_id),
                    provider_id: "cursor".to_string(),
                    native_id: chat_id.clone(),
                    client_surface: ClientSurface::Cli,
                    parent_uid: None,
                    is_subagent: false,
                    title: format!("Cursor CLI {}", &chat_id[..chat_id.len().min(8)]),
                    preview: String::new(),
                    workspace_path: String::new(),
                    git_branch: String::new(),
                    model: String::new(),
                    agent_name: "cursor-agent".to_string(),
                    is_archived: false,
                    archived_at_ms: None,
                    is_pinned: false,
                    tags: Vec::new(),
                    created_at_ms: mtime,
                    updated_at_ms: mtime,
                    message_count: 0,
                    locator: SessionLocator {
                        kind: "cursor_cli_store".to_string(),
                        primary_path: store_path.to_string_lossy().to_string(),
                        secondary_path: None,
                        key: Some(chat_id),
                        extra: BTreeMap::new(),
                    },
                    watermark: format!("cli:{}", mtime),
                    capabilities: vec![Capability::Resume],
                });
            }
        }

        Ok(ChangeSet {
            upserted,
            deleted_uids: Vec::new(),
            next_cursor: SyncCursor {
                value: max_updated_ms.to_string(),
                updated_at_ms: Utc::now().timestamp_millis(),
            },
        })
    }

    fn fetch_turns(&self, locator: &SessionLocator, from_turn: Option<u32>) -> Result<Vec<Turn>> {
        let start = from_turn.unwrap_or(0);
        let turns = match locator.kind.as_str() {
            "cursor_jsonl" => parse_cursor_jsonl(Path::new(&locator.primary_path))?,
            "cursor_vscdb" => {
                // Targeted single-key lookup on composerData:<id> (never full scan!)
                if let Some(id) = &locator.key {
                    parse_cursor_vscdb_single(Path::new(&locator.primary_path), id)?
                } else {
                    Vec::new()
                }
            }
            "cursor_cli_store" => parse_cursor_cli_store(Path::new(&locator.primary_path))?,
            _ => Vec::new(),
        };
        Ok(turns
            .into_iter()
            .filter(|t| t.turn_index >= start)
            .collect())
    }

    fn watch_targets(&self) -> Vec<WatchSpec> {
        let mut specs = Vec::new();
        let proj = self.projects_dir();
        if proj.exists() {
            specs.push(WatchSpec {
                path: proj,
                recursive: true,
                debounce_ms: 1500,
            });
        }
        if let Some(parent) = self.state_db_path().parent() {
            if parent.exists() {
                specs.push(WatchSpec {
                    path: parent.to_path_buf(),
                    recursive: false,
                    debounce_ms: 3000,
                });
            }
        }
        let cli = self.cli_chats_dir();
        if cli.exists() {
            specs.push(WatchSpec {
                path: cli,
                recursive: true,
                debounce_ms: 1500,
            });
        }
        specs
    }

    fn build_resume_action(&self, session: &SessionMeta) -> Option<ActionSpec> {
        self.list_actions(session)
            .into_iter()
            .next()
            .map(|a| a.spec)
    }

    fn list_actions(&self, session: &SessionMeta) -> Vec<SessionAction> {
        let mut actions = Vec::new();
        let cwd = if session.workspace_path.is_empty() {
            None
        } else {
            Some(session.workspace_path.clone())
        };
        let cli_resume = ActionSpec::ShellCommand {
            program: "cursor-agent".to_string(),
            args: vec!["--resume".to_string(), session.native_id.clone()],
            cwd,
            display: format!("cursor-agent --resume {}", session.native_id),
        };
        let deeplink_url = format!(
            "cursor://anysphere.cursor-deeplink/agent?id={}",
            urlencoding::encode(&session.native_id)
        );
        let gui_deeplink = ActionSpec::OpenUrl {
            url: deeplink_url.clone(),
            clipboard_hint: Some(session.title.clone()),
            display: format!("Open session in Cursor GUI ({})", deeplink_url),
        };

        if session.client_surface == ClientSurface::Cli {
            actions.push(SessionAction {
                id: "resume_cli".to_string(),
                label: "Resume in Cursor CLI".to_string(),
                description: format!("cursor-agent --resume {}", session.native_id),
                is_primary: true,
                spec: cli_resume,
            });
            actions.push(SessionAction {
                id: "open_ide".to_string(),
                label: "Open Session in Cursor GUI".to_string(),
                description: deeplink_url,
                is_primary: false,
                spec: gui_deeplink,
            });
        } else {
            actions.push(SessionAction {
                id: "open_ide".to_string(),
                label: "Open Session in Cursor GUI".to_string(),
                description: deeplink_url,
                is_primary: true,
                spec: gui_deeplink,
            });
            actions.push(SessionAction {
                id: "resume_cli".to_string(),
                label: "Resume in Cursor CLI".to_string(),
                description: format!("cursor-agent --resume {}", session.native_id),
                is_primary: false,
                spec: cli_resume,
            });
        }

        if !session.workspace_path.is_empty() {
            actions.push(SessionAction {
                id: "open_workspace".to_string(),
                label: "Open Workspace in Cursor".to_string(),
                description: session.workspace_path.clone(),
                is_primary: false,
                spec: ActionSpec::OpenPath {
                    path: session.workspace_path.clone(),
                    app: Some("Cursor".to_string()),
                    reveal_in_finder: false,
                    clipboard_hint: Some(session.title.clone()),
                    display: format!("Open {} in Cursor", session.workspace_path),
                },
            });
        }

        if session.locator.kind == "cursor_jsonl"
            && Path::new(&session.locator.primary_path).is_file()
        {
            actions.push(SessionAction {
                id: "reveal_source".to_string(),
                label: "Reveal Transcript File".to_string(),
                description: session.locator.primary_path.clone(),
                is_primary: false,
                spec: ActionSpec::OpenPath {
                    path: session.locator.primary_path.clone(),
                    app: None,
                    reveal_in_finder: true,
                    clipboard_hint: None,
                    display: format!("Reveal {}", session.locator.primary_path),
                },
            });
        }

        actions.push(SessionAction {
            id: "copy_id".to_string(),
            label: "Copy Session ID".to_string(),
            description: session.native_id.clone(),
            is_primary: false,
            spec: ActionSpec::CopyText {
                text: session.native_id.clone(),
                display: format!("Copied Cursor session ID {}", session.native_id),
            },
        });
        actions
    }
}

fn parse_cursor_jsonl(path: &Path) -> Result<Vec<Turn>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut turns = Vec::new();
    let mut idx: u32 = 0;

    for line in reader.lines() {
        let Ok(line) = line else { continue };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let role_str = val.get("role").and_then(|v| v.as_str()).unwrap_or("");
        let role = match role_str {
            "user" => TurnRole::User,
            "assistant" => TurnRole::Assistant,
            "tool" => TurnRole::Tool,
            "system" => TurnRole::System,
            _ => continue,
        };

        let mut text_parts = Vec::new();
        let mut tool_calls = Vec::new();
        let content = val
            .get("message")
            .and_then(|m| m.get("content"))
            .or_else(|| val.get("content"));

        match content {
            Some(Value::String(s)) => text_parts.push(s.clone()),
            Some(Value::Array(arr)) => {
                for item in arr {
                    let itype = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                        if !t.trim().is_empty() {
                            text_parts.push(t.to_string());
                        }
                    } else if itype == "tool_use" || itype == "tool-call" {
                        let name = item
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("tool")
                            .to_string();
                        let target = item.get("input").map(|v| v.to_string()).unwrap_or_default();
                        tool_calls.push(ToolCallSummary {
                            name,
                            target,
                            files: Vec::new(),
                            error_excerpt: None,
                        });
                    }
                }
            }
            _ => {}
        }

        let text = clean_cursor_user_tags(&text_parts.join("\n"));
        if text.is_empty() && tool_calls.is_empty() {
            continue;
        }

        idx += 1;
        turns.push(Turn {
            turn_index: idx,
            role,
            timestamp_ms: val
                .get("timestamp")
                .and_then(|v| v.as_i64())
                .map(parse_timestamp_to_ms)
                .unwrap_or(0),
            text,
            tool_calls,
            files: Vec::new(),
        });
    }
    Ok(turns)
}

fn parse_cursor_vscdb_single(db_path: &Path, composer_id: &str) -> Result<Vec<Turn>> {
    let conn = open_readonly(db_path)?;
    if !table_exists(&conn, "cursorDiskKV") {
        return Ok(Vec::new());
    }
    let key = format!("composerData:{}", composer_id);
    let raw: Option<String> = conn
        .query_row(
            "SELECT CAST(value AS TEXT) FROM cursorDiskKV WHERE key = ?1 LIMIT 1",
            [&key],
            |r| r.get(0),
        )
        .ok();
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return Ok(Vec::new());
    };
    let mut turns = Vec::new();
    let mut idx = 0u32;

    if let Some(conv) = val.get("conversation").and_then(|c| c.as_array()) {
        for item in conv {
            let text = item
                .get("text")
                .or_else(|| item.get("rawText"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let btype = item.get("type").and_then(|v| v.as_i64()).unwrap_or(1);
            let role = if btype == 1 {
                TurnRole::User
            } else {
                TurnRole::Assistant
            };
            idx += 1;
            turns.push(Turn {
                turn_index: idx,
                role,
                timestamp_ms: item
                    .get("timingInfo")
                    .and_then(|t| t.get("clientStartTime"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                text,
                tool_calls: Vec::new(),
                files: Vec::new(),
            });
        }
    }
    Ok(turns)
}

fn parse_cursor_cli_store(db_path: &Path) -> Result<Vec<Turn>> {
    let conn = open_readonly(db_path)?;
    if !table_exists(&conn, "blobs") {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare("SELECT CAST(data AS TEXT) FROM blobs LIMIT 500")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut turns = Vec::new();
    let mut idx = 0u32;
    for r in rows.flatten() {
        let Ok(v) = serde_json::from_str::<Value>(&r) else {
            continue;
        };
        let Some(role_str) = v.get("role").and_then(|x| x.as_str()) else {
            continue;
        };
        let role = match role_str {
            "user" => TurnRole::User,
            "assistant" => TurnRole::Assistant,
            _ => continue,
        };
        let text = match v.get("content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(|i| i.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        if !text.trim().is_empty() {
            idx += 1;
            turns.push(Turn {
                turn_index: idx,
                role,
                timestamp_ms: 0,
                text,
                tool_calls: Vec::new(),
                files: Vec::new(),
            });
        }
    }
    debug!(
        "parsed {} turns from cursor cli store {:?}",
        turns.len(),
        db_path
    );
    Ok(turns)
}

fn clean_cursor_user_tags(s: &str) -> String {
    let mut text = s.trim().to_string();
    if text.starts_with("<user_query>") {
        text = text.trim_start_matches("<user_query>").to_string();
    }
    if text.ends_with("</user_query>") {
        text = text.trim_end_matches("</user_query>").to_string();
    }
    text.trim().to_string()
}

fn decode_file_uri(uri: &str) -> String {
    let stripped = uri.strip_prefix("file://").unwrap_or(uri);
    urlencoding::decode(stripped)
        .map(|s| s.into_owned())
        .unwrap_or_else(|_| stripped.to_string())
}

fn decode_cursor_project_hint(encoded: &str) -> String {
    if encoded.starts_with("Users-") || encoded.starts_with("home-") {
        format!("/{}", encoded.replace('-', "/"))
    } else {
        encoded.to_string()
    }
}

fn file_mtime_ms(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
