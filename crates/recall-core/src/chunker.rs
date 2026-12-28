use crate::tokenizer::tokenize_for_fts;
use recall_protocol::{SessionMeta, Turn, TurnRole};
use std::collections::BTreeSet;

const MAX_EXCERPT_CHARS: usize = 3200;
const MAX_TURN_TEXT_CHARS: usize = 2400;

#[derive(Debug, Clone)]
pub struct BuiltChunk {
    pub turn_start: u32,
    pub turn_end: u32,
    pub role_summary: String,
    pub raw_excerpt: String,
    pub title_tokens: String,
    pub workspace_tokens: String,
    pub user_tokens: String,
    pub assistant_tokens: String,
    pub tools_tokens: String,
    pub files: Vec<String>,
    pub timestamp_ms: i64,
}

/// Group conversation turns into high-signal chunks (typically 1 user turn + following assistant/tool turns).
pub fn build_chunks(session: &SessionMeta, turns: &[Turn]) -> Vec<BuiltChunk> {
    let title_tokens = tokenize_for_fts(&session.title);
    let workspace_tokens = tokenize_for_fts(&session.workspace_path);

    if turns.is_empty() {
        // Still create a metadata-only chunk so title/preview/workspace are always searchable!
        let fallback_text = if !session.preview.is_empty() {
            session.preview.clone()
        } else {
            session.title.clone()
        };
        return vec![BuiltChunk {
            turn_start: 0,
            turn_end: 0,
            role_summary: "meta".to_string(),
            raw_excerpt: truncate_chars(&fallback_text, MAX_EXCERPT_CHARS),
            title_tokens,
            workspace_tokens,
            user_tokens: tokenize_for_fts(&session.preview),
            assistant_tokens: String::new(),
            tools_tokens: tokenize_for_fts(&session.git_branch),
            files: Vec::new(),
            timestamp_ms: session.updated_at_ms,
        }];
    }

    let mut chunks = Vec::new();
    let mut group: Vec<&Turn> = Vec::new();
    let mut group_chars: usize = 0;

    let flush = |group: &[&Turn], chunks: &mut Vec<BuiltChunk>| {
        if group.is_empty() {
            return;
        }
        let turn_start = group.first().map(|t| t.turn_index).unwrap_or(0);
        let turn_end = group.last().map(|t| t.turn_index).unwrap_or(turn_start);
        let timestamp_ms = group
            .last()
            .map(|t| t.timestamp_ms)
            .filter(|&ts| ts > 0)
            .unwrap_or(session.updated_at_ms);

        let mut user_buf = String::new();
        let mut assistant_buf = String::new();
        let mut tools_buf = String::new();
        let mut excerpt = String::new();
        let mut files = BTreeSet::new();
        let mut has_user = false;
        let mut has_assistant = false;

        for turn in group {
            let clean_text = truncate_chars(turn.text.trim(), MAX_TURN_TEXT_CHARS);
            match turn.role {
                TurnRole::User => {
                    has_user = true;
                    if !clean_text.is_empty() {
                        if !user_buf.is_empty() {
                            user_buf.push('\n');
                        }
                        user_buf.push_str(&clean_text);
                        append_excerpt(&mut excerpt, "User", &clean_text);
                    }
                }
                TurnRole::Assistant => {
                    has_assistant = true;
                    if !clean_text.is_empty() {
                        if !assistant_buf.is_empty() {
                            assistant_buf.push('\n');
                        }
                        assistant_buf.push_str(&clean_text);
                        append_excerpt(&mut excerpt, "Assistant", &clean_text);
                    }
                }
                TurnRole::Tool | TurnRole::System => {
                    if !clean_text.is_empty() {
                        if !tools_buf.is_empty() {
                            tools_buf.push('\n');
                        }
                        tools_buf.push_str(&truncate_chars(&clean_text, 400));
                    }
                }
            }

            for f in &turn.files {
                if !f.is_empty() {
                    files.insert(f.clone());
                }
            }
            for tc in &turn.tool_calls {
                if !tools_buf.is_empty() {
                    tools_buf.push(' ');
                }
                tools_buf.push_str(&tc.name);
                if !tc.target.is_empty() {
                    tools_buf.push(' ');
                    tools_buf.push_str(&truncate_chars(&tc.target, 200));
                }
                if let Some(err) = &tc.error_excerpt {
                    tools_buf.push(' ');
                    tools_buf.push_str(&truncate_chars(err, 250));
                }
                for f in &tc.files {
                    if !f.is_empty() {
                        files.insert(f.clone());
                    }
                }
            }
        }

        for f in &files {
            if !tools_buf.is_empty() {
                tools_buf.push(' ');
            }
            tools_buf.push_str(f);
        }

        if excerpt.is_empty() && !tools_buf.is_empty() {
            excerpt = format!("[Tools] {}", truncate_chars(&tools_buf, 600));
        }

        let role_summary = match (has_user, has_assistant) {
            (true, true) => "qa",
            (true, false) => "user",
            (false, true) => "assistant",
            (false, false) => "tool",
        }
        .to_string();

        chunks.push(BuiltChunk {
            turn_start,
            turn_end,
            role_summary,
            raw_excerpt: truncate_chars(&excerpt, MAX_EXCERPT_CHARS),
            title_tokens: title_tokens.clone(),
            workspace_tokens: workspace_tokens.clone(),
            user_tokens: tokenize_for_fts(&user_buf),
            assistant_tokens: tokenize_for_fts(&assistant_buf),
            tools_tokens: tokenize_for_fts(&tools_buf),
            files: files.into_iter().collect(),
            timestamp_ms,
        });
    };

    for turn in turns {
        let is_new_user_turn = turn.role == TurnRole::User && !group.is_empty();
        let turn_len = turn.text.chars().count().min(MAX_TURN_TEXT_CHARS);
        let would_overflow =
            !group.is_empty() && (group_chars + turn_len > 3600 || group.len() >= 8);

        if is_new_user_turn || would_overflow {
            flush(&group, &mut chunks);
            group.clear();
            group_chars = 0;
        }
        group.push(turn);
        group_chars += turn_len;
    }
    flush(&group, &mut chunks);

    chunks
}

fn append_excerpt(buf: &mut String, role: &str, text: &str) {
    if buf.chars().count() >= MAX_EXCERPT_CHARS {
        return;
    }
    if !buf.is_empty() {
        buf.push_str("\n\n");
    }
    buf.push_str(role);
    buf.push_str(": ");
    buf.push_str(text);
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut iter = s.chars();
    let collected: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        format!("{}…", collected)
    } else {
        collected
    }
}
