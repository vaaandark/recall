# Recall Architecture

This document explains how Recall achieves fast, low-footprint, read-only indexing across heterogeneous AI coding tools while keeping local model storage at **0 MB**.

## Workspace Layout

```text
recall/
├── crates/
│   ├── recall-protocol/   # Canonical SessionMeta/Turn/ActionSpec models + SessionProvider trait + JSON-RPC schema
│   ├── recall-core/       # SQLite FTS5 index, tokenizer, chunker, watermark sync engine, FSEvents watcher, launcher, redactor
│   ├── recall-providers/  # Built-in adapters (cursor, codex, antigravity, opencode) + external JSON-RPC plugin loader
│   ├── recall-ai/         # Cloud LLM Agentic Search (OpenAI-compatible tool calling + citations)
│   └── recall-cli/        # `recall` CLI + stdio MCP server (`recall mcp`)
├── apps/
│   └── desktop/           # Tauri v2 floating Spotlight popup + React/TypeScript UI
├── docs/                  # Protocol, architecture, and configuration guides
└── examples/
    └── provider-python/   # Minimal external SessionProvider plugin (~70 LOC)
```

## 1. Ingestion & Incremental Sync

Each provider implements `SessionProvider::list_changes(cursor)` and returns normalized `SessionMeta` records with an opaque `watermark` string (for example `u:<updated_ms>:a:<archived>:f:<file_mtime>`).

During `SyncEngine::sync_providers`:
1. Existing watermarks are loaded once from `sessions` for that provider.
2. Sessions whose watermark matches the stored value are skipped immediately without opening transcript files.
3. Changed sessions are fetched and chunked in bounded parallel batches (`rayon`, batch size 64) to keep peak RAM low even on cold syncs of thousands of sessions.
4. Each batch is committed atomically inside a single SQLite WAL transaction.

### Host Database Isolation

Host tools actively write to their SQLite databases while Recall runs. To avoid lock contention or corruption:
- `sqlite_util::open_readonly` opens host databases with `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` and a short busy timeout, falling back to `immutable=1` if the host holds an exclusive lock.
- For Cursor's multi-gigabyte `state.vscdb`, discovery queries only the small, indexed `composerHeaders` table (`WHERE lastUpdatedAt > ?`). Turn content is read directly from `~/.cursor/projects/*/agent-transcripts/*/*.jsonl` whenever available, falling back to a single-key `cursorDiskKV` lookup only for legacy sessions.
- For Codex, both active (`~/.codex/sessions/`) and archived (`~/.codex/archived_sessions/`) rollouts are stream-decompressed through `zstd::stream::read::Decoder` line by line.

## 2. Signal Extraction & Indexing

Coding agent transcripts contain significant noise (large file reads, build logs, boilerplate system prompts). Recall's chunker (`recall-core/src/chunker.rs`) groups conversation turns into high-signal windows:
- Starts a new chunk at each `User` turn (or when accumulated text exceeds ~3,600 chars / 8 turns).
- Separates fields by search weight in SQLite FTS5 `bm25(chunks_fts, 5.0, 2.0, 3.0, 1.8, 0.8)`:
  1. `title_tokens` (`5.0x`)
  2. `workspace_tokens` (`2.0x`)
  3. `user_tokens` (`3.0x`)
  4. `assistant_tokens` (`1.8x`)
  5. `tools_tokens` (`0.8x` — tool names, edited files, compact error excerpts)
- Uses a **contentless FTS5 table** (`content='', contentless_delete=1`) paired with a compact `chunks` table holding only `raw_excerpt` and metadata, avoiding duplicated token storage.

### Tokenizer

`recall-core/src/tokenizer.rs` combines two lightweight, zero-dictionary strategies with `<1 ms` startup:
- **Code identifier splitting**: `ConnectionPoolManager` emits `ConnectionPoolManager connection pool manager`; `max_idle_conns` emits `max_idle_conns max idle conns`.
- **CJK overlapping bigrams**: Consecutive CJK characters emit overlapping 2-character tokens, providing full recall on domain-specific Chinese/Japanese/Korean terms without shipping a dictionary.

## 3. Search & Ranking Pipeline

### Offline Instant Search (`IndexDb::search`)
1. Parses inline DSL tokens (`@provider`, `@surface`, `@archived`, `no:archived`, `no:subagent`, `in:<workspace>`, `after:<window>`).
2. Runs strict FTS5 `AND` prefix matching (`"term"*`).
3. If fewer than `limit` sessions match, relaxes to FTS5 `OR` (`0.65x` score weight) and finally SQL `LIKE` substring matching (`0.45x` weight).
4. Applies gentle recency decay (`1 + 0.25 / (1 + age_days / 14)`) and slight subagent demotion (`0.85x`), deduplicating to the highest-scoring chunk per session.

### Cloud AI Agentic Search (`recall-ai`)
When the user asks a natural-language question (`recall ask` or `Tab` / `?` in the popup):
1. `AgenticSearcher` initiates a bounded multi-turn loop (default max 4 steps) with any OpenAI-compatible Chat Completions endpoint.
2. The LLM calls local read-only tools:
   - `search_sessions(queries, providers, archived, workspace, after_days, limit)` — executes multiple keyword variants and fuses results with Reciprocal Rank Fusion (RRF).
   - `read_session_turns(uid, start_turn, end_turn)` — loads exact turns from the provider (or indexed chunks) so the model verifies conclusions before answering.
3. Every tool output passes through `redact_secrets` and `.recallignore` workspace filtering before leaving the machine.
4. Returns the synthesized answer alongside structured `Citation` entries that map directly to Jump/Resume actions.

## 4. Native Jump & Resume (`recall-core/src/launcher.rs`)

Every provider returns an ordered list of `SessionAction` items (`list_actions`), separating the **primary jump** from secondary options (`Resume in CLI`, `Open in IDE/App`, `Reveal Source File`, `Copy ID/URI`).
- In **CLI mode** (`LaunchMode::InCurrentTerminal`), interactive commands run directly in your current shell inside the session's workspace directory.
- In **GUI mode** (`LaunchMode::InNewTerminal`), macOS terminal auto-detection spawns a new tab/window in iTerm2, Ghostty, WezTerm, Kitty, or Terminal.app and copies the command as a fallback.
