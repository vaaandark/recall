<div align="center">

# Recall

**Spotlight-style search, cloud AI Q&A, and instant session jump across every AI coding tool on your machine.**

[![CI](https://github.com/vaaandark/recall/actions/workflows/ci.yml/badge.svg)](https://github.com/vaaandark/recall/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust-orange.svg)](https://www.rust-lang.org/)
[![Tauri v2](https://img.shields.io/badge/GUI-Tauri%20v2-24C8DB.svg)](https://v2.tauri.app/)
[![Zero Local Models](https://img.shields.io/badge/Local%20Models-0%20MB-brightgreen.svg)](#how-ai-search-works-zero-local-models)

Search **Cursor**, **Codex**, **Antigravity** (all 3 with their CLIs), **OpenCode**, and any custom IDE/CLI — including **archived sessions** and **subagents** — from a global-hotkey popup, terminal CLI, or MCP server.

[Quick Start](#-quick-start) · [Spotlight GUI](#-global-hotkey-gui) · [Query DSL](#-search-dsl--filters) · [Jump & Resume](#-jump--resume-into-any-session) · [Provider Protocol](docs/PROVIDER_PROTOCOL.md) · [Architecture](docs/ARCHITECTURE.md)

</div>

---

## Why Recall?

Modern engineers constantly switch between AI coding surfaces — Cursor IDE for interactive edits, `codex` or `agy` CLI for deep debugging, OpenCode in the terminal — and archive dozens of threads every week. When you hit a bug you already solved two weeks ago:

- **Your history is fragmented** across proprietary SQLite stores, Zstd-compressed rollouts, protobuf annotations, and per-project JSONL transcripts.
- **Keyword search alone isn't enough** when you only remember the symptom (*"that archived session where we fixed the connection pool timeout"*), not the exact file name.
- **Local LLMs and vector indexes are too heavy**, eating gigabytes of disk and taking 20+ minutes to embed thousands of transcripts.

**Recall** solves all three with a **tiny, zero-local-model Rust engine**:
- **Instant offline search (`<20 ms`)** via SQLite FTS5 with CJK bigram + `CamelCase`/`snake_case` code tokenization and fuzzy fallback.
- **Cloud AI Agentic Search** via any OpenAI-compatible API — the model dynamically expands queries, searches your local index, drills into specific turns, and answers with clickable session citations (**0 MB of local model weights**).
- **One-keystroke Jump / Resume** back into the original CLI or IDE session (`codex resume`, `agy --resume`, `opencode -s`, `cursor-agent --resume`, or opening the workspace in Cursor / Antigravity).
- **Unified `SessionProvider` protocol** so adding a new IDE or CLI takes ~70 lines of Python/Node/Go — without recompiling Recall.

---

## Preview

### Global-Hotkey Floating Popup (`Alt+Space` / `Cmd+Shift+K`)

```text
┌────────────────────────────────────────────────────────────────────────────┐
│ [✦ AI Ask]  What was the root cause of the Redis timeout last week? [Ask ↵]│
│ [All] [Cursor] [Codex] [Antigravity] [OpenCode] | [Archived Only]          │
├─────────────────────────────────┬──────────────────────────────────────────┤
│ · search_sessions: redis|pool   │ Based on 2 archived sessions:            │
│ · read_session_turns: codex:…   │                                          │
│                                 │ 1. `MaxIdleConns` was lower than burst   │
│ ▶ [CODEX · CLI] [ARCHIVED]      │    concurrency, causing pool exhaustion. │
│   Fix Redis pool timeout        │ 2. Increasing idle timeout & pool size   │
│   my-service · 4d ago · Turn 8  │    in `pkg/redis/client.go` resolved it. │
│                                 │                                          │
│   [CURSOR · IDE]                │ Cited Sessions (click to jump/resume):   │
│   Tune retry backoff policy     │ • [codex · archived] Fix Redis pool  #8  │
│   my-service · 6d ago · Turn 3  │ • [cursor · ide]     Retry backoff   #3  │
├─────────────────────────────────┴──────────────────────────────────────────┤
│ Tab Search/AI   ↑↓ Navigate   ⌘↵ Jump/Resume   ⌘K Actions   ⌘, Settings   │
└────────────────────────────────────────────────────────────────────────────┘
```

### Terminal CLI (`recall`)

```bash
$ recall search "@codex @archived in:my-service timeout"
 1. [codex:cli] [ARCHIVED]  Fix Redis pool timeout  (2026-12-21 18:10)
    uid=codex:00000001  turns=7-9  ws=~/dev/my-service
    User: Why are we seeing i/o timeout spikes under load? Assistant: MaxIdleConns...

$ recall resume codex:00000001
Action:  Resume in Codex CLI (resume_cli)
Command: cd /Users/dev/my-service && codex resume 00000001
```

---

## Architecture at a Glance

```mermaid
flowchart LR
    subgraph UI["User Interfaces"]
        GUI["Tauri v2 Popup<br/>(Alt+Space / Tray)"]
        CLI["recall CLI<br/>(search / ask / resume)"]
        MCP["MCP Server<br/>(recall mcp)"]
    end

    subgraph Core["Recall Rust Engine (Zero Local Models)"]
        FTS["SQLite FTS5 Index<br/>(<20ms offline search)"]
        Agent["Cloud AI Search Agent<br/>(Tool-Use + Redaction)"]
        Watch["FSEvents Watcher<br/>(Incremental Sync)"]
        Launch["Native Action Launcher<br/>(CLI / IDE / Finder)"]
    end

    subgraph Providers["SessionProvider v1 Protocol"]
        Builtin["Built-in Providers<br/>Cursor · Codex · Antigravity · OpenCode"]
        Ext["External Plugins<br/>JSON-RPC 2.0 over stdio"]
    end

    GUI & CLI & MCP --> FTS & Agent & Launch
    Agent --> FTS
    Watch --> FTS
    Watch --> Builtin & Ext
```

---

## Supported Tools & Jump Actions

| Provider | Surfaces Indexed | Archived Sessions | Primary Jump (`Cmd+Enter` / `recall resume`) | Additional Actions (`Cmd+K` / `--list-actions`) |
| :--- | :--- | :--- | :--- | :--- |
| **Cursor** | IDE, `cursor-agent` CLI, subagents | `composerHeaders.isArchived` | `cursor://anysphere.cursor-deeplink/agent?id=<id>` (GUI) / `cursor-agent --resume <id>` (CLI) | Open Workspace in Cursor, Resume in Cursor CLI, Reveal `.jsonl` transcript, Copy Session ID |
| **Codex** | App/VSCode, `codex` & `exec` CLI, subagents | `threads.archived` + `archived_sessions/*.jsonl.zst` | `codex resume <id>` (CLI) / `codex://threads/<id>` (Codex Desktop App) | Open Thread in Codex App (`codex://threads/<id>`), Open Workspace, Reveal `.jsonl.zst` rollout, Copy Thread ID |
| **Antigravity** | App/IDE, `agy` CLI, subagents | `annotations/*.pbtxt` + `conversations_fts.archived` | `agy --resume <id>` in workspace `cwd` | Open in Antigravity App (copies title to clipboard for instant search), Reveal Brain artifacts, Copy `conversation://` URI |
| **OpenCode** | TUI / CLI, subagents | `session_v2.time_archived` | `opencode -s <id> <directory>` | Open Workspace, Copy Session ID |
| **Custom Plugins** | Any IDE / CLI | Provider-defined | Provider `list_actions` / `build_resume_action` | Provider-defined |

> **Smart Desktop Terminal Detection**: When launching a CLI resume action from the macOS floating popup, Recall automatically detects **iTerm2**, **Ghostty**, **WezTerm**, **Kitty**, or falls back to **Terminal.app** (configurable in `Cmd+,` Settings or `~/.recall/config.toml`).

---

## Quick Start

### Prerequisites
- Rust `1.85+` (for CLI and core engine)
- Node.js `20+` (only needed if building the Tauri v2 desktop popup)

### 1. Build & Install the CLI

```bash
git clone https://github.com/vaaandark/recall.git
cd recall
make install-cli   # builds target/release/recall and installs to ~/.local/bin/recall
```

### 2. Verify Detected Tools & Sync Your History

```bash
recall doctor      # verify detected IDE/CLI paths and cloud LLM settings
recall sync        # initial incremental sync (active + archived + CLI + subagents)
recall stats       # breakdown by provider, archived count, CLI, and subagents
```

Keep your index fresh automatically in the background using filesystem events:

```bash
recall watch
```

### 3. Search, Ask AI, Inspect, and Jump

```bash
# Instant offline search (<20ms)
recall search "connection pool"
recall search "@codex @archived in:my-service after:30d"

# Cloud AI Agentic Search (configure once in ~/.recall/config.toml or via env vars)
export RECALL_API_KEY="sk-..."
recall ask "How did we fix the database deadlock in my archived sessions?"

# Read full conversation turns or export clean Markdown
recall show codex:00000001 --turn 8 --context 3
recall show antigravity:00000002 --export ./session-notes.md

# Jump directly back into the session
recall resume codex:00000001
recall resume cursor:00000003 --list-actions
recall resume cursor:00000003 --action resume_cli
```

---

## Global-Hotkey GUI

Recall ships with a lightweight (~18 MB) Tauri v2 Spotlight-style popup that stays out of your way until you press the global shortcut:

```bash
cd apps/desktop
npm install
npm run tauri dev     # run immediately in dev mode
npm run tauri build   # bundle standalone macOS Recall.app / .dmg
```

| Shortcut | Action |
| :--- | :--- |
| `Alt + Space` *(fallback: `Cmd + Shift + K`)* | Toggle floating popup over any workspace or fullscreen app |
| `Tab` or prefix `? ` | Switch between instant local Search and Cloud AI Ask |
| `↑` / `↓` | Navigate sessions with live turn preview |
| `Cmd + Enter` | Execute primary Jump / Resume action |
| `Cmd + K` | Open multi-action menu (CLI resume, IDE open, Finder reveal, Copy ID) |
| `Cmd + ,` | Open Settings (Cloud LLM URL/Model/Key, preferred terminal, hotkey) |
| `Esc` | Close modal or hide popup |

---

## Search DSL & Filters

Mix plain keywords (English, CJK, or `CamelCase`/`snake_case` code symbols) with inline filters in both the CLI and GUI:

| Filter | Meaning | Example |
| :--- | :--- | :--- |
| `@cursor`, `@codex`, `@agy`, `@opencode` | Filter by provider (works for external plugins too) | `@codex timeout` |
| `@cli`, `@ide`, `@app`, `@tui`, `@exec` | Filter by client surface | `@cli migration` |
| `@archived` / `is:archived` | Only archived sessions (default searches both active + archived) | `@archived deadlock` |
| `no:archived` / `-archived` | Only active sessions | `no:archived refactor` |
| `no:subagent` / `-subagent` | Exclude child subagent sessions | `no:subagent pool` |
| `in:<substring>` / `repo:<substring>` | Match workspace path | `in:my-service auth` |
| `after:<window>` / `since:<date>` | Time filter (`24h`, `7d`, `2w`, `2026-12-01`) | `after:14d panic` |

---

## How AI Search Works (Zero Local Models)

Instead of downloading multi-gigabyte local models or building bulky vector databases, Recall uses **Agentic Lexical Search**:

1. Your natural-language question is sent to your configured cloud LLM (any OpenAI-compatible endpoint: OpenAI, Gemini, OpenRouter, DeepSeek, or an internal gateway) along with two read-only local tools: `search_sessions` and `read_session_turns`.
2. The LLM expands your question into targeted keyword/symbol queries, executes multi-query FTS5 lookups fused with RRF, and drills into the exact turns needed to verify code, commands, or error root causes.
3. Before any snippet leaves your machine, Recall runs a mandatory **Secret Scrubber** (`sk-*`, `AKIA*`, `ghp_*`, `Bearer`/JWT tokens, PEM private keys, and DB credentials) and skips any workspace listed in `~/.recall/.recallignore`.

See [docs/CONFIGURATION.md](docs/CONFIGURATION.md) for provider presets and privacy settings.

---

## MCP Server (Cross-IDE Agent Memory)

Expose Recall via stdio MCP so Cursor, Codex, Antigravity, or OpenCode can search *each other's* active and archived sessions mid-task:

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

Tools exposed: `search_sessions` and `read_session_turns` (both enforce `.recallignore` and secret redaction).

---

## Adding a New IDE Provider

Want to index Claude Code, Windsurf, Cline, Zed, or an internal agent? Drop two files into `~/.recall/providers/<name>/` — **no Rust compilation required**:

```text
~/.recall/providers/my-ide/
├── provider.json    # manifest: id, display_name, command, surfaces, capabilities
└── adapter.py       # ~70 lines implementing JSON-RPC 2.0 over stdio
```

Run `recall doctor && recall sync` and your new IDE immediately gains FTS5 search, Cloud AI Q&A, GUI preview, jump actions, and MCP support.

- Full specification: [docs/PROVIDER_PROTOCOL.md](docs/PROVIDER_PROTOCOL.md)
- Runnable reference plugin: [examples/provider-python/](examples/provider-python/)

---

## Performance & Safety Design

- **Strictly Read-Only Host Access**: Host IDE databases are opened read-only (`mode=ro` + `PRAGMA query_only=ON`) with short transactions so Recall never blocks IDE WAL checkpoints or mutates host state.
- **Huge Database Safe**: Cursor's `state.vscdb` can grow beyond 30 GB. Recall never scans `cursorDiskKV` during discovery — it queries indexed `composerHeaders` incrementally by watermark and extracts turns from clean JSONL transcripts first.
- **Streaming Compression**: Codex `.jsonl.zst` rollouts (active & archived) are decompressed on the fly in constant memory.
- **Contentless FTS5 Index**: Avoids duplicating tokenized text columns, keeping the unified index compact and incremental syncs under ~200 ms.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for internals and [CONTRIBUTING.md](CONTRIBUTING.md) to get involved.

## License

MIT — see [LICENSE](LICENSE).
