use crate::sqlite_util::{open_readonly, parse_rfc3339_to_ms, table_exists};
use anyhow::Result;
use chrono::Utc;
use recall_protocol::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

pub struct AntigravityProvider {
    custom_roots: Vec<PathBuf>,
}

impl AntigravityProvider {
    pub fn new(custom_roots: Vec<PathBuf>) -> Self {
        Self { custom_roots }
    }

    fn root_dir(&self) -> PathBuf {
        if let Some(first) = self.custom_roots.first() {
            return first.clone();
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".gemini/antigravity")
    }

    fn summaries_db(&self) -> PathBuf {
        self.root_dir().join("conversation_summaries.db")
    }

    fn brain_dir(&self) -> PathBuf {
        self.root_dir().join("brain")
    }

    fn annotations_dir(&self) -> PathBuf {
        self.root_dir().join("annotations")
    }

    fn parse_annotation(&self, conv_id: &str) -> (Option<String>, Option<bool>, bool) {
        let p = self.annotations_dir().join(format!("{}.pbtxt", conv_id));
        let Ok(content) = fs::read_to_string(&p) else {
            return (None, None, false);
        };
        let title = extract_pbtxt_quoted_field(&content, "title:");
        let archived = if content.contains("archived:true") || content.contains("archived: true") {
            Some(true)
        } else if content.contains("archived:false") || content.contains("archived: false") {
            Some(false)
        } else {
            None
        };
        let pinned = content.contains("pinned:true") || content.contains("pinned: true");
        (title, archived, pinned)
    }
}

impl SessionProvider for AntigravityProvider {
    fn manifest(&self) -> ProviderManifest {
        ProviderManifest {
            id: "antigravity".to_string(),
            display_name: "Antigravity (App & agy CLI)".to_string(),
            version: "0.1.0".to_string(),
            surfaces: vec![
                ClientSurface::App,
                ClientSurface::Cli,
                ClientSurface::Subagent,
            ],
            capabilities: vec![
                Capability::ArchivedSessions,
                Capability::Subagents,
                Capability::OpenWorkspace,
            ],
            is_external: false,
        }
    }

    fn detect(&self, _override_roots: &[PathBuf]) -> DetectResult {
        let db = self.summaries_db();
        let brain = self.brain_dir();
        let mut roots = Vec::new();
        if db.exists() {
            roots.push(db.clone());
        }
        if brain.exists() {
            roots.push(brain.clone());
        }
        let available = !roots.is_empty();
        let detail = if available {
            format!(
                "conversation_summaries.db: {}, brain dir: {}",
                db.exists(),
                brain.exists()
            )
        } else {
            "~/.gemini/antigravity not found".to_string()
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

        let db_path = self.summaries_db();
        if !db_path.exists() {
            return Ok(ChangeSet::default());
        }

        let conn = open_readonly(&db_path)?;
        let mut archived_from_fts: HashMap<String, bool> = HashMap::new();
        if table_exists(&conn, "conversations_fts") {
            if let Ok(mut stmt) = conn.prepare(
                "SELECT conversation_id, MAX(CAST(archived AS INTEGER)) FROM conversations_fts GROUP BY conversation_id",
            ) {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1).unwrap_or(0) != 0))
                }) {
                    for r in rows.flatten() {
                        archived_from_fts.insert(r.0, r.1);
                    }
                }
            }
        }

        let mut upserted = Vec::new();
        let mut max_updated_ms = min_updated_ms;

        if table_exists(&conn, "conversation_summaries") {
            let mut stmt = conn.prepare(
                r#"
                SELECT conversation_id, title, preview, step_count,
                       last_modified_time, workspace_uris, source,
                       agent_name, parent_conversation_id, last_user_input_time
                FROM conversation_summaries
                ORDER BY last_modified_time ASC
                "#,
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                ))
            })?;

            for row in rows {
                let (
                    conv_id,
                    title,
                    preview,
                    step_count,
                    last_mod_str,
                    ws_uris,
                    source,
                    agent_name,
                    parent_id,
                    last_user_str,
                ) = row?;

                let mod_ms = parse_rfc3339_to_ms(&last_mod_str);
                let user_ms = parse_rfc3339_to_ms(&last_user_str);
                let updated_ms = mod_ms.max(user_ms);

                let (ann_title, ann_archived, is_pinned) = self.parse_annotation(&conv_id);
                let is_archived = ann_archived
                    .or_else(|| archived_from_fts.get(&conv_id).copied())
                    .unwrap_or(false);

                let transcript_path = self
                    .brain_dir()
                    .join(&conv_id)
                    .join(".system_generated/logs/transcript.jsonl");
                let transcript_mtime = fs::metadata(&transcript_path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);

                let effective_ms = updated_ms.max(transcript_mtime);
                // On incremental sync, check effective timestamp (or archive flag flips via watermark in SyncEngine)
                if min_updated_ms > 0 && effective_ms <= min_updated_ms {
                    continue;
                }
                if effective_ms > max_updated_ms {
                    max_updated_ms = effective_ms;
                }

                let is_subagent = !parent_id.trim().is_empty();
                let surface = if is_subagent {
                    ClientSurface::Subagent
                } else if source.to_ascii_uppercase().contains("CLI") {
                    ClientSurface::Cli
                } else {
                    ClientSurface::App
                };

                let workspace_path = parse_workspace_uris(&ws_uris);
                let display_title = ann_title
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| {
                        if !title.trim().is_empty() {
                            Some(title.trim().to_string())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| format!("Antigravity {}", &conv_id[..conv_id.len().min(8)]));

                let mut extra = BTreeMap::new();
                extra.insert(
                    "brain_dir".to_string(),
                    self.brain_dir()
                        .join(&conv_id)
                        .to_string_lossy()
                        .to_string(),
                );

                upserted.push(SessionMeta {
                    uid: make_uid("antigravity", &conv_id),
                    provider_id: "antigravity".to_string(),
                    native_id: conv_id.clone(),
                    client_surface: surface,
                    parent_uid: if is_subagent {
                        Some(make_uid("antigravity", &parent_id))
                    } else {
                        None
                    },
                    is_subagent,
                    title: display_title,
                    preview,
                    workspace_path,
                    git_branch: String::new(),
                    model: String::new(),
                    agent_name,
                    is_archived,
                    archived_at_ms: if is_archived {
                        Some(effective_ms)
                    } else {
                        None
                    },
                    is_pinned,
                    tags: Vec::new(),
                    created_at_ms: effective_ms,
                    updated_at_ms: effective_ms,
                    message_count: step_count.max(0) as u32,
                    locator: SessionLocator {
                        kind: "antigravity".to_string(),
                        primary_path: transcript_path.to_string_lossy().to_string(),
                        secondary_path: Some(db_path.to_string_lossy().to_string()),
                        key: Some(conv_id),
                        extra,
                    },
                    watermark: format!(
                        "u:{}:s:{}:a:{}:t:{}",
                        updated_ms, step_count, is_archived as i32, transcript_mtime
                    ),
                    capabilities: vec![Capability::ArchivedSessions, Capability::OpenWorkspace],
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
        let transcript_path = Path::new(&locator.primary_path);
        let mut turns = if transcript_path.is_file() {
            parse_agy_transcript(transcript_path)?
        } else {
            Vec::new()
        };

        // Fallback to Antigravity's built-in `conversations_fts` if transcript.jsonl doesn't exist
        if turns.is_empty() {
            if let (Some(db_path), Some(conv_id)) = (&locator.secondary_path, &locator.key) {
                turns = parse_agy_fts_fallback(Path::new(db_path), conv_id)?;
            }
        }

        // Append top-level markdown artifacts (e.g., design plans / walkthroughs) as bonus turns
        if let Some(brain_dir_str) = locator.extra.get("brain_dir") {
            let bdir = Path::new(brain_dir_str);
            if let Ok(entries) = fs::read_dir(bdir) {
                let mut next_idx = turns.last().map(|t| t.turn_index + 1).unwrap_or(1);
                for e in entries.flatten() {
                    let p = e.path();
                    if p.is_file() && p.extension().and_then(|x| x.to_str()) == Some("md") {
                        if let Ok(md) = fs::read_to_string(&p) {
                            let fname = p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("artifact.md");
                            if !md.trim().is_empty() {
                                turns.push(Turn {
                                    turn_index: next_idx,
                                    role: TurnRole::Assistant,
                                    timestamp_ms: 0,
                                    text: format!(
                                        "[Artifact: {}]\n{}",
                                        fname,
                                        md.chars().take(2000).collect::<String>()
                                    ),
                                    tool_calls: Vec::new(),
                                    files: vec![p.to_string_lossy().to_string()],
                                });
                                next_idx += 1;
                            }
                        }
                    }
                }
            }
        }

        Ok(turns
            .into_iter()
            .filter(|t| t.turn_index >= start)
            .collect())
    }

    fn watch_targets(&self) -> Vec<WatchSpec> {
        let mut specs = Vec::new();
        let root = self.root_dir();
        if root.exists() {
            specs.push(WatchSpec {
                path: root.clone(),
                recursive: false,
                debounce_ms: 2000,
            });
        }
        let ann = self.annotations_dir();
        if ann.exists() {
            specs.push(WatchSpec {
                path: ann,
                recursive: false,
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
        let is_cli_session = session.client_surface == ClientSurface::Cli;

        // Antigravity GUI (`App`) trajectories cannot be resumed in `agy` CLI (`trajectory not found`),
        // so only expose `agy --resume` for genuine CLI sessions (`CORTEX_TRAJECTORY_SOURCE_CLI`).
        if is_cli_session {
            actions.push(SessionAction {
                id: "resume_cli".to_string(),
                label: "Resume in agy CLI".to_string(),
                description: format!("agy --resume {}", session.native_id),
                is_primary: true,
                spec: ActionSpec::ShellCommand {
                    program: "agy".to_string(),
                    args: vec!["--resume".to_string(), session.native_id.clone()],
                    cwd: if session.workspace_path.is_empty() {
                        None
                    } else {
                        Some(session.workspace_path.clone())
                    },
                    display: format!("agy --resume {}", session.native_id),
                },
            });
        }

        let open_target = if !session.workspace_path.is_empty() {
            session.workspace_path.clone()
        } else {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .to_string_lossy()
                .to_string()
        };
        actions.push(SessionAction {
            id: "open_app".to_string(),
            label: "Open in Antigravity App".to_string(),
            description: format!(
                "Open {} in Antigravity and copy '{}' to clipboard for quick search",
                open_target, session.title
            ),
            is_primary: !is_cli_session,
            spec: ActionSpec::OpenPath {
                path: open_target.clone(),
                app: Some("Antigravity".to_string()),
                reveal_in_finder: false,
                clipboard_hint: Some(session.title.clone()),
                display: format!(
                    "Open {} in Antigravity (copied title to clipboard)",
                    open_target
                ),
            },
        });

        if let Some(brain_dir) = session.locator.extra.get("brain_dir") {
            if Path::new(brain_dir).exists() {
                actions.push(SessionAction {
                    id: "reveal_source".to_string(),
                    label: "Reveal Brain Artifacts".to_string(),
                    description: brain_dir.clone(),
                    is_primary: false,
                    spec: ActionSpec::OpenPath {
                        path: brain_dir.clone(),
                        app: None,
                        reveal_in_finder: true,
                        clipboard_hint: None,
                        display: format!("Reveal {}", brain_dir),
                    },
                });
            }
        }

        actions.push(SessionAction {
            id: "copy_uri".to_string(),
            label: "Copy Conversation Link".to_string(),
            description: format!("conversation://{}", session.native_id),
            is_primary: false,
            spec: ActionSpec::CopyText {
                text: format!("conversation://{}", session.native_id),
                display: format!("Copied conversation://{}", session.native_id),
            },
        });
        actions
    }
}

fn parse_agy_transcript(path: &Path) -> Result<Vec<Turn>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut turns = Vec::new();
    let mut idx = 0u32;

    for line in reader.lines() {
        let Ok(line) = line else { continue };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let stype = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
        let ts_ms = v
            .get("created_at")
            .and_then(|x| x.as_str())
            .map(parse_rfc3339_to_ms)
            .unwrap_or(0);

        match stype {
            "USER_INPUT" => {
                let text = v
                    .get("content")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if !text.is_empty() {
                    idx += 1;
                    turns.push(Turn {
                        turn_index: idx,
                        role: TurnRole::User,
                        timestamp_ms: ts_ms,
                        text,
                        tool_calls: Vec::new(),
                        files: Vec::new(),
                    });
                }
            }
            "PLANNER_RESPONSE" => {
                let text = v
                    .get("response")
                    .or_else(|| v.get("content"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let mut tool_calls = Vec::new();
                if let Some(arr) = v.get("tool_calls").and_then(|x| x.as_array()) {
                    for tc in arr {
                        let name = tc
                            .get("name")
                            .and_then(|x| x.as_str())
                            .unwrap_or("tool")
                            .to_string();
                        let target = tc
                            .get("arguments")
                            .or_else(|| tc.get("args"))
                            .map(|x| x.to_string())
                            .unwrap_or_default();
                        tool_calls.push(ToolCallSummary {
                            name,
                            target,
                            files: Vec::new(),
                            error_excerpt: None,
                        });
                    }
                }
                if !text.is_empty() || !tool_calls.is_empty() {
                    idx += 1;
                    turns.push(Turn {
                        turn_index: idx,
                        role: TurnRole::Assistant,
                        timestamp_ms: ts_ms,
                        text,
                        tool_calls,
                        files: Vec::new(),
                    });
                }
            }
            "ERROR_MESSAGE" => {
                let err = v
                    .get("error")
                    .or_else(|| v.get("content"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if !err.is_empty() {
                    idx += 1;
                    turns.push(Turn {
                        turn_index: idx,
                        role: TurnRole::System,
                        timestamp_ms: ts_ms,
                        text: format!("[Error] {}", err),
                        tool_calls: Vec::new(),
                        files: Vec::new(),
                    });
                }
            }
            _ => {}
        }
    }
    Ok(turns)
}

fn parse_agy_fts_fallback(db_path: &Path, conv_id: &str) -> Result<Vec<Turn>> {
    let conn = open_readonly(db_path)?;
    if !table_exists(&conn, "conversations_fts") {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT chunk_index, user_body, agent_body FROM conversations_fts WHERE conversation_id = ?1 ORDER BY CAST(chunk_index AS INTEGER) ASC",
    )?;
    let rows = stmt.query_map([conv_id], |r| {
        Ok((
            r.get::<_, String>(1).unwrap_or_default(),
            r.get::<_, String>(2).unwrap_or_default(),
        ))
    })?;
    let mut turns = Vec::new();
    let mut idx = 0u32;
    for r in rows.flatten() {
        let (u, a) = r;
        if !u.trim().is_empty() {
            idx += 1;
            turns.push(Turn {
                turn_index: idx,
                role: TurnRole::User,
                timestamp_ms: 0,
                text: u,
                tool_calls: Vec::new(),
                files: Vec::new(),
            });
        }
        if !a.trim().is_empty() {
            idx += 1;
            turns.push(Turn {
                turn_index: idx,
                role: TurnRole::Assistant,
                timestamp_ms: 0,
                text: a,
                tool_calls: Vec::new(),
                files: Vec::new(),
            });
        }
    }
    Ok(turns)
}

fn parse_workspace_uris(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with('[') {
        if let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed) {
            if let Some(first) = arr.first() {
                return clean_uri(first);
            }
        }
    }
    clean_uri(trimmed.split(',').next().unwrap_or(trimmed))
}

fn clean_uri(uri: &str) -> String {
    let s = uri.trim().trim_matches('"');
    let stripped = s.strip_prefix("file://").unwrap_or(s);
    urlencoding::decode(stripped)
        .map(|d| d.into_owned())
        .unwrap_or_else(|_| stripped.to_string())
}

fn extract_pbtxt_quoted_field(content: &str, key: &str) -> Option<String> {
    let start = content.find(key)? + key.len();
    let rest = content[start..].trim_start();
    let after_quote = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = after_quote.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                match next {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            }
        } else if c == '"' {
            break;
        } else {
            out.push(c);
        }
    }
    if out.trim().is_empty() {
        None
    } else {
        Some(out.trim().to_string())
    }
}
