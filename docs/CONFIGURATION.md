# Configuration Guide

Recall stores its configuration, index, and external plugins under `~/.recall/` (overrideable via `RECALL_HOME`).

```text
~/.recall/
├── config.toml       # LLM, GUI hotkey, terminal preference, provider roots
├── index.db          # Unified SQLite FTS5 index (WAL mode)
├── .recallignore     # Optional workspace patterns excluded from cloud AI & MCP
└── providers/        # Optional external JSON-RPC provider plugins
```

## Full `config.toml` Reference

```toml
# Workspace path substrings excluded from cloud AI Q&A and MCP (still searchable locally via FTS5)
ai_ignore_workspaces = ["private-vault", "secrets"]

# Disable specific built-in or external providers by ID
disabled_providers = []

[llm]
# Any OpenAI-compatible Chat Completions base URL
api_base = "https://api.openai.com/v1"
model = "gpt-4o-mini"
api_key = ""                   # Prefer RECALL_API_KEY or OPENAI_API_KEY env var
max_agent_steps = 4            # Max tool-calling rounds per `ask` query (1..8)
redact_before_send = true      # Scrub API keys, tokens, private keys, DB URLs before sending

# Optional custom headers for corporate gateways
[llm.extra_headers]
# X-Gateway-Route = "coding-tools"

[gui]
hotkey = "CommandOrControl+Shift+K"  # Global popup shortcut (fallback: Alt+Shift+Space)
include_archived_by_default = true
hide_subagents_by_default = false
preferred_terminal = "auto"    # auto | iterm | ghostty | wezterm | kitty | terminal
theme = "system"               # system | light | dark

# Optional per-provider default open mode ("auto" | "gui" | "cli")
[default_open_mode]
antigravity = "gui"
codex = "gui"
cursor = "gui"
# opencode = "cli"

# Optional custom storage root overrides per provider
[provider_roots]
# codex = ["/custom/path/.codex"]
# opencode = ["/custom/path/opencode.db"]
```

## Environment Variable Overrides

Environment variables take precedence over `config.toml`:

| Variable | Overrides |
| :--- | :--- |
| `RECALL_HOME` | Data directory (default `~/.recall`) |
| `RECALL_API_KEY` | `llm.api_key` (highest priority) |
| `OPENAI_API_KEY` | `llm.api_key` (fallback if `RECALL_API_KEY` and `config.toml` are unset) |
| `RECALL_API_BASE` / `OPENAI_BASE_URL` | `llm.api_base` |
| `RECALL_MODEL` | `llm.model` |

## Cloud LLM Provider Presets

Because Recall speaks standard OpenAI Chat Completions with tool calling, you can plug in almost any cloud provider without installing local models:

### OpenAI
```toml
[llm]
api_base = "https://api.openai.com/v1"
model = "gpt-4o-mini"
```

### Google Gemini (OpenAI-Compatible Endpoint)
```toml
[llm]
api_base = "https://generativelanguage.googleapis.com/v1beta/openai"
model = "gemini-2.5-flash"
```

### OpenRouter
```toml
[llm]
api_base = "https://openrouter.ai/api/v1"
model = "anthropic/claude-3.5-haiku"
```

### DeepSeek
```toml
[llm]
api_base = "https://api.deepseek.com/v1"
model = "deepseek-chat"
```

## Privacy & `.recallignore`

Create `~/.recall/.recallignore` with one workspace substring per line (`#` comments supported):

```text
# Keep sensitive repos strictly offline (local FTS5 search still works)
finance-prod
customer-pii
/Users/me/private/
```

When `redact_before_send = true` (default), Recall automatically replaces:
- PEM private key blocks (`-----BEGIN ... PRIVATE KEY-----`)
- `sk-*` API keys, GitHub/GitLab/Slack tokens (`ghp_*`, `glpat-*`, `xoxb-*`), AWS `AKIA*` keys
- `Bearer <token>` headers and JWT strings
- Database URLs containing passwords (`postgres://user:pass@host`)
- Common `password=`, `api_key=`, `secret_key=`, `access_token=` assignments

## MCP Server Configuration

Run `recall mcp` as a stdio MCP server so any AI coding tool can query your cross-tool session history:

```json
{
  "mcpServers": {
    "recall": {
      "command": "/Users/your-name/.local/bin/recall",
      "args": ["mcp"]
    }
  }
}
```
