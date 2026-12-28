use anyhow::{anyhow, Context, Result};
use chrono::{Duration, Utc};
use recall_core::{redact_secrets, IndexDb, RecallConfig, SearchRequest};
use recall_providers::ProviderRegistry;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AskOptions {
    pub question: String,
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub workspace_contains: Option<String>,
    #[serde(default)]
    pub model_override: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Citation {
    pub uid: String,
    pub provider_id: String,
    pub client_surface: String,
    pub is_archived: bool,
    pub title: String,
    pub workspace_path: String,
    pub turn_start: u32,
    pub turn_end: u32,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AskEvent {
    Status { message: String },
    ToolCall { name: String, summary: String },
    Final { response: AskResponse },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskResponse {
    pub answer: String,
    pub citations: Vec<Citation>,
    pub steps_taken: usize,
    pub model: String,
}

pub struct AgenticSearcher {
    http: Client,
    config: RecallConfig,
}

impl AgenticSearcher {
    pub fn new(config: RecallConfig) -> Self {
        let http = Client::builder()
            .timeout(std::time::Duration::from_secs(90))
            .build()
            .unwrap_or_default();
        Self { http, config }
    }

    /// Execute multi-turn Agentic Search against local SQLite FTS5 using a cloud OpenAI-compatible LLM.
    /// Zero local model storage required. Secrets are scrubbed before any snippet leaves the machine.
    pub async fn ask<F>(
        &self,
        db_path: &Path,
        registry: &ProviderRegistry,
        opts: &AskOptions,
        mut on_event: F,
    ) -> Result<AskResponse>
    where
        F: FnMut(AskEvent),
    {
        let api_key = self.config.llm.resolved_api_key().ok_or_else(|| {
            anyhow!(
                "No cloud LLM API key configured. Set RECALL_API_KEY / OPENAI_API_KEY or configure [llm] in {}",
                RecallConfig::config_path().display()
            )
        })?;
        let api_base = self.config.llm.resolved_api_base();
        let model = opts
            .model_override
            .clone()
            .unwrap_or_else(|| self.config.llm.resolved_model());
        let max_steps = self.config.llm.max_agent_steps.clamp(1, 8);

        let now_str = Utc::now().format("%Y-%m-%d %H:%M UTC").to_string();
        let scope_hint = build_scope_hint(opts);

        let system_prompt = format!(
            r#"You are Recall, an expert AI search assistant over the user's local coding agent sessions (Cursor IDE/CLI, Codex App/CLI, Antigravity App/CLI, OpenCode, and external providers — including archived sessions).
Current time: {now_str}.
{scope_hint}

Workflow:
1. Call `search_sessions` with 2-3 SHORT, focused queries (1-2 keywords per query; put synonyms in SEPARATE array items, never combine English+Chinese synonyms in a single string).
2. Prefer active (non-archived) sessions when both active and archived sessions match equally well, while still surfacing archived sessions when relevant.
3. Inspect candidate snippets and `matched_turn_start`/`matched_turn_end`. When a session is relevant, call `read_session_turns` centered near `matched_turn_start` (e.g. `start_turn = matched_turn_start - 2`, `end_turn = matched_turn_end + 4`) rather than starting from turn 1 on long sessions.
4. Keep tool usage efficient (typically 1 search + 1-2 targeted reads), then write a concise, well-structured answer in the user's language.
5. Cite concrete sessions inline like `[provider · title · Turn #N]` (mention `archived` if archived).
6. Never fabricate details and never output raw XML/DSML tool markup."#
        );

        let tools = json!([
            {
                "type": "function",
                "function": {
                    "name": "search_sessions",
                    "description": "Search local coding agent sessions (including archived) via fast FTS5 + fuzzy matching. Put each synonym or keyword phrase as a SEPARATE short item in `queries`.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "queries": {
                                "type": "array",
                                "items": { "type": "string" },
                                "description": "1 to 3 SHORT queries (1-2 words each; put synonyms in separate items, e.g. ['redis timeout', 'MaxIdleConns', 'connection pool'])"
                            },
                            "providers": {
                                "type": "array",
                                "items": { "type": "string" },
                                "description": "Optional provider filter: cursor, codex, antigravity, opencode"
                            },
                            "archived": {
                                "type": "string",
                                "enum": ["all", "only_archived", "only_active"],
                                "description": "Filter by archive state (default: all)"
                            },
                            "workspace": {
                                "type": "string",
                                "description": "Optional workspace path substring (e.g. my-service)"
                            },
                            "after_days": {
                                "type": "integer",
                                "description": "Optional recency window in days (e.g. 7, 30)"
                            },
                            "limit": {
                                "type": "integer",
                                "description": "Max sessions to return (default 8, max 15)"
                            }
                        },
                        "required": ["queries"]
                    }
                }
            },
            {
                "type": "function",
                "function": {
                    "name": "read_session_turns",
                    "description": "Read exact conversation turns from a specific session UID. Pass `start_turn` near `matched_turn_start` from search_sessions to jump straight to the relevant discussion.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "uid": {
                                "type": "string",
                                "description": "Full session UID from search_sessions (e.g. codex:00000001)"
                            },
                            "start_turn": {
                                "type": "integer",
                                "description": "1-based starting turn index (center near matched_turn_start)"
                            },
                            "end_turn": {
                                "type": "integer",
                                "description": "1-based ending turn index inclusive (default start_turn + 8)"
                            }
                        },
                        "required": ["uid"]
                    }
                }
            }
        ]);

        let mut messages: Vec<Value> = vec![
            json!({ "role": "system", "content": system_prompt }),
            json!({ "role": "user", "content": opts.question }),
        ];

        let mut candidate_map: BTreeMap<String, Citation> = BTreeMap::new();
        let mut candidate_order: Vec<String> = Vec::new();
        let mut read_uids: Vec<String> = Vec::new();

        on_event(AskEvent::Status {
            message: format!("Planning search with {}...", model),
        });

        for step in 0..max_steps {
            let steps_taken = step + 1;
            let is_final_step = step + 1 >= max_steps;

            if is_final_step {
                messages.push(json!({
                    "role": "user",
                    "content": "You have reached the tool-call limit. Do not call any more tools. Provide your final grounded answer now based on the sessions retrieved so far, with concise citations."
                }));
            }

            let mut body = json!({
                "model": model,
                "messages": messages,
                "temperature": 0.2,
                "tools": tools.clone(),
                "tool_choice": if is_final_step { json!("none") } else { json!("auto") }
            });

            let resp = match self.call_chat_completions(&api_base, &api_key, &body).await {
                Ok(r) => r,
                Err(_) if is_final_step => {
                    if let Some(m) = body.as_object_mut() {
                        m.remove("tools");
                        m.remove("tool_choice");
                    }
                    self.call_chat_completions(&api_base, &api_key, &body)
                        .await?
                }
                Err(e) => return Err(e),
            };

            let choice = resp
                .get("choices")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("message"))
                .ok_or_else(|| anyhow!("unexpected LLM response: {}", resp))?;

            let tool_calls = if is_final_step {
                Vec::new()
            } else {
                choice
                    .get("tool_calls")
                    .and_then(|t| t.as_array())
                    .cloned()
                    .unwrap_or_default()
            };

            if tool_calls.is_empty() {
                let raw_answer = choice
                    .get("content")
                    .and_then(|c| c.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();

                let answer = if contains_leaked_tool_markup(&raw_answer) && !is_final_step {
                    messages.push(json!({
                        "role": "user",
                        "content": "Please provide only the final user-facing summary in plain Markdown without any tool-call tags."
                    }));
                    continue;
                } else {
                    strip_leaked_tool_markup(&raw_answer)
                };

                let citations = select_relevant_citations(
                    &answer,
                    &read_uids,
                    &candidate_order,
                    &candidate_map,
                );
                let response = AskResponse {
                    answer,
                    citations,
                    steps_taken,
                    model,
                };
                on_event(AskEvent::Final {
                    response: response.clone(),
                });
                return Ok(response);
            }

            // Record assistant tool_calls message
            messages.push(choice.clone());

            for tc in tool_calls {
                let tc_id = tc
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("call_1")
                    .to_string();
                let fname = tc
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let raw_args = tc
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("{}");
                let args: Value = serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}));

                let tool_output = match fname {
                    "search_sessions" => {
                        let summary = args
                            .get("queries")
                            .and_then(|q| q.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str())
                                    .collect::<Vec<_>>()
                                    .join(" | ")
                            })
                            .unwrap_or_else(|| raw_args.to_string());
                        on_event(AskEvent::ToolCall {
                            name: "search_sessions".to_string(),
                            summary,
                        });
                        self.exec_search_sessions(
                            db_path,
                            opts,
                            &args,
                            &mut candidate_map,
                            &mut candidate_order,
                        )?
                    }
                    "read_session_turns" => {
                        let uid = args.get("uid").and_then(|v| v.as_str()).unwrap_or("");
                        let start = args.get("start_turn").and_then(|v| v.as_u64()).unwrap_or(1);
                        let end = args
                            .get("end_turn")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(start + 8);
                        on_event(AskEvent::ToolCall {
                            name: "read_session_turns".to_string(),
                            summary: format!("{} (turns {}..{})", uid, start, end),
                        });
                        if !uid.is_empty() && !read_uids.iter().any(|u| u == uid) {
                            read_uids.push(uid.to_string());
                        }
                        self.exec_read_turns(db_path, registry, &args, &mut candidate_map)?
                    }
                    other => json!({ "error": format!("unknown tool {}", other) }).to_string(),
                };

                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": tc_id,
                    "content": tool_output
                }));
            }
        }

        Err(anyhow!(
            "Agentic search reached max steps without final answer"
        ))
    }

    async fn call_chat_completions(
        &self,
        api_base: &str,
        api_key: &str,
        body: &Value,
    ) -> Result<Value> {
        let url = format!("{}/chat/completions", api_base.trim_end_matches('/'));
        let mut last_err = None;
        for attempt in 0..2 {
            let mut req = self
                .http
                .post(&url)
                .bearer_auth(api_key)
                .header("Content-Type", "application/json");
            for (k, v) in &self.config.llm.extra_headers {
                req = req.header(k, v);
            }
            match req.json(body).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    match resp.text().await {
                        Ok(text) => {
                            if !status.is_success() {
                                return Err(anyhow!("LLM API error ({}): {}", status, text));
                            }
                            return serde_json::from_str(&text)
                                .with_context(|| format!("parse LLM response: {}", text));
                        }
                        Err(e) if attempt == 0 => {
                            last_err = Some(anyhow!("read response body: {}", e));
                            continue;
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                Err(e) if attempt == 0 => {
                    last_err = Some(anyhow!("POST {}: {}", url, e));
                    continue;
                }
                Err(e) => return Err(e).with_context(|| format!("POST {}", url)),
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow!("POST {} failed", url)))
    }

    fn exec_search_sessions(
        &self,
        db_path: &Path,
        user_opts: &AskOptions,
        args: &Value,
        cited_map: &mut BTreeMap<String, Citation>,
        candidate_order: &mut Vec<String>,
    ) -> Result<String> {
        let db = IndexDb::open(db_path)?;
        let queries: Vec<String> = args
            .get("queries")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .take(3)
                    .collect()
            })
            .unwrap_or_default();

        let mut providers: Vec<String> = if !user_opts.providers.is_empty() {
            user_opts.providers.clone()
        } else {
            args.get("providers")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default()
        };
        providers.retain(|p| !p.trim().is_empty());

        let archived =
            user_opts
                .archived
                .or_else(|| match args.get("archived").and_then(|v| v.as_str()) {
                    Some("only_archived") => Some(true),
                    Some("only_active") => Some(false),
                    _ => None,
                });

        let workspace = user_opts.workspace_contains.clone().or_else(|| {
            args.get("workspace")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        });

        let after_ms = args
            .get("after_days")
            .and_then(|v| v.as_i64())
            .filter(|&d| d > 0)
            .map(|d| (Utc::now() - Duration::days(d)).timestamp_millis());

        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| n.clamp(1, 15) as usize)
            .unwrap_or(8);

        let mut fused: BTreeMap<String, (f64, recall_core::SearchHit)> = BTreeMap::new();
        let query_list = if queries.is_empty() {
            vec![String::new()]
        } else {
            queries
        };

        for q in query_list {
            let req = SearchRequest {
                query: q,
                providers: providers.clone(),
                surfaces: Vec::new(),
                archived,
                exclude_subagents: false,
                workspace_contains: workspace.clone(),
                after_ms,
                limit,
            };
            let hits = db.search(&req)?;
            for (rank, hit) in hits.into_iter().enumerate() {
                if self
                    .config
                    .is_workspace_ai_ignored(&hit.session.workspace_path)
                {
                    continue;
                }
                let active_weight = if hit.session.is_archived { 0.72 } else { 1.25 };
                let rrf = active_weight / (60.0 + (rank as f64) + 1.0);
                fused
                    .entry(hit.session.uid.clone())
                    .and_modify(|(s, _)| *s += rrf)
                    .or_insert((rrf, hit));
            }
        }

        let mut ranked: Vec<(f64, recall_core::SearchHit)> = fused.into_values().collect();
        ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        ranked.truncate(limit);

        let mut out_items = Vec::new();
        for (_, hit) in ranked {
            let snippet = self.maybe_redact(&hit.snippet);
            let title = self.maybe_redact(&hit.session.title);

            if !candidate_order.iter().any(|u| u == &hit.session.uid) {
                candidate_order.push(hit.session.uid.clone());
            }

            cited_map
                .entry(hit.session.uid.clone())
                .or_insert_with(|| Citation {
                    uid: hit.session.uid.clone(),
                    provider_id: hit.session.provider_id.clone(),
                    client_surface: hit.session.client_surface.as_str().to_string(),
                    is_archived: hit.session.is_archived,
                    title: hit.session.title.clone(),
                    workspace_path: hit.session.workspace_path.clone(),
                    turn_start: hit.matched_turn_start,
                    turn_end: hit.matched_turn_end,
                    snippet: hit.snippet.clone(),
                });

            out_items.push(json!({
                "uid": hit.session.uid,
                "provider": hit.session.provider_id,
                "surface": hit.session.client_surface.as_str(),
                "archived": hit.session.is_archived,
                "title": title,
                "workspace": hit.session.workspace_path,
                "updated_at": chrono::DateTime::from_timestamp_millis(hit.session.updated_at_ms)
                    .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default(),
                "matched_turn_start": hit.matched_turn_start,
                "matched_turn_end": hit.matched_turn_end,
                "total_turns": hit.session.turn_count,
                "snippet": snippet
            }));
        }

        Ok(json!({ "hits": out_items }).to_string())
    }

    fn exec_read_turns(
        &self,
        db_path: &Path,
        registry: &ProviderRegistry,
        args: &Value,
        cited_map: &mut BTreeMap<String, Citation>,
    ) -> Result<String> {
        let db = IndexDb::open(db_path)?;
        let uid = args.get("uid").and_then(|v| v.as_str()).unwrap_or("");
        let Some(sess) = db.get_session(uid)? else {
            return Ok(json!({ "error": "session not found" }).to_string());
        };
        if self.config.is_workspace_ai_ignored(&sess.workspace_path) {
            return Ok(json!({ "error": "workspace excluded by .recallignore" }).to_string());
        }

        let start_turn = args.get("start_turn").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
        let end_turn = args
            .get("end_turn")
            .and_then(|v| v.as_u64())
            .unwrap_or((start_turn + 8) as u64) as u32;

        // Fetch live turns via provider if available, else fall back to indexed chunks
        let mut rendered_turns = Vec::new();
        if let Some(provider) = registry.by_id(&sess.provider_id) {
            if let Ok(turns) = provider.fetch_turns(&sess.locator, Some(start_turn)) {
                for t in turns
                    .into_iter()
                    .filter(|t| t.turn_index <= end_turn)
                    .take(12)
                {
                    let clean_text =
                        self.maybe_redact(&t.text.chars().take(1800).collect::<String>());
                    rendered_turns.push(json!({
                        "turn": t.turn_index,
                        "role": t.role.as_str(),
                        "text": clean_text,
                        "tools": t.tool_calls.iter().map(|tc| tc.name.clone()).collect::<Vec<_>>()
                    }));
                }
            }
        }

        if rendered_turns.is_empty() {
            let chunks = db.get_chunks(&sess.uid, 30)?;
            for c in chunks {
                if c.turn_end >= start_turn && c.turn_start <= end_turn {
                    rendered_turns.push(json!({
                        "turn_range": format!("{}-{}", c.turn_start, c.turn_end),
                        "text": self.maybe_redact(&c.raw_excerpt)
                    }));
                }
            }
        }

        cited_map
            .entry(sess.uid.clone())
            .or_insert_with(|| Citation {
                uid: sess.uid.clone(),
                provider_id: sess.provider_id.clone(),
                client_surface: sess.client_surface.as_str().to_string(),
                is_archived: sess.is_archived,
                title: sess.title.clone(),
                workspace_path: sess.workspace_path.clone(),
                turn_start: start_turn,
                turn_end: end_turn,
                snippet: sess.preview.clone(),
            });

        Ok(json!({
            "uid": sess.uid,
            "title": self.maybe_redact(&sess.title),
            "provider": sess.provider_id,
            "archived": sess.is_archived,
            "workspace": sess.workspace_path,
            "turns": rendered_turns
        })
        .to_string())
    }

    fn maybe_redact(&self, text: &str) -> String {
        if self.config.llm.redact_before_send {
            redact_secrets(text)
        } else {
            text.to_string()
        }
    }
}

fn build_scope_hint(opts: &AskOptions) -> String {
    let mut parts = Vec::new();
    if !opts.providers.is_empty() {
        parts.push(format!(
            "Restrict providers to: {}",
            opts.providers.join(", ")
        ));
    }
    match opts.archived {
        Some(true) => parts.push("Restrict to archived sessions only.".to_string()),
        Some(false) => parts.push("Restrict to active (non-archived) sessions only.".to_string()),
        None => parts.push("Search BOTH active and archived sessions by default.".to_string()),
    }
    if let Some(ws) = &opts.workspace_contains {
        parts.push(format!("Restrict workspace containing: {}", ws));
    }
    parts.join("\n")
}

fn contains_leaked_tool_markup(text: &str) -> bool {
    text.contains("DSML") || text.contains("<tool_call>") || text.contains("</invoke>")
}

fn strip_leaked_tool_markup(text: &str) -> String {
    for marker in [
        "<\u{ff5c}DSML",
        "<\u{ff5c}\u{ff5c}DSML",
        "<|DSML",
        "<tool_call>",
    ] {
        if let Some(idx) = text.find(marker) {
            return text[..idx].trim().to_string();
        }
    }
    text.to_string()
}

fn select_relevant_citations(
    answer: &str,
    read_uids: &[String],
    candidate_order: &[String],
    candidates: &BTreeMap<String, Citation>,
) -> Vec<Citation> {
    let mut selected = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // 1. Sessions explicitly read by the AI agent (highest confidence)
    for uid in read_uids {
        if let Some(c) = candidates.get(uid) {
            if seen.insert(c.uid.clone()) {
                selected.push(c.clone());
            }
        }
    }

    // 2. Sessions explicitly referenced by title or UID in the final answer
    let answer_lower = answer.to_ascii_lowercase();
    for uid in candidate_order {
        let Some(c) = candidates.get(uid) else {
            continue;
        };
        if seen.contains(&c.uid) {
            continue;
        }
        let title_hit = !c.title.is_empty()
            && c.title.chars().count() >= 4
            && answer_lower.contains(&c.title.to_ascii_lowercase());
        let uid_hit = answer_lower.contains(&c.uid.to_ascii_lowercase());
        if title_hit || uid_hit {
            seen.insert(c.uid.clone());
            selected.push(c.clone());
        }
    }

    // 3. Remaining top-ranked candidate sessions discovered during search
    for uid in candidate_order {
        if selected.len() >= 10 {
            break;
        }
        if let Some(c) = candidates.get(uid) {
            if seen.insert(c.uid.clone()) {
                selected.push(c.clone());
            }
        }
    }

    // Partition active sessions ahead of archived sessions while preserving tier order within each group.
    let (mut active, archived): (Vec<_>, Vec<_>) =
        selected.into_iter().partition(|c| !c.is_archived);
    active.extend(archived);
    active.truncate(10);
    active
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_citation(uid: &str, title: &str) -> Citation {
        Citation {
            uid: uid.to_string(),
            provider_id: "codex".to_string(),
            client_surface: "cli".to_string(),
            is_archived: false,
            title: title.to_string(),
            workspace_path: "/workspace/demo".to_string(),
            turn_start: 1,
            turn_end: 3,
            snippet: "sample snippet".to_string(),
        }
    }

    #[test]
    fn strips_deepseek_dsml_and_tool_call_markup() {
        let leaked = "Found the root cause.\n\n<\u{ff5c}DSML\u{ff5c}function_calls><\u{ff5c}DSML\u{ff5c}invoke name=\"read_session_turns\">";
        assert!(contains_leaked_tool_markup(leaked));
        assert_eq!(strip_leaked_tool_markup(leaked), "Found the root cause.");

        let xml_leaked = "Summary text.<tool_call>{\"name\":\"search_sessions\"}</tool_call>";
        assert!(contains_leaked_tool_markup(xml_leaked));
        assert_eq!(strip_leaked_tool_markup(xml_leaked), "Summary text.");
    }

    #[test]
    fn selects_read_and_mentioned_citations_first() {
        let mut candidates = BTreeMap::new();
        candidates.insert(
            "codex:1".to_string(),
            sample_citation("codex:1", "Additional Ranked Match"),
        );
        let mut archived_read = sample_citation("cursor:4", "Old Archived Investigation");
        archived_read.is_archived = true;
        candidates.insert("cursor:4".to_string(), archived_read);
        candidates.insert(
            "codex:2".to_string(),
            sample_citation("codex:2", "Fix Redis Pool Timeout"),
        );
        candidates.insert(
            "cursor:3".to_string(),
            sample_citation("cursor:3", "OAuth Token Refresh"),
        );

        let read_uids = vec!["cursor:4".to_string(), "cursor:3".to_string()];
        let order = vec![
            "codex:1".to_string(),
            "cursor:4".to_string(),
            "codex:2".to_string(),
            "cursor:3".to_string(),
        ];
        let answer = "We solved it in [codex · Fix Redis Pool Timeout · Turn #2].";
        let selected = select_relevant_citations(answer, &read_uids, &order, &candidates);

        let uids: Vec<&str> = selected.iter().map(|c| c.uid.as_str()).collect();
        // Active sessions come first (read -> mentioned -> ranked), followed by archived sessions.
        assert_eq!(uids, vec!["cursor:3", "codex:2", "codex:1", "cursor:4"]);
    }
}
