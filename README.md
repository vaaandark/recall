<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-light.svg" />
  <img alt="Recall — Unified AI Session Search and Jump" src="docs/assets/hero-dark.svg" width="100%" />
</picture>

<br />

[![CI](https://img.shields.io/github/actions/workflow/status/vaaandark/recall/ci.yml?branch=main&style=for-the-badge&logo=githubactions&logoColor=white&label=CI)](https://github.com/vaaandark/recall/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-6366f1?style=for-the-badge)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.85+-f97316?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8DB?style=for-the-badge&logo=tauri&logoColor=white)](https://v2.tauri.app/)
[![Local Models](https://img.shields.io/badge/Local_Models-0_MB-10b981?style=for-the-badge)](#zero-local-model-ai-search)

<p>
  <a href="#quick-start"><strong>Quick Start</strong></a> &nbsp;·&nbsp;
  <a href="#spotlight-popup-gui"><strong>Spotlight GUI</strong></a> &nbsp;·&nbsp;
  <a href="#jump--resume-matrix"><strong>Jump &amp; Resume</strong></a> &nbsp;·&nbsp;
  <a href="#search-dsl"><strong>Query DSL</strong></a> &nbsp;·&nbsp;
  <a href="docs/PROVIDER_PROTOCOL.md"><strong>Provider Protocol</strong></a> &nbsp;·&nbsp;
  <a href="docs/ARCHITECTURE.md"><strong>Architecture</strong></a>
</p>

</div>

<br />

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshot-search-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/screenshot-search-light.png" />
    <img src="docs/assets/screenshot-search-dark.png" alt="Recall macOS Spotlight Popup — Instant Search (Light & Dark)" width="96%" />
  </picture>
  <br />
  <sub>Press <kbd>⌘</kbd> + <kbd>⇧</kbd> + <kbd>K</kbd> anywhere to search active &amp; archived sessions across Cursor, Codex, Antigravity, and OpenCode — with native Light &amp; Dark themes and <kbd>⌘</kbd> + <kbd>↵</kbd> instant jump.</sub>
</div>

<br />

<div align="center">
  <table>
    <tr>
      <td width="50%" align="center" valign="top">
        <picture>
          <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshot-ai-dark.png" />
          <source media="(prefers-color-scheme: light)" srcset="docs/assets/screenshot-ai-light.png" />
          <img src="docs/assets/screenshot-ai-dark.png" alt="Recall Cloud AI Agentic Search with Citations" width="100%" />
        </picture>
        <br />
        <sub><strong>Cloud AI Agentic Search (<kbd>Tab</kbd> / <code>?</code>)</strong> — multi-query FTS5 expansion, turn drill-down, secret scrubbing, and clickable sources (0 MB local models).</sub>
      </td>
      <td width="50%" align="center" valign="top">
        <img src="docs/assets/screenshot-cli.png" alt="Recall Terminal CLI Output" width="100%" />
        <br />
        <sub><strong>Terminal CLI (<code>recall</code>)</strong> — <code>stats</code>, inline DSL <code>search</code>, <code>ask</code>, <code>resume --list-actions</code>, <code>watch</code>, and <code>--json</code> piping.</sub>
      </td>
    </tr>
  </table>
</div>

<br />

## Why Recall?

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>Unified Across Every AI Surface</h3>
      Index <strong>Cursor</strong>, <strong>Codex</strong>, <strong>Antigravity</strong> (all 3 with their CLIs), and <strong>OpenCode</strong> — including <strong>archived sessions</strong> and <strong>subagents</strong> — in one fast local database.
    </td>
    <td width="50%" valign="top">
      <h3>Zero Local Model Storage (0 MB)</h3>
      No Ollama, no multi-GB GGUF/ONNX weights. Offline SQLite FTS5 answers in <code>&lt;20 ms</code>, while Cloud AI mode runs an OpenAI-compatible <strong>Agentic Searcher</strong> with citations.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>Direct GUI &amp; CLI Session Jump</h3>
      Don't just read snippets — jump straight back into the exact session via <code>cursor://</code>, <code>codex://</code>, <code>codex resume</code>, <code>agy --resume</code>, <code>opencode -s</code>, or <code>cursor-agent --resume</code>.
    </td>
    <td width="50%" valign="top">
      <h3>Plug In Any New IDE in 5 Minutes</h3>
      Built on a 5-method <strong>SessionProvider v1</strong> protocol. Drop a ~70-line JSON-RPC script into <code>~/.recall/providers/</code> to support Claude Code, Windsurf, Zed, or internal tools without recompiling.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>Spotlight GUI + CLI + MCP Server</h3>
      Use the <code>~18 MB</code> Tauri v2 hotkey popup, pipe <code>recall --json</code> in terminal scripts, or run <code>recall mcp</code> so your agents can query each other's past sessions.
    </td>
    <td width="50%" valign="top">
      <h3>Read-Only &amp; Privacy-First</h3>
      Never mutates host IDE databases (even 30+ GB Cursor <code>state.vscdb</code>). Scrubs API keys, tokens, and private keys before any snippet reaches a cloud LLM, plus <code>.recallignore</code> support.
    </td>
  </tr>
</table>

---

## Architecture

<div align="center">
  <img src="docs/assets/architecture.svg" alt="Recall System Architecture" width="96%" />
</div>

<br />

> [!IMPORTANT]
> **Host Database Safety**: Recall opens all host SQLite databases strictly read-only (`mode=ro`, `PRAGMA query_only=ON`) with incremental watermark queries, never full-scanning Cursor's multi-gigabyte `cursorDiskKV` and streaming Codex `.jsonl.zst` rollouts in constant memory. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

---

## Quick Start

### 1. Install (Prebuilt Release or From Source)

Download prebuilt CLI tarballs (macOS arm64/x64, Linux x64, Windows x64) or the macOS `Recall.dmg` desktop app directly from [GitHub Releases](https://github.com/vaaandark/recall/releases), or build from source:

```bash
git clone https://github.com/vaaandark/recall.git
cd recall
make install-cli    # builds release binary (~11 MB) and installs to ~/.local/bin/recall
```

### 2. Sync & Search in Seconds

```bash
# Check detected tools, storage paths, and cloud LLM status
recall doctor

# Incremental sync across active + archived + CLI + subagent sessions
recall sync

# Instant offline search (<20ms) with inline DSL filters
recall search "connection pool"
recall search "@codex @archived in:my-service after:30d"

# Cloud AI Agentic Search (works with OpenAI, Gemini, OpenRouter, DeepSeek, or custom gateways)
export RECALL_API_KEY="sk-..."
recall ask "What was the root cause of the Redis timeout in my archived sessions?"

# Jump directly back into the matched session
recall resume codex:00000001
recall resume cursor:00000003 --list-actions
```

> [!TIP]
> Run `recall watch` in the background (or launch the Desktop GUI) to keep your index updated automatically via macOS FSEvents / Linux inotify.

---

## Spotlight Popup GUI

Launch the lightweight Tauri v2 floating popup (appears over fullscreen apps and all macOS Spaces, stays resident in the Menu Bar):

```bash
cd apps/desktop
npm install
npm run tauri dev      # launch immediately in dev mode
npm run tauri build    # bundle standalone Recall.app / .dmg
```

<table>
  <thead>
    <tr>
      <th>Shortcut</th>
      <th>Action</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td><kbd>⌘</kbd> + <kbd>⇧</kbd> + <kbd>K</kbd> <em>(fallback: <kbd>⌥</kbd> + <kbd>⇧</kbd> + <kbd>Space</kbd>)</em></td>
      <td>Toggle floating Spotlight popup from anywhere</td>
    </tr>
    <tr>
      <td><kbd>Tab</kbd> or prefix <code>? </code></td>
      <td>Switch between instant offline Search and Cloud AI Ask</td>
    </tr>
    <tr>
      <td><kbd>↑</kbd> / <kbd>↓</kbd></td>
      <td>Navigate matched sessions with live transcript preview</td>
    </tr>
    <tr>
      <td><kbd>⌘</kbd> + <kbd>↵</kbd></td>
      <td>Execute primary Jump / Resume action</td>
    </tr>
    <tr>
      <td><kbd>⌘</kbd> + <kbd>K</kbd></td>
      <td>Open multi-action jump menu (GUI deep link, CLI resume, Finder reveal, Copy ID)</td>
    </tr>
    <tr>
      <td><kbd>⌘</kbd> + <kbd>,</kbd></td>
      <td>Configure Cloud LLM endpoint/model/key, preferred terminal, and hotkey</td>
    </tr>
    <tr>
      <td><kbd>Esc</kbd></td>
      <td>Dismiss modal or hide popup</td>
    </tr>
  </tbody>
</table>

---

## Jump & Resume Matrix

<table>
  <thead>
    <tr>
      <th>Provider</th>
      <th>Surfaces Covered</th>
      <th>Archived Source</th>
      <th>Primary Jump (<kbd>⌘</kbd>+<kbd>↵</kbd>)</th>
      <th>Additional Actions (<kbd>⌘</kbd>+<kbd>K</kbd>)</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td><strong>Cursor</strong></td>
      <td>IDE, <code>cursor-agent</code> CLI, subagents</td>
      <td><code>composerHeaders.isArchived</code></td>
      <td><code>cursor://anysphere.cursor-deeplink/agent?id=&lt;id&gt;</code> (GUI)<br/><code>cursor-agent --resume &lt;id&gt;</code> (CLI)</td>
      <td>Open Workspace in Cursor, Resume in CLI, Reveal <code>.jsonl</code>, Copy ID</td>
    </tr>
    <tr>
      <td><strong>Codex</strong></td>
      <td>App/VSCode, <code>codex</code> &amp; <code>exec</code> CLI, subagents</td>
      <td><code>threads.archived</code> &amp; <code>archived_sessions/*.jsonl.zst</code></td>
      <td><code>codex resume &lt;id&gt;</code> (CLI)<br/><code>codex://threads/&lt;id&gt;</code> (Codex App)</td>
      <td>Open Thread in Codex App, Open Workspace, Reveal <code>.jsonl.zst</code>, Copy ID</td>
    </tr>
    <tr>
      <td><strong>Antigravity</strong></td>
      <td>App/IDE, <code>agy</code> CLI, subagents</td>
      <td><code>annotations/*.pbtxt</code> &amp; <code>conversations_fts.archived</code></td>
      <td><code>agy --resume &lt;id&gt;</code></td>
      <td>Open in Antigravity App <em>(auto-copies title for quick search)</em>, Reveal Brain artifacts, Copy <code>conversation://</code></td>
    </tr>
    <tr>
      <td><strong>OpenCode</strong></td>
      <td>TUI / CLI, subagents</td>
      <td><code>session_v2.time_archived</code></td>
      <td><code>opencode -s &lt;id&gt; &lt;dir&gt;</code></td>
      <td>Open Workspace, Copy Session ID</td>
    </tr>
    <tr>
      <td><strong>Custom Plugins</strong></td>
      <td>Any IDE / CLI</td>
      <td>Provider-defined</td>
      <td>Provider <code>list_actions</code></td>
      <td>Provider-defined</td>
    </tr>
  </tbody>
</table>

<sub>When resuming CLI sessions from the macOS GUI popup, Recall auto-detects <strong>iTerm2</strong>, <strong>Ghostty</strong>, <strong>WezTerm</strong>, <strong>Kitty</strong>, or falls back to <strong>Terminal.app</strong>.</sub>

---

## Search DSL

Combine natural keywords (English, CJK bigrams, `CamelCase`, `snake_case`) with inline filters in both CLI and GUI:

```text
@codex @archived in:my-service after:14d MaxIdleConns
```

<details>
<summary><strong>View all inline Query DSL filters</strong></summary>
<br />

| Filter | Description | Example |
| :--- | :--- | :--- |
| `@cursor`, `@codex`, `@agy`, `@opencode` | Filter by provider (works for external plugins too) | `@codex timeout` |
| `@cli`, `@ide`, `@app`, `@tui`, `@exec` | Filter by client surface | `@cli migration` |
| `@archived` / `is:archived` | Only archived sessions *(default searches active + archived)* | `@archived deadlock` |
| `no:archived` / `-archived` | Only active sessions | `no:archived refactor` |
| `no:subagent` / `-subagent` | Exclude child subagent sessions | `no:subagent pool` |
| `in:<path>` / `repo:<path>` | Match workspace path substring | `in:my-service auth` |
| `after:<window>` / `since:<date>` | Time window (`24h`, `7d`, `2w`, `2026-12-01`) | `after:7d panic` |

</details>

---

## Zero-Local-Model AI Search

Recall avoids multi-gigabyte local models and slow vector re-indexing by pairing local SQLite FTS5 with **Cloud AI Agentic Search**:

1. Your cloud LLM receives two read-only local tools: `search_sessions` (multi-query FTS5 with RRF fusion) and `read_session_turns`.
2. The agent translates vague symptoms into multiple keyword/code queries, reads the exact relevant turns to verify conclusions, and replies with clickable session citations.
3. Every snippet passes through `redact_secrets` (scrubbing `sk-*`, `AKIA*`, `ghp_*`, `Bearer`/JWT tokens, PEM private keys, and DB credentials) and respects `~/.recall/.recallignore`.

<details>
<summary><strong>Cloud LLM presets (OpenAI, Gemini, OpenRouter, DeepSeek) &amp; MCP Server config</strong></summary>
<br />

**`~/.recall/config.toml`**:

```toml
[llm]
api_base = "https://api.openai.com/v1"   # or Gemini / OpenRouter / DeepSeek / custom gateway
model = "gpt-4o-mini"
redact_before_send = true
```

**Cross-IDE MCP Server** (add to Cursor, Codex, Antigravity, or OpenCode):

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

Full reference: [docs/CONFIGURATION.md](docs/CONFIGURATION.md).

</details>

---

## Extending to Any New IDE

Drop a manifest and a ~70-line script in any language into `~/.recall/providers/<name>/` — no Rust rebuild required:

<details>
<summary><strong>Minimal external provider layout &amp; manifest</strong></summary>
<br />

```json
// ~/.recall/providers/claude-code/provider.json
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

Implement 5 JSON-RPC 2.0 methods over stdio (`detect`, `list_changes`, `fetch_turns`, `watch_targets`, plus optional `list_actions`) and run `recall doctor && recall sync`.

- Full spec: [docs/PROVIDER_PROTOCOL.md](docs/PROVIDER_PROTOCOL.md)
- Runnable Python example: [examples/provider-python/](examples/provider-python/)

</details>

---

## Documentation & Contributing

- [Architecture Internals](docs/ARCHITECTURE.md) — indexing pipeline, tokenizer, host DB safety, and launcher design
- [Configuration Guide](docs/CONFIGURATION.md) — LLM presets, `.recallignore`, hotkeys, terminals, and MCP setup
- [SessionProvider Protocol v1.0](docs/PROVIDER_PROTOCOL.md) — building custom IDE/CLI plugins
- [Contributing Guide](CONTRIBUTING.md) — local dev checks (`make check-all`) and PR guidelines

<div align="center">
  <sub>Released under the <a href="LICENSE">MIT License</a>.</sub>
</div>
