# Recall

Unified, zero-local-model AI search and instant session jump across **Cursor (IDE & CLI)**, **Codex (App / VSCode & CLI)**, **Antigravity (App & `agy` CLI)**, **OpenCode**, and any future coding agent via an extensible **SessionProvider** protocol — including **archived sessions** and **subagents**.

## Key Features

- **Unified Provider Protocol (`recall-protocol`)**: Implement 5 core methods in Rust or drop a ~70-line external **JSON-RPC 2.0 over stdio** plugin into `~/.recall/providers/<name>/provider.json` to add any new IDE or CLI without recompiling.
- **Zero Local Model Storage**: No Ollama, no local ONNX/GGUF weights. Local search runs offline in `<20ms` using SQLite FTS5 (BM25 + CJK bigram + `CamelCase`/`snake_case` code splitting + fuzzy fallback). Cloud AI mode uses any OpenAI-compatible LLM as an **Agentic Searcher** (multi-query expansion + turn drill-down + grounded citations).
- **Direct Jump / Resume Into Matched Sessions**: Jump straight back into the exact session (including archived ones) from either CLI or the floating GUI popup, with multi-action support (`Resume in CLI`, `Open in IDE/App`, `Reveal Transcript/Rollout File`, `Copy Session ID`).
- **Privacy by Default**: Built-in secret scrubber masks API keys (`sk-*`, `AKIA*`, `ghp_*`), Bearer/JWT tokens, PEM private keys, and DB credentials before any snippet reaches a cloud LLM. Add patterns to `~/.recall/.recallignore` to keep sensitive workspaces strictly local-only.
- **Three Interfaces Sharing One Index**:
  1. **CLI (`recall`)**: `doctor`, `sync`, `watch`, `search`, `ask`, `show`, `resume`, `stats`, `providers`.
  2. **Global-Hotkey Floating GUI (`apps/desktop`)**: Tauri v2 Spotlight-style popup (`Alt+Space` / `Cmd+Shift+K`) with `Tab` switching between instant Search and Cloud AI Ask, archived filtering, live transcript preview, `Cmd+Enter` jump/resume, and `Cmd+K` action menu.
  3. **MCP Server (`recall mcp`)**: Let Cursor, Codex, Antigravity, or OpenCode search *each other's* active and archived sessions during live coding.

## Supported Providers & Jump Actions

| Provider | Surfaces Covered | Archived Support | Primary Jump Action (`Cmd+Enter` / `recall resume`) | Secondary Actions (`Cmd+K` / `--list-actions`) |
| :--- | :--- | :--- | :--- | :--- |
| **Cursor** | Cursor IDE, `cursor-agent` CLI, subagents | `composerHeaders.isArchived` | `open -a Cursor <workspace>` (IDE) / `cursor-agent --resume <id>` (CLI) | Resume in Cursor CLI, Reveal `.jsonl` transcript, Copy Session ID |
| **Codex** | Codex App/VSCode, `codex` CLI, `exec`, subagents | `threads.archived` & `archived_sessions/*.jsonl.zst` | `codex resume <thread_id>` in workspace `cwd` | Open Workspace, Reveal `.jsonl.zst` rollout, Copy Thread ID |
| **Antigravity** | Antigravity App, `agy` CLI, subagents | `annotations/*.pbtxt` & `conversations_fts.archived` | `agy --resume <conversation_id>` in workspace `cwd` | Open Workspace in Antigravity, Reveal Brain artifacts, Copy `conversation://` URI |
| **OpenCode** | OpenCode TUI / CLI, subagents | `session_v2.time_archived` | `opencode -s <session_id> <directory>` | Open Workspace, Copy Session ID |
| **External Plugins** | Any custom IDE/CLI | Provider-defined | Provider `list_actions` / `build_resume_action` | Provider-defined |

> **Note on Terminal Launching (GUI)**: When resuming a CLI session from the floating GUI popup on macOS, Recall auto-detects `iTerm2`, `Ghostty`, `WezTerm`, `Kitty`, or falls back to macOS `Terminal.app` (configurable via `preferred_terminal` in `~/.recall/config.toml` or `Cmd+,` Settings).

## Quick Start (CLI)

```bash
# Build and install `recall` into ~/.local/bin (or run directly from target/release/recall)
make build-cli

# Verify detected providers and storage paths
./target/release/recall doctor

# Incrementally sync all 4 tools (active + archived + CLI + subagents)
./target/release/recall sync

# Keep the index updated in real time via filesystem events
./target/release/recall watch

# Inspect indexed counts by provider and archive state
./target/release/recall stats

# Instant local search (inline DSL: @cursor @codex @agy @opencode @archived no:archived no:subagent in:<repo> after:7d)
./target/release/recall search "redis timeout"
./target/release/recall search "@codex @archived in:my-service after:30d"

# Cloud AI Agentic Search (set RECALL_API_KEY / OPENAI_API_KEY or configure ~/.recall/config.toml)
RECALL_API_KEY=sk-... ./target/release/recall ask "What was the root cause of the Redis timeout in my archived sessions?"

# View full turns or export clean Markdown
./target/release/recall show codex:00000001 --turn 8
./target/release/recall show antigravity:00000002 --export ./session.md

# Jump / resume directly into the native tool
./target/release/recall resume codex:00000001
./target/release/recall resume cursor:00000003 --list-actions
./target/release/recall resume cursor:00000003 --action resume_cli
```

## Quick Start (Global-Hotkey Floating GUI)

```bash
cd apps/desktop
npm install
npm run tauri dev     # launch floating popup in dev mode
npm run tauri build   # build standalone macOS Recall.app / DMG
```

- Press **`Alt+Space`** (or fallback **`Cmd+Shift+K`**) from any workspace or fullscreen app to toggle Recall.
- Press **`Tab`** (or type `? `) to switch between instant local Search and Cloud AI Ask.
- Press **`Cmd+Enter`** to execute the primary Jump/Resume action, **`Cmd+K`** for all actions, **`Cmd+,`** for Settings, and **`Esc`** to hide.

## MCP Integration

Add Recall as a stdio MCP server in Cursor, Codex, Antigravity, or OpenCode so any agent can search your cross-tool history:

```json
{
  "mcpServers": {
    "recall": {
      "command": "/path/to/recall",
      "args": ["mcp"]
    }
  }
}
```

## Extending Recall to a New IDE

See [docs/PROVIDER_PROTOCOL.md](docs/PROVIDER_PROTOCOL.md) and [`examples/provider-python/`](examples/provider-python/) for a complete ~70-line external plugin example. Drop `provider.json` + your script into `~/.recall/providers/<id>/` and run `recall doctor && recall sync`.

## License

MIT — see [LICENSE](LICENSE).
