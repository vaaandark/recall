use once_cell::sync::Lazy;
use regex::Regex;

struct Rule {
    regex: Regex,
    replacement: &'static str,
}

static SECRET_RULES: Lazy<Vec<Rule>> = Lazy::new(|| {
    vec![
        // PEM private keys
        Rule {
            regex: Regex::new(
                r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
            )
            .unwrap(),
            replacement: "[REDACTED_PRIVATE_KEY]",
        },
        // OpenAI / Anthropic / Stripe-like sk- keys
        Rule {
            regex: Regex::new(r"\bsk-[A-Za-z0-9_\-]{16,}\b").unwrap(),
            replacement: "[REDACTED_API_KEY]",
        },
        // GitHub / GitLab / Slack tokens
        Rule {
            regex: Regex::new(r"\b(?:ghp|gho|ghu|ghs|ghr|glpat|xoxb|xoxp)-[A-Za-z0-9_\-]{16,}\b")
                .unwrap(),
            replacement: "[REDACTED_TOKEN]",
        },
        // AWS Access Key IDs
        Rule {
            regex: Regex::new(r"\bAKIA[0-9A-Z]{16}\b").unwrap(),
            replacement: "[REDACTED_AWS_KEY]",
        },
        // Bearer / JWT tokens
        Rule {
            regex: Regex::new(r"(?i)(Bearer\s+)[A-Za-z0-9\-._~+/]+=*").unwrap(),
            replacement: "${1}[REDACTED_TOKEN]",
        },
        // Database URLs with credentials (postgres://user:pass@host)
        Rule {
            regex: Regex::new(r"(?i)\b((?:postgres|postgresql|mysql|mongodb|redis)://[^:\s/]+:)([^@\s]+)(@)").unwrap(),
            replacement: "${1}[REDACTED]${3}",
        },
        // Generic secret/password/token env assignments
        Rule {
            regex: Regex::new(
                r#"(?i)\b((?:api_?key|secret_?key|access_?token|auth_?token|password|passwd|private_?key)\s*[:=]\s*["']?)([^\s"']{8,})(["']?)"#,
            )
            .unwrap(),
            replacement: "${1}[REDACTED]${3}",
        },
    ]
});

/// Scrub API keys, tokens, passwords, and private keys before sending text to any cloud LLM.
pub fn redact_secrets(input: &str) -> String {
    let mut text = input.to_string();
    for rule in SECRET_RULES.iter() {
        text = rule.regex.replace_all(&text, rule.replacement).into_owned();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_redacts_common_secrets() {
        let raw = "OPENAI_API_KEY=sk-proj-1234567890abcdef12345678\npostgres://admin:s3cr3tpass@db.local:5432/app\nAuthorization: Bearer eyJhbGciOiJIUzI1NiJ9.abc.def";
        let scrubbed = redact_secrets(raw);
        assert!(!scrubbed.contains("sk-proj-1234567890abcdef12345678"));
        assert!(!scrubbed.contains("s3cr3tpass"));
        assert!(!scrubbed.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(scrubbed.contains("[REDACTED"));
    }
}
