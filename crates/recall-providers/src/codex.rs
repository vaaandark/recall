use crate::sqlite_util::{open_readonly, parse_rfc3339_to_ms, parse_timestamp_to_ms, table_exists};
use anyhow::Result;
use chrono::Utc;
use recall_protocol::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

pub struct CodexProvider {
    custom_roots: Vec<PathBuf>,
}

impl CodexProvider {
    pub fn new(custom_roots: Vec<PathBuf>) -> Self {
        Self { custom_roots }
    }

    fn codex_dir(&self) -> PathBuf {
        if let Some(first) = self.custom_roots.first() {
            return first.clone();
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".codex")
    }

    fn latest_state_db(&self) -> Option<PathBuf> {
        find_highest_numbered_sqlite(&self.codex_dir(), "state_")
    }

    fn latest_history_db(&self) -> Option<PathBuf> {
        find_highest_numbered_sqlite(&self.codex_dir(), "thread_history_")
    }
}

impl SessionProvider for CodexProvider {
    fn manifest(&self) -> ProviderManifest {
        ProviderManifest {
            id: "codex".to_string(),
            display_name: "Codex (App / VSCode & CLI)".to_string(),
            version: "0.1.0".to_string(),
            surfaces: vec![
                ClientSurface::Ide,
                ClientSurface::Cli,
                ClientSurface::Exec,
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
        let root = self.codex_dir();
        let state_db = self.latest_state_db();
        let sessions_dir = root.join("sessions");
        let archived_dir = root.join("archived_sessions");

        let mut roots = Vec::new();
        if let Some(db) = &state_db {
            roots.push(db.clone());
        }
        if sessions_dir.exists() {
            roots.push(sessions_dir);
        }
        if archived_dir.exists() {
            roots.push(archived_dir);
        }

        let available = !roots.is_empty();
        let detail = if available {
            format!(
                "state db: {}, archived dir: {}",
                state_db
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or("none"),
                root.join("archived_sessions").exists()
            )
        } else {
            "~/.codex not found".to_string()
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

        let mut upserted = Vec::new();
        let mut seen_ids = HashSet::new();
        let mut max_updated_ms = min_updated_ms;

        let history_db = self.latest_history_db();

        if let Some(state_db) = self.latest_state_db() {
            let conn = open_readonly(&state_db)?;
            if table_exists(&conn, "threads") {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT id, rollout_path,
                           COALESCE(created_at_ms, created_at * 1000),
                           COALESCE(updated_at_ms, updated_at * 1000),
                           source, cwd, title, first_user_message,
                           archived, archived_at, git_branch,
                           COALESCE(model, ''), COALESCE(name, ''),
                           COALESCE(is_pinned, 0), COALESCE(preview, ''),
                           COALESCE(agent_nickname, '')
                    FROM threads
                    WHERE COALESCE(updated_at_ms, updated_at * 1000) > ?1
                    ORDER BY COALESCE(updated_at_ms, updated_at * 1000) ASC
                    "#,
                )?;
                let rows = stmt.query_map([min_updated_ms], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, Option<i64>>(9)?,
                        r.get::<_, Option<String>>(10)?,
                        r.get::<_, String>(11)?,
                        r.get::<_, String>(12)?,
                        r.get::<_, i64>(13)?,
                        r.get::<_, String>(14)?,
                        r.get::<_, String>(15)?,
                    ))
                })?;

                for row in rows {
                    let (
                        id,
                        rollout_path,
                        created_raw,
                        updated_raw,
                        source,
                        cwd,
                        title,
                        first_user_msg,
                        archived,
                        archived_at,
                        git_branch,
                        model,
                        name,
                        is_pinned,
                        preview,
                        agent_nickname,
                    ) = row?;

                    let created_ms = parse_timestamp_to_ms(created_raw);
                    let updated_ms = parse_timestamp_to_ms(updated_raw);
                    if updated_ms > max_updated_ms {
                        max_updated_ms = updated_ms;
                    }

                    let (surface, is_subagent, parent_uid) = parse_codex_source(&source);
                    let is_archived = archived != 0;
                    let display_title = if !name.trim().is_empty() {
                        name.trim().to_string()
                    } else if !title.trim().is_empty() {
                        title.trim().to_string()
                    } else if !first_user_msg.trim().is_empty() {
                        first_user_msg.chars().take(80).collect()
                    } else {
                        format!("Codex {}", &id[..id.len().min(8)])
                    };
                    let display_preview = if !preview.trim().is_empty() {
                        preview
                    } else {
                        first_user_msg
                    };

                    // Resolve rollout path (might have moved to archived_sessions/)
                    let resolved_rollout =
                        resolve_codex_rollout_path(&self.codex_dir(), &rollout_path, &id);

                    seen_ids.insert(id.clone());
                    upserted.push(SessionMeta {
                        uid: make_uid("codex", &id),
                        provider_id: "codex".to_string(),
                        native_id: id.clone(),
                        client_surface: surface,
                        parent_uid,
                        is_subagent,
                        title: display_title,
                        preview: display_preview,
                        workspace_path: cwd,
                        git_branch: git_branch.unwrap_or_default(),
                        model,
                        agent_name: agent_nickname,
                        is_archived,
                        archived_at_ms: archived_at.map(parse_timestamp_to_ms),
                        is_pinned: is_pinned != 0,
                        tags: Vec::new(),
                        created_at_ms: created_ms,
                        updated_at_ms: updated_ms,
                        message_count: 0,
                        locator: SessionLocator {
                            kind: "codex_rollout".to_string(),
                            primary_path: resolved_rollout.to_string_lossy().to_string(),
                            secondary_path: history_db
                                .as_ref()
                                .map(|p| p.to_string_lossy().to_string()),
                            key: Some(id),
                            extra: BTreeMap::new(),
                        },
                        watermark: format!("u:{}:a:{}", updated_ms, archived),
                        capabilities: vec![
                            Capability::ArchivedSessions,
                            Capability::Resume,
                            Capability::OpenWorkspace,
                        ],
                    });
                }
            }
        }

        // Also discover any rollout files in archived_sessions / sessions not tracked in state_*.sqlite
        for (dir, is_archived_dir) in [
            (self.codex_dir().join("archived_sessions"), true),
            (self.codex_dir().join("sessions"), false),
        ] {
            let pattern = format!("{}/**/*.jsonl*", dir.to_string_lossy());
            if let Ok(paths) = glob::glob(&pattern) {
                for p in paths.flatten() {
                    let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if !(fname.ends_with(".jsonl") || fname.ends_with(".jsonl.zst")) {
                        continue;
                    }
                    let id = extract_codex_id_from_filename(fname);
                    if seen_ids.contains(&id) {
                        continue;
                    }
                    let mtime = fs::metadata(&p)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    if mtime <= min_updated_ms {
                        continue;
                    }
                    if mtime > max_updated_ms {
                        max_updated_ms = mtime;
                    }
                    seen_ids.insert(id.clone());
                    upserted.push(SessionMeta {
                        uid: make_uid("codex", &id),
                        provider_id: "codex".to_string(),
                        native_id: id.clone(),
                        client_surface: ClientSurface::Cli,
                        parent_uid: None,
                        is_subagent: false,
                        title: format!("Codex Rollout {}", &id[..id.len().min(12)]),
                        preview: String::new(),
                        workspace_path: String::new(),
                        git_branch: String::new(),
                        model: String::new(),
                        agent_name: String::new(),
                        is_archived: is_archived_dir,
                        archived_at_ms: if is_archived_dir { Some(mtime) } else { None },
                        is_pinned: false,
                        tags: Vec::new(),
                        created_at_ms: mtime,
                        updated_at_ms: mtime,
                        message_count: 0,
                        locator: SessionLocator {
                            kind: "codex_rollout".to_string(),
                            primary_path: p.to_string_lossy().to_string(),
                            secondary_path: None,
                            key: Some(id),
                            extra: BTreeMap::new(),
                        },
                        watermark: format!("f:{}:a:{}", mtime, is_archived_dir as i32),
                        capabilities: vec![Capability::ArchivedSessions, Capability::Resume],
                    });
                }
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
        let p = Path::new(&locator.primary_path);
        let turns = if p.is_file() {
            parse_codex_rollout(p)?
        } else if let (Some(hdb), Some(thread_id)) = (&locator.secondary_path, &locator.key) {
            parse_codex_history_db(Path::new(hdb), thread_id)?
        } else {
            Vec::new()
        };
        Ok(turns
            .into_iter()
            .filter(|t| t.turn_index >= start)
            .collect())
    }

    fn watch_targets(&self) -> Vec<WatchSpec> {
        let root = self.codex_dir();
        let mut specs = Vec::new();
        for sub in ["sessions", "archived_sessions"] {
            let p = root.join(sub);
            if p.exists() {
                specs.push(WatchSpec {
                    path: p,
                    recursive: true,
                    debounce_ms: 1500,
                });
            }
        }
        if root.exists() {
            specs.push(WatchSpec {
                path: root,
                recursive: false,
                debounce_ms: 2000,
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
        let deeplink_url = format!(
            "codex://threads/{}",
            urlencoding::encode(&session.native_id)
        );
        let cli_action = SessionAction {
            id: "resume_cli".to_string(),
            label: "Resume in Codex CLI".to_string(),
            description: format!("codex resume {}", session.native_id),
            is_primary: true,
            spec: ActionSpec::ShellCommand {
                program: "codex".to_string(),
                args: vec!["resume".to_string(), session.native_id.clone()],
                cwd: if session.workspace_path.is_empty() {
                    None
                } else {
                    Some(session.workspace_path.clone())
                },
                display: format!("codex resume {}", session.native_id),
            },
        };
        let app_action = SessionAction {
            id: "open_app".to_string(),
            label: "Open Thread in Codex App".to_string(),
            description: deeplink_url.clone(),
            is_primary: false,
            spec: ActionSpec::OpenUrl {
                url: deeplink_url.clone(),
                clipboard_hint: Some(session.title.clone()),
                display: format!("Open Codex desktop thread ({})", deeplink_url),
            },
        };

        let prefer_gui = matches!(
            session.client_surface,
            ClientSurface::App | ClientSurface::Ide
        ) && has_codex_desktop_app();
        let mut actions = if prefer_gui {
            let mut app_primary = app_action;
            app_primary.is_primary = true;
            let mut cli_secondary = cli_action;
            cli_secondary.is_primary = false;
            vec![app_primary, cli_secondary]
        } else {
            vec![cli_action, app_action]
        };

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

        if Path::new(&session.locator.primary_path).is_file() {
            actions.push(SessionAction {
                id: "reveal_source".to_string(),
                label: "Reveal Rollout File".to_string(),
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
            label: "Copy Thread ID".to_string(),
            description: session.native_id.clone(),
            is_primary: false,
            spec: ActionSpec::CopyText {
                text: session.native_id.clone(),
                display: format!("Copied Codex thread ID {}", session.native_id),
            },
        });
        actions
    }
}

fn has_codex_desktop_app() -> bool {
    #[cfg(target_os = "macos")]
    {
        if Path::new("/Applications/Codex.app").exists() {
            return true;
        }
        if let Some(home) = dirs::home_dir() {
            if home.join("Applications/Codex.app").exists() {
                return true;
            }
        }
    }
    false
}

fn find_highest_numbered_sqlite(dir: &Path, prefix: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let mut best: Option<(u32, PathBuf)> = None;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if let Some(rest) = name.strip_prefix(prefix) {
            if let Some(num_str) = rest.strip_suffix(".sqlite") {
                if let Ok(num) = num_str.parse::<u32>() {
                    if best.as_ref().map(|(n, _)| num > *n).unwrap_or(true) {
                        best = Some((num, e.path()));
                    }
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

fn parse_codex_source(source: &str) -> (ClientSurface, bool, Option<String>) {
    let trimmed = source.trim();
    if trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            if let Some(sub) = v.get("subagent") {
                let parent = sub
                    .get("thread_spawn")
                    .and_then(|ts| ts.get("parent_thread_id"))
                    .and_then(|p| p.as_str())
                    .map(|p| make_uid("codex", p));
                return (ClientSurface::Subagent, true, parent);
            }
        }
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "vscode" | "ide" => (ClientSurface::Ide, false, None),
        "cli" => (ClientSurface::Cli, false, None),
        "exec" => (ClientSurface::Exec, false, None),
        "app" | "desktop" => (ClientSurface::App, false, None),
        _ => (ClientSurface::Cli, false, None),
    }
}

fn resolve_codex_rollout_path(codex_dir: &Path, rollout_path: &str, id: &str) -> PathBuf {
    let p = PathBuf::from(rollout_path);
    if p.is_file() {
        return p;
    }
    // Check if moved into archived_sessions with same filename
    if let Some(fname) = p.file_name() {
        let archived_candidate = codex_dir.join("archived_sessions").join(fname);
        if archived_candidate.is_file() {
            return archived_candidate;
        }
    }
    // Try matching by ID inside archived_sessions
    let pat = format!(
        "{}/archived_sessions/*{}*.jsonl*",
        codex_dir.to_string_lossy(),
        id
    );
    if let Ok(mut matches) = glob::glob(&pat) {
        if let Some(Ok(found)) = matches.next() {
            return found;
        }
    }
    p
}

fn extract_codex_id_from_filename(fname: &str) -> String {
    let stem = fname
        .strip_suffix(".jsonl.zst")
        .or_else(|| fname.strip_suffix(".jsonl"))
        .unwrap_or(fname);
    // Pattern: rollout-YYYY-MM-DDTHH-MM-SS-<uuid>
    if let Some(rest) = stem.strip_prefix("rollout-") {
        if rest.len() > 20 {
            return rest[20..].to_string();
        }
    }
    stem.to_string()
}

fn parse_codex_rollout(path: &Path) -> Result<Vec<Turn>> {
    let file = File::open(path)?;
    let is_zst = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("zst"))
        .unwrap_or(false);

    if is_zst {
        let decoder = zstd::stream::read::Decoder::new(file)?;
        parse_codex_jsonl_reader(BufReader::new(decoder))
    } else {
        parse_codex_jsonl_reader(BufReader::new(file))
    }
}

fn parse_codex_jsonl_reader<R: BufRead>(reader: R) -> Result<Vec<Turn>> {
    let mut turns = Vec::new();
    let mut idx: u32 = 0;

    for line in reader.lines() {
        let Ok(line) = line else { continue };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let top_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let ts_ms = obj
            .get("timestamp")
            .and_then(|v| v.as_str())
            .map(parse_rfc3339_to_ms)
            .unwrap_or(0);

        if top_type == "response_item" {
            let Some(payload) = obj.get("payload") else {
                continue;
            };
            let ptype = payload.get("type").and_then(|v| v.as_str()).unwrap_or("");
            match ptype {
                "message" => {
                    let role_str = payload.get("role").and_then(|v| v.as_str()).unwrap_or("");
                    let role = match role_str {
                        "user" => TurnRole::User,
                        "assistant" => TurnRole::Assistant,
                        _ => continue,
                    };
                    let text = extract_codex_content(payload.get("content"));
                    let trimmed_text = text.trim();
                    if trimmed_text.is_empty()
                        || trimmed_text.starts_with("# AGENTS.md")
                        || trimmed_text.starts_with("<environment_context>")
                        || trimmed_text.starts_with("<permissions instructions>")
                        || trimmed_text
                            == "<external_codex_apps_open_page>{\"page_id\":null}</external_codex_apps_open_page>"
                    {
                        continue;
                    }
                    idx += 1;
                    turns.push(Turn {
                        turn_index: idx,
                        role,
                        timestamp_ms: ts_ms,
                        text: trimmed_text.to_string(),
                        tool_calls: Vec::new(),
                        files: Vec::new(),
                    });
                }
                "function_call" | "custom_tool_call" | "local_shell_call" => {
                    let name = payload
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(ptype)
                        .to_string();
                    let target = payload
                        .get("arguments")
                        .or_else(|| payload.get("input"))
                        .map(|v| match v {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default();
                    if let Some(last) = turns.last_mut().filter(|t| t.role == TurnRole::Assistant) {
                        last.tool_calls.push(ToolCallSummary {
                            name,
                            target,
                            files: Vec::new(),
                            error_excerpt: None,
                        });
                    } else {
                        idx += 1;
                        turns.push(Turn {
                            turn_index: idx,
                            role: TurnRole::Tool,
                            timestamp_ms: ts_ms,
                            text: String::new(),
                            tool_calls: vec![ToolCallSummary {
                                name,
                                target,
                                files: Vec::new(),
                                error_excerpt: None,
                            }],
                            files: Vec::new(),
                        });
                    }
                }
                _ => {}
            }
        } else if top_type == "event_msg" {
            // Capture user_message / agent_message events when response_item wasn't emitted
            if let Some(payload) = obj.get("payload") {
                let etype = payload.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if etype == "user_message" {
                    if let Some(msg) = payload.get("message").and_then(|v| v.as_str()) {
                        let dup = turns
                            .last()
                            .map(|t| t.role == TurnRole::User && t.text == msg.trim())
                            .unwrap_or(false);
                        if !dup && !msg.trim().is_empty() {
                            idx += 1;
                            turns.push(Turn {
                                turn_index: idx,
                                role: TurnRole::User,
                                timestamp_ms: ts_ms,
                                text: msg.trim().to_string(),
                                tool_calls: Vec::new(),
                                files: Vec::new(),
                            });
                        }
                    }
                }
            }
        }
    }

    Ok(turns)
}

fn extract_codex_content(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|item| {
                item.get("text")
                    .or_else(|| item.get("input_text"))
                    .or_else(|| item.get("output_text"))
                    .and_then(|v| v.as_str())
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn parse_codex_history_db(db_path: &Path, thread_id: &str) -> Result<Vec<Turn>> {
    let conn = open_readonly(db_path)?;
    if !table_exists(&conn, "thread_items") {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT item_type, item_json, created_at_ms FROM thread_items WHERE thread_id = ?1 ORDER BY rollout_ordinal ASC",
    )?;
    let rows = stmt.query_map([thread_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;

    let mut turns = Vec::new();
    let mut idx = 0u32;
    for row in rows.flatten() {
        let (itype, ijson, ts) = row;
        let Ok(v) = serde_json::from_str::<Value>(&ijson) else {
            continue;
        };
        let role = if itype.contains("user") {
            TurnRole::User
        } else if itype.contains("agent") || itype.contains("assistant") {
            TurnRole::Assistant
        } else {
            continue;
        };
        let text = extract_codex_content(v.get("content").or_else(|| v.get("text")));
        if !text.trim().is_empty() {
            idx += 1;
            turns.push(Turn {
                turn_index: idx,
                role,
                timestamp_ms: parse_timestamp_to_ms(ts),
                text,
                tool_calls: Vec::new(),
                files: Vec::new(),
            });
        }
    }
    Ok(turns)
}
