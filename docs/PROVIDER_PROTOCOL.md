# Recall SessionProvider Protocol (v1.0)

Recall decouples **session ingestion** from **indexing, hybrid search, cloud AI agentic retrieval, MCP serving, and UI presentation** via a minimal `SessionProvider` protocol.

You can adapt a new IDE or coding CLI in two ways:
1. **Built-in Rust Provider**: Implement `recall_protocol::SessionProvider` inside `crates/recall-providers`.
2. **External Plugin (Zero Recompile)**: Place a `provider.json` manifest and an executable in any language (Python, Node.js, Go, Bash) under `~/.recall/providers/<provider-id>/`.

## Manifest (`provider.json`)

```json
{
  "protocol_version": "1.0",
  "id": "claude-code",
  "display_name": "Claude Code",
  "version": "0.1.0",
  "command": ["python3", "./adapter.py"],
  "surfaces": ["cli"],
  "capabilities": ["archived_sessions", "resume"]
}
```

## JSON-RPC 2.0 Transport

Recall spawns `command` with working directory set to the plugin folder, writes one newline-delimited JSON-RPC 2.0 request to `stdin`, and reads one newline-delimited JSON-RPC 2.0 response from `stdout`.

### Methods

| Method | Required | Request `params` | Response `result` |
| :--- | :--- | :--- | :--- |
| `detect` | Yes | `{ "override_roots": [string] }` | `{ "available": bool, "roots": [string], "detail": string }` |
| `list_changes` | Yes | `{ "cursor": { "value": string, "updated_at_ms": number } \| null }` | `{ "upserted": [SessionMeta], "deleted_uids": [string], "next_cursor": SyncCursor }` |
| `fetch_turns` | Yes | `{ "locator": SessionLocator, "from_turn": number \| null }` | `[Turn]` |
| `watch_targets` | Yes | `{}` | `[{ "path": string, "recursive": bool, "debounce_ms": number }]` |
| `list_actions` | Optional | `{ "session": SessionMeta }` | `[SessionAction]` |
| `build_resume_action` | Optional | `{ "session": SessionMeta }` | `ActionSpec \| null` |

### Canonical Types

- **`SessionMeta.uid`**: Must follow `<provider_id>:<native_id>`.
- **`SessionMeta.watermark`**: Opaque string (e.g. `u:<updated_ms>:a:<archived>`) used by `SyncEngine` to skip unchanged sessions without re-calling `fetch_turns`.
- **`SessionAction`**:
  ```json
  {
    "id": "resume_cli",
    "label": "Resume in CLI",
    "description": "claude --resume <id>",
    "is_primary": true,
    "spec": {
      "kind": "shell_command",
      "program": "claude",
      "args": ["--resume", "<id>"],
      "cwd": "/path/to/repo",
      "display": "claude --resume <id>"
    }
  }
  ```

See [`examples/provider-python/adapter.py`](../examples/provider-python/adapter.py) for a complete runnable reference plugin.
