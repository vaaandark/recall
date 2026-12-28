# Recall SessionProvider Protocol (v1.0)

Recall decouples **session discovery and parsing** from **indexing, search, cloud AI Q&A, jump actions, MCP serving, and UI rendering** behind a minimal `SessionProvider` protocol.

You can adapt a new IDE or CLI agent in two ways:
1. **External Plugin (Zero Recompile)** — drop a `provider.json` manifest and an executable in any language (Python, Node.js, Go, Shell) under `~/.recall/providers/<id>/`.
2. **Built-in Rust Provider** — implement `recall_protocol::SessionProvider` inside `crates/recall-providers` for zero-IPC performance on large or binary local stores.

---

## 1. Plugin Directory & Manifest

Place your plugin under `~/.recall/providers/<provider-id>/`:

```text
~/.recall/providers/claude-code/
├── provider.json
└── adapter.py
```

`provider.json`:

```json
{
  "protocol_version": "1.0",
  "id": "claude-code",
  "display_name": "Claude Code",
  "version": "0.1.0",
  "command": ["python3", "./adapter.py"],
  "surfaces": ["cli"],
  "capabilities": ["archived_sessions", "resume"],
  "env": {}
}
```

### Supported Enum Values
- **`surfaces`**: `"ide"`, `"cli"`, `"app"`, `"tui"`, `"exec"`, `"subagent"`, `"unknown"`
- **`capabilities`**: `"archived_sessions"`, `"subagents"`, `"resume"`, `"open_workspace"`, `"incremental_turns"`, `"export_markdown"`

---

## 2. JSON-RPC 2.0 Transport

For each RPC call, Recall spawns `command` with its working directory set to the plugin folder, writes **one newline-delimited JSON-RPC 2.0 request** to `stdin`, and reads **one newline-delimited JSON-RPC 2.0 response** from `stdout`.

```json
// Request (stdin)
{"jsonrpc":"2.0","id":1,"method":"detect","params":{"override_roots":[]}}

// Success response (stdout)
{"jsonrpc":"2.0","id":1,"result":{"available":true,"roots":["/Users/dev/.claude/projects"],"detail":"ok"}}

// Error response (stdout)
{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"Database locked"}}
```

---

## 3. Protocol Methods

| Method | Required | Request `params` | Response `result` |
| :--- | :--- | :--- | :--- |
| `detect` | Yes | `{ "override_roots": [string] }` | `DetectResult` |
| `list_changes` | Yes | `{ "cursor": SyncCursor \| null }` | `ChangeSet` |
| `fetch_turns` | Yes | `{ "locator": SessionLocator, "from_turn": number \| null }` | `Turn[]` |
| `watch_targets` | Yes | `{}` | `WatchSpec[]` |
| `list_actions` | Optional | `{ "session": SessionMeta }` | `SessionAction[]` |
| `build_resume_action` | Optional | `{ "session": SessionMeta }` | `ActionSpec \| null` |

---

## 4. Schema Examples

### `list_changes` Response (`ChangeSet`)

```json
{
  "upserted": [
    {
      "uid": "claude-code:sess-0001",
      "provider_id": "claude-code",
      "native_id": "sess-0001",
      "client_surface": "cli",
      "parent_uid": null,
      "is_subagent": false,
      "title": "Refactor retry middleware",
      "preview": "How should we structure exponential backoff?",
      "workspace_path": "/Users/dev/my-service",
      "git_branch": "feat/retry",
      "model": "claude-sonnet",
      "agent_name": "",
      "is_archived": false,
      "archived_at_ms": null,
      "is_pinned": false,
      "tags": [],
      "created_at_ms": 1796000000000,
      "updated_at_ms": 1796000500000,
      "message_count": 6,
      "locator": {
        "kind": "file",
        "primary_path": "/Users/dev/.claude/projects/my-service/sess-0001.jsonl"
      },
      "watermark": "mtime:1796000500000",
      "capabilities": ["resume"]
    }
  ],
  "deleted_uids": [],
  "next_cursor": {
    "value": "1796000500000",
    "updated_at_ms": 1796000600000
  }
}
```

### `fetch_turns` Response (`Turn[]`)

```json
[
  {
    "turn_index": 1,
    "role": "user",
    "timestamp_ms": 1796000000000,
    "text": "How should we structure exponential backoff?",
    "tool_calls": [],
    "files": []
  },
  {
    "turn_index": 2,
    "role": "assistant",
    "timestamp_ms": 1796000020000,
    "text": "Add jittered backoff in pkg/http/retry.go with a 30s ceiling.",
    "tool_calls": [
      {
        "name": "edit_file",
        "target": "pkg/http/retry.go",
        "files": ["pkg/http/retry.go"],
        "error_excerpt": null
      }
    ],
    "files": ["pkg/http/retry.go"]
  }
]
```

### `list_actions` Response (`SessionAction[]`)

Supported `spec.kind` variants: `shell_command`, `open_path`, `open_url`, `copy_text`.

```json
[
  {
    "id": "resume_cli",
    "label": "Resume in Claude Code",
    "description": "claude --resume sess-0001",
    "is_primary": true,
    "spec": {
      "kind": "shell_command",
      "program": "claude",
      "args": ["--resume", "sess-0001"],
      "cwd": "/Users/dev/my-service",
      "display": "claude --resume sess-0001"
    }
  },
  {
    "id": "reveal_source",
    "label": "Reveal Transcript File",
    "description": "/Users/dev/.claude/projects/my-service/sess-0001.jsonl",
    "is_primary": false,
    "spec": {
      "kind": "open_path",
      "path": "/Users/dev/.claude/projects/my-service/sess-0001.jsonl",
      "app": null,
      "reveal_in_finder": true,
      "display": "Reveal transcript file"
    }
  }
]
```

---

## 5. Verifying Your Plugin

```bash
# 1. Verify discovery and manifest parsing
recall doctor
recall providers

# 2. Sync only your plugin
recall sync --provider my-ide --full

# 3. Inspect search results and jump actions
recall search "@my-ide" --limit 5
recall resume my-ide:<native_id> --list-actions
```

See [examples/provider-python/adapter.py](../examples/provider-python/adapter.py) for a complete runnable reference implementation.
