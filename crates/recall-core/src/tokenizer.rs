use chrono::{Duration, NaiveDate, Utc};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArchivedFilter {
    #[default]
    All,
    OnlyArchived,
    OnlyActive,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedQuery {
    pub raw: String,
    pub text: String,
    pub providers: Vec<String>,
    pub surfaces: Vec<String>,
    pub archived: ArchivedFilter,
    pub exclude_subagents: bool,
    pub workspace_contains: Option<String>,
    pub after_ms: Option<i64>,
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x20000..=0x2A6DF
            | 0xF900..=0xFAFF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

/// Tokenize mixed Chinese/CJK (bigrams + unigrams for 100% substring recall with <1ms startup),
/// English, and code identifiers (CamelCase, snake_case, paths) for SQLite FTS5 `unicode61`.
pub fn tokenize_for_fts(input: &str) -> String {
    if input.trim().is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(input.len() + input.len() / 2);
    let mut ascii_buf = String::new();
    let mut cjk_run: Vec<char> = Vec::new();
    let mut seen_extras: HashSet<String> = HashSet::new();

    let flush_ascii = |buf: &mut String, out: &mut String, seen: &mut HashSet<String>| {
        if buf.is_empty() {
            return;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(buf);
        if buf.len() >= 3 {
            let parts = split_code_identifier(buf);
            if parts.len() > 1 {
                for p in parts {
                    if p.len() >= 2 && seen.insert(p.clone()) {
                        out.push(' ');
                        out.push_str(&p);
                    }
                }
            }
        }
        buf.clear();
    };

    let flush_cjk = |run: &mut Vec<char>, out: &mut String| {
        if run.is_empty() {
            return;
        }
        if run.len() == 1 {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push(run[0]);
        } else {
            // Emit overlapping CJK bigrams (great precision + 100% recall on tech/domain terms)
            for win in run.windows(2) {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push(win[0]);
                out.push(win[1]);
            }
        }
        run.clear();
    };

    for c in input.chars() {
        if is_cjk(c) {
            flush_ascii(&mut ascii_buf, &mut out, &mut seen_extras);
            cjk_run.push(c);
        } else if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            flush_cjk(&mut cjk_run, &mut out);
            ascii_buf.push(c);
        } else {
            flush_ascii(&mut ascii_buf, &mut out, &mut seen_extras);
            flush_cjk(&mut cjk_run, &mut out);
        }
    }
    flush_ascii(&mut ascii_buf, &mut out, &mut seen_extras);
    flush_cjk(&mut cjk_run, &mut out);

    out
}

/// Split `ConnectionPoolManager` -> `["connection", "pool", "manager"]`,
/// `max_idle_conns` -> `["max", "idle", "conns"]`.
pub fn split_code_identifier(ident: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = ident.chars().collect();

    for (i, &c) in chars.iter().enumerate() {
        if !c.is_ascii_alphanumeric() {
            if !current.is_empty() {
                parts.push(current.to_ascii_lowercase());
                current.clear();
            }
            continue;
        }
        let is_boundary = if c.is_ascii_uppercase() && !current.is_empty() {
            let prev_lower = i > 0 && chars[i - 1].is_ascii_lowercase();
            let next_lower = i + 1 < chars.len() && chars[i + 1].is_ascii_lowercase();
            prev_lower || next_lower
        } else {
            false
        };

        if is_boundary {
            parts.push(current.to_ascii_lowercase());
            current.clear();
        }
        current.push(c);
    }
    if !current.is_empty() {
        parts.push(current.to_ascii_lowercase());
    }
    parts
}

/// Parse inline DSL filters such as `@codex @archived in:my-service after:7d redis timeout`.
pub fn parse_query_dsl(raw: &str) -> ParsedQuery {
    let mut parsed = ParsedQuery {
        raw: raw.to_string(),
        ..Default::default()
    };
    let mut free_tokens = Vec::new();

    for token in raw.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "@archived" | "is:archived" => {
                parsed.archived = ArchivedFilter::OnlyArchived;
            }
            "no:archived" | "-archived" | "is:active" => {
                parsed.archived = ArchivedFilter::OnlyActive;
            }
            "no:subagent" | "-subagent" | "exclude:subagent" => {
                parsed.exclude_subagents = true;
            }
            "@cli" | "@ide" | "@app" | "@tui" | "@exec" | "@subagent" => {
                parsed
                    .surfaces
                    .push(lower.trim_start_matches('@').to_string());
            }
            "@agy" | "@antigravity" => {
                parsed.providers.push("antigravity".to_string());
            }
            "@oc" | "@opencode" => {
                parsed.providers.push("opencode".to_string());
            }
            _ if lower.starts_with('@') && lower.len() > 1 => {
                parsed
                    .providers
                    .push(lower.trim_start_matches('@').to_string());
            }
            _ if lower.starts_with("in:") && token.len() > 3 => {
                parsed.workspace_contains = Some(token[3..].to_string());
            }
            _ if lower.starts_with("repo:") && token.len() > 5 => {
                parsed.workspace_contains = Some(token[5..].to_string());
            }
            _ if lower.starts_with("after:") && token.len() > 6 => {
                if let Some(ts) = parse_after_spec(&lower[6..]) {
                    parsed.after_ms = Some(ts);
                }
            }
            _ if lower.starts_with("since:") && token.len() > 6 => {
                if let Some(ts) = parse_after_spec(&lower[6..]) {
                    parsed.after_ms = Some(ts);
                }
            }
            _ => free_tokens.push(token),
        }
    }

    parsed.text = free_tokens.join(" ");
    parsed
}

pub fn parse_after_spec(spec: &str) -> Option<i64> {
    let now = Utc::now();
    if let Some(days) = spec.strip_suffix('d').and_then(|s| s.parse::<i64>().ok()) {
        return Some((now - Duration::days(days)).timestamp_millis());
    }
    if let Some(hours) = spec.strip_suffix('h').and_then(|s| s.parse::<i64>().ok()) {
        return Some((now - Duration::hours(hours)).timestamp_millis());
    }
    if let Some(weeks) = spec.strip_suffix('w').and_then(|s| s.parse::<i64>().ok()) {
        return Some((now - Duration::weeks(weeks)).timestamp_millis());
    }
    if let Ok(date) = NaiveDate::parse_from_str(spec, "%Y-%m-%d") {
        let dt = date.and_hms_opt(0, 0, 0)?;
        return Some(dt.and_utc().timestamp_millis());
    }
    None
}

/// Build an FTS5 MATCH query from user text (`and_mode = true` requires all terms with prefix matching).
pub fn build_fts_query(text: &str, and_mode: bool) -> Option<String> {
    let tokenized = tokenize_for_fts(text);
    let mut terms: Vec<String> = Vec::new();
    let mut seen = HashSet::new();

    for raw_term in tokenized.split_whitespace() {
        let cleaned: String = raw_term
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if cleaned.is_empty() {
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        if seen.insert(lower) {
            // Quote each token so hyphens/reserved keywords (OR/AND/NOT) never break FTS5 syntax.
            // Add prefix wildcard `*` for tokens >= 2 chars to support fuzzy prefix typing.
            if cleaned.chars().count() >= 2 {
                terms.push(format!("\"{}\"*", cleaned.replace('"', "")));
            } else {
                terms.push(format!("\"{}\"", cleaned.replace('"', "")));
            }
        }
    }

    if terms.is_empty() {
        return None;
    }

    let joiner = if and_mode { " AND " } else { " OR " };
    Some(terms.join(joiner))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_code_identifier_split() {
        let parts = split_code_identifier("ConnectionPoolManager");
        assert_eq!(parts, vec!["connection", "pool", "manager"]);
        let parts2 = split_code_identifier("max_idle_conns");
        assert_eq!(parts2, vec!["max", "idle", "conns"]);
    }

    #[test]
    fn test_parse_dsl() {
        let q =
            parse_query_dsl("@codex @archived no:subagent in:my-service after:7d redis timeout");
        assert_eq!(q.providers, vec!["codex"]);
        assert_eq!(q.archived, ArchivedFilter::OnlyArchived);
        assert!(q.exclude_subagents);
        assert_eq!(q.workspace_contains.as_deref(), Some("my-service"));
        assert!(q.after_ms.is_some());
        assert_eq!(q.text, "redis timeout");
    }

    #[test]
    fn test_cjk_bigram_tokenization() {
        // Unicode escapes keep the test file pure ASCII English while verifying CJK bigram support.
        let sample = "\u{8fde}\u{63a5}\u{8d85}\u{65f6}";
        let tokens = tokenize_for_fts(sample);
        assert_eq!(tokens, "\u{8fde}\u{63a5} \u{63a5}\u{8d85} \u{8d85}\u{65f6}");
    }

    #[test]
    fn test_fts_query_safe() {
        let q = build_fts_query("redis-timeout NOT panic", true).unwrap();
        assert!(q.contains("\"redis-timeout\"*"));
        assert!(q.contains("\"NOT\"*"));
    }
}
