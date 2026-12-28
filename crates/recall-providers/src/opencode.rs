use crate::sqlite_util::{open_readonly, parse_timestamp_to_ms, table_exists};
use anyhow::Result;
use chrono::Utc;
use recall_protocol::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub struct OpenCodeProvider {
    custom_roots: Vec<PathBuf>,
}

impl OpenCodeProvider {
    pub fn new(custom_roots: Vec<PathBuf>) -> Self {
        Self { custom_roots }
    }

    fn db_path(&self) -> PathBuf {
        for r in &self.custom_roots {
            if r.is_file() {
                return r.clone();
            }
            let cand = r.join("opencode.db");
            if cand.exists() {
                return cand;
            }
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local/share/opencode/opencode.db")
    }
}

impl SessionProvider for OpenCodeProvider {
    fn manifest(&self) -> ProviderManifest {
        ProviderManifest {
            id: "opencode".to_string(),
            display_name: "OpenCode (TUI / CLI)".to_string(),
            version: "0.1.0".to_string(),
            surfaces: vec![
                ClientSurface::Tui,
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
        let db = self.db_path();
        let available = db.exists();
        let detail = if available {
            format!("opencode.db found at {}", db.display())
        } else {
            "~/.local/share/opencode/opencode.db not found".to_string()
        };
        DetectResult {
            available,
            roots: if available { vec![db] } else { Vec::new() },
            detail,
        }
    }

    fn list_changes(&self, cursor: Option<&SyncCursor>) -> Result<ChangeSet> {
        let min_updated_ms: i64 = cursor
            .and_then(|c| c.value.parse::<i64>().ok())
            .unwrap_or(0);

        let db = self.db_path();
        if !db.exists() {
            return Ok(ChangeSet::default());
        }

        let conn = open_readonly(&db)?;
        let mut upserted = Vec::new();
        let mut max_updated_ms = min_updated_ms;

        if table_exists(&conn, "session_v2") {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, parent_id, directory, COALESCE(title, ''), COALESCE(agent, ''),
                       COALESCE(model, ''), time_created, time_updated, time_archived
                FROM session_v2
                WHERE time_updated > ?1
                ORDER BY time_updated ASC
                "#,
            )?;
            let rows = stmt.query_map([min_updated_ms], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, Option<i64>>(8)?,
                ))
            })?;

            for row in rows {
                let (
                    id,
                    parent_id,
                    directory,
                    title,
                    agent,
                    model,
                    t_created,
                    t_updated,
                    t_archived,
                ) = row?;

                let created_ms = parse_timestamp_to_ms(t_created);
                let updated_ms = parse_timestamp_to_ms(t_updated);
                if updated_ms > max_updated_ms {
                    max_updated_ms = updated_ms;
                }
                let is_archived = t_archived.is_some();
                let is_subagent = parent_id.as_deref().map(|s| !s.is_empty()).unwrap_or(false);
                let surface = if is_subagent {
                    ClientSurface::Subagent
                } else {
                    ClientSurface::Tui
                };
                let display_title = if !title.trim().is_empty() {
                    title.trim().to_string()
                } else {
                    format!("OpenCode {}", &id[..id.len().min(10)])
                };

                upserted.push(SessionMeta {
                    uid: make_uid("opencode", &id),
                    provider_id: "opencode".to_string(),
                    native_id: id.clone(),
                    client_surface: surface,
                    parent_uid: parent_id
                        .filter(|s| !s.is_empty())
                        .map(|p| make_uid("opencode", &p)),
                    is_subagent,
                    title: display_title,
                    preview: String::new(),
                    workspace_path: directory,
                    git_branch: String::new(),
                    model,
                    agent_name: agent,
                    is_archived,
                    archived_at_ms: t_archived.map(parse_timestamp_to_ms),
                    is_pinned: false,
                    tags: Vec::new(),
                    created_at_ms: created_ms,
                    updated_at_ms: updated_ms,
                    message_count: 0,
                    locator: SessionLocator {
                        kind: "opencode_v2".to_string(),
                        primary_path: db.to_string_lossy().to_string(),
                        secondary_path: None,
                        key: Some(id),
                        extra: BTreeMap::new(),
                    },
                    watermark: format!("u:{}:a:{}", updated_ms, is_archived as i32),
                    capabilities: vec![
                        Capability::ArchivedSessions,
                        Capability::Resume,
                        Capability::OpenWorkspace,
                    ],
                });
            }
        } else if table_exists(&conn, "session") {
            // Legacy OpenCode schema fallback
            let mut stmt = conn.prepare(
                "SELECT id, parent_id, directory, COALESCE(title, ''), time_created, time_updated, time_archived FROM session WHERE time_updated > ?1 ORDER BY time_updated ASC",
            )?;
            let rows = stmt.query_map([min_updated_ms], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                ))
            })?;
            for row in rows {
                let (id, parent_id, directory, title, t_created, t_updated, t_archived) = row?;
                let created_ms = parse_timestamp_to_ms(t_created);
                let updated_ms = parse_timestamp_to_ms(t_updated);
                if updated_ms > max_updated_ms {
                    max_updated_ms = updated_ms;
                }
                let is_archived = t_archived.is_some();
                let is_subagent = parent_id.as_deref().map(|s| !s.is_empty()).unwrap_or(false);
                upserted.push(SessionMeta {
                    uid: make_uid("opencode", &id),
                    provider_id: "opencode".to_string(),
                    native_id: id.clone(),
                    client_surface: if is_subagent {
                        ClientSurface::Subagent
                    } else {
                        ClientSurface::Tui
                    },
                    parent_uid: parent_id
                        .filter(|s| !s.is_empty())
                        .map(|p| make_uid("opencode", &p)),
                    is_subagent,
                    title: if title.is_empty() {
                        format!("OpenCode {}", &id[..id.len().min(10)])
                    } else {
                        title
                    },
                    preview: String::new(),
                    workspace_path: directory,
                    git_branch: String::new(),
                    model: String::new(),
                    agent_name: String::new(),
                    is_archived,
                    archived_at_ms: t_archived.map(parse_timestamp_to_ms),
                    is_pinned: false,
                    tags: Vec::new(),
                    created_at_ms: created_ms,
                    updated_at_ms: updated_ms,
                    message_count: 0,
                    locator: SessionLocator {
                        kind: "opencode_v1".to_string(),
                        primary_path: db.to_string_lossy().to_string(),
                        secondary_path: None,
                        key: Some(id),
                        extra: BTreeMap::new(),
                    },
                    watermark: format!("u:{}:a:{}", updated_ms, is_archived as i32),
                    capabilities: vec![Capability::ArchivedSessions, Capability::Resume],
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
        let Some(sess_id) = &locator.key else {
            return Ok(Vec::new());
        };
        let turns = match locator.kind.as_str() {
            "opencode_v2" => fetch_v2_turns(Path::new(&locator.primary_path), sess_id)?,
            "opencode_v1" => fetch_v1_turns(Path::new(&locator.primary_path), sess_id)?,
            _ => Vec::new(),
        };
        Ok(turns
            .into_iter()
            .filter(|t| t.turn_index >= start)
            .collect())
    }

    fn watch_targets(&self) -> Vec<WatchSpec> {
        if let Some(parent) = self.db_path().parent() {
            if parent.exists() {
                return vec![WatchSpec {
                    path: parent.to_path_buf(),
                    recursive: false,
                    debounce_ms: 1500,
                }];
            }
        }
        Vec::new()
    }

    fn build_resume_action(&self, session: &SessionMeta) -> Option<ActionSpec> {
        self.list_actions(session)
            .into_iter()
            .next()
            .map(|a| a.spec)
    }

    fn list_actions(&self, session: &SessionMeta) -> Vec<SessionAction> {
        let mut args = vec!["-s".to_string(), session.native_id.clone()];
        if !session.workspace_path.is_empty() {
            args.push(session.workspace_path.clone());
        }
        let mut actions = vec![SessionAction {
            id: "resume_cli".to_string(),
            label: "Resume in OpenCode".to_string(),
            description: format!("opencode -s {}", session.native_id),
            is_primary: true,
            spec: ActionSpec::ShellCommand {
                program: "opencode".to_string(),
                args,
                cwd: if session.workspace_path.is_empty() {
                    None
                } else {
                    Some(session.workspace_path.clone())
                },
                display: format!("opencode -s {}", session.native_id),
            },
        }];

        if !session.workspace_path.is_empty() {
            actions.push(SessionAction {
                id: "open_workspace".to_string(),
                label: "Open Workspace Folder".to_string(),
                description: session.workspace_path.clone(),
                is_primary: false,
                spec: ActionSpec::OpenPath {
                    path: session.workspace_path.clone(),
                    app: None,
                    reveal_in_finder: false,
                    clipboard_hint: None,
                    display: format!("Open {}", session.workspace_path),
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
                display: format!("Copied OpenCode session ID {}", session.native_id),
            },
        });
        actions
    }
}

fn fetch_v2_turns(db_path: &Path, session_id: &str) -> Result<Vec<Turn>> {
    let conn = open_readonly(db_path)?;

    // Load session_part grouped by message_id
    let mut parts_by_msg: HashMap<String, Vec<(String, Value)>> = HashMap::new();
    if table_exists(&conn, "session_part") {
        let mut stmt = conn.prepare(
            "SELECT message_id, type, data FROM session_part WHERE session_id = ?1 ORDER BY ordinal ASC",
        )?;
        let rows = stmt.query_map([session_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for r in rows.flatten() {
            let (mid, ptype, data) = r;
            if let Ok(v) = serde_json::from_str::<Value>(&data) {
                parts_by_msg.entry(mid).or_default().push((ptype, v));
            }
        }
    }

    let mut stmt = conn.prepare(
        "SELECT id, type, time_created, data FROM session_message WHERE session_id = ?1 ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map([session_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;

    let mut turns = Vec::new();
    let mut idx = 0u32;

    for r in rows.flatten() {
        let (msg_id, mtype, ts, data_str) = r;
        let role = match mtype.as_str() {
            "user" => TurnRole::User,
            "assistant" => TurnRole::Assistant,
            _ => continue,
        };
        let val: Value = serde_json::from_str(&data_str).unwrap_or(Value::Null);
        let mut text_parts = Vec::new();
        let mut tool_calls = Vec::new();

        if role == TurnRole::User {
            if let Some(t) = val.get("text").and_then(|x| x.as_str()) {
                if !t.trim().is_empty() {
                    text_parts.push(t.trim().to_string());
                }
            }
        } else if let Some(content) = val.get("content").and_then(|x| x.as_array()) {
            for item in content {
                if let Some(t) = item.get("text").and_then(|x| x.as_str()) {
                    if !t.trim().is_empty() {
                        text_parts.push(t.trim().to_string());
                    }
                }
            }
        }

        if let Some(parts) = parts_by_msg.get(&msg_id) {
            for (ptype, pv) in parts {
                match ptype.as_str() {
                    "text" => {
                        if let Some(t) = pv.get("text").and_then(|x| x.as_str()) {
                            if !t.trim().is_empty() && !text_parts.iter().any(|e| e == t.trim()) {
                                text_parts.push(t.trim().to_string());
                            }
                        }
                    }
                    "tool" => {
                        let name = pv
                            .get("name")
                            .and_then(|x| x.as_str())
                            .unwrap_or("tool")
                            .to_string();
                        let target = pv
                            .get("state")
                            .and_then(|s| s.get("input").or_else(|| s.get("title")))
                            .map(|x| x.to_string())
                            .unwrap_or_default();
                        let err = pv
                            .get("state")
                            .and_then(|s| s.get("error"))
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string());
                        tool_calls.push(ToolCallSummary {
                            name,
                            target,
                            files: Vec::new(),
                            error_excerpt: err,
                        });
                    }
                    _ => {}
                }
            }
        }

        let text = text_parts.join("\n");
        if text.is_empty() && tool_calls.is_empty() {
            continue;
        }
        idx += 1;
        turns.push(Turn {
            turn_index: idx,
            role,
            timestamp_ms: parse_timestamp_to_ms(ts),
            text,
            tool_calls,
            files: Vec::new(),
        });
    }

    Ok(turns)
}

fn fetch_v1_turns(db_path: &Path, session_id: &str) -> Result<Vec<Turn>> {
    let conn = open_readonly(db_path)?;
    if !table_exists(&conn, "part") {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT time_created, data FROM part WHERE session_id = ?1 ORDER BY time_created ASC",
    )?;
    let rows = stmt.query_map([session_id], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut turns = Vec::new();
    let mut idx = 0u32;
    for r in rows.flatten() {
        let (ts, data_str) = r;
        let Ok(v) = serde_json::from_str::<Value>(&data_str) else {
            continue;
        };
        if let Some(t) = v.get("text").and_then(|x| x.as_str()) {
            if !t.trim().is_empty() {
                idx += 1;
                turns.push(Turn {
                    turn_index: idx,
                    role: TurnRole::Assistant,
                    timestamp_ms: parse_timestamp_to_ms(ts),
                    text: t.trim().to_string(),
                    tool_calls: Vec::new(),
                    files: Vec::new(),
                });
            }
        }
    }
    Ok(turns)
}
