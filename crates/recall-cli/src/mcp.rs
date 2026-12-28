use anyhow::Result;
use recall_core::{redact_secrets, IndexDb, RecallConfig, SearchRequest};
use recall_providers::ProviderRegistry;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

/// Minimal JSON-RPC 2.0 MCP Server over stdio so Cursor, Codex, Antigravity,
/// and OpenCode can query each other's active & archived sessions directly!
pub fn run_mcp_stdio(
    db: &IndexDb,
    registry: &ProviderRegistry,
    config: &RecallConfig,
) -> Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        let Some(id_val) = id else {
            // Notification (e.g. notifications/initialized) — no reply
            continue;
        };

        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "recall", "version": env!("CARGO_PKG_VERSION") }
            })),
            "tools/list" => Ok(json!({
                "tools": [
                    {
                        "name": "search_sessions",
                        "description": "Search local coding agent sessions across Cursor, Codex, Antigravity (IDE & CLI), OpenCode, and external providers — including archived sessions.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "query": { "type": "string", "description": "Search keywords or DSL (@codex @archived in:repo after:7d)" },
                                "providers": { "type": "array", "items": { "type": "string" } },
                                "archived": { "type": "boolean", "description": "true = only archived, false = only active, omit = both" },
                                "limit": { "type": "integer", "default": 10 }
                            },
                            "required": ["query"]
                        }
                    },
                    {
                        "name": "read_session_turns",
                        "description": "Read normalized conversation turns from a session UID.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "uid": { "type": "string" },
                                "start_turn": { "type": "integer", "default": 1 },
                                "end_turn": { "type": "integer", "default": 12 }
                            },
                            "required": ["uid"]
                        }
                    }
                ]
            })),
            "tools/call" => handle_tool_call(db, registry, config, &params),
            _ => Err(format!("Method not found: {}", method)),
        };

        let resp = match result {
            Ok(val) => json!({ "jsonrpc": "2.0", "id": id_val, "result": val }),
            Err(msg) => json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "error": { "code": -32601, "message": msg }
            }),
        };

        writeln!(stdout, "{}", serde_json::to_string(&resp)?)?;
        stdout.flush()?;
    }

    Ok(())
}

fn handle_tool_call(
    db: &IndexDb,
    registry: &ProviderRegistry,
    config: &RecallConfig,
    params: &Value,
) -> std::result::Result<Value, String> {
    let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    match name {
        "search_sessions" => {
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let providers = args
                .get("providers")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let archived = args.get("archived").and_then(|v| v.as_bool());
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;

            let hits = db
                .search(&SearchRequest {
                    query,
                    providers,
                    surfaces: Vec::new(),
                    archived,
                    exclude_subagents: false,
                    workspace_contains: None,
                    after_ms: None,
                    limit,
                })
                .map_err(|e| e.to_string())?;

            let payload: Vec<Value> = hits
                .into_iter()
                .filter(|h| !config.is_workspace_ai_ignored(&h.session.workspace_path))
                .map(|h| {
                    json!({
                        "uid": h.session.uid,
                        "provider": h.session.provider_id,
                        "surface": h.session.client_surface.as_str(),
                        "archived": h.session.is_archived,
                        "title": redact_secrets(&h.session.title),
                        "workspace": h.session.workspace_path,
                        "matched_turns": [h.matched_turn_start, h.matched_turn_end],
                        "snippet": redact_secrets(&h.snippet)
                    })
                })
                .collect();

            Ok(json!({
                "content": [{ "type": "text", "text": serde_json::to_string_pretty(&payload).unwrap_or_default() }]
            }))
        }
        "read_session_turns" => {
            let uid = args.get("uid").and_then(|v| v.as_str()).unwrap_or("");
            let start = args.get("start_turn").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
            let end = args.get("end_turn").and_then(|v| v.as_u64()).unwrap_or(12) as u32;
            let sess = db
                .get_session(uid)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("Session '{}' not found", uid))?;
            if config.is_workspace_ai_ignored(&sess.workspace_path) {
                return Err("Workspace excluded by .recallignore".to_string());
            }
            let turns = registry
                .by_id(&sess.provider_id)
                .and_then(|p| p.fetch_turns(&sess.locator, Some(start)).ok())
                .unwrap_or_default();
            let items: Vec<Value> = turns
                .into_iter()
                .filter(|t| t.turn_index <= end)
                .map(|t| {
                    json!({
                        "turn": t.turn_index,
                        "role": t.role.as_str(),
                        "text": redact_secrets(&t.text)
                    })
                })
                .collect();
            Ok(json!({
                "content": [{ "type": "text", "text": serde_json::to_string_pretty(&items).unwrap_or_default() }]
            }))
        }
        other => Err(format!("Unknown tool: {}", other)),
    }
}
