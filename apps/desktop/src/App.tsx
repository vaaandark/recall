import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface StoredSession {
  uid: string;
  provider_id: string;
  native_id: string;
  client_surface: string;
  is_subagent: boolean;
  title: string;
  preview: string;
  workspace_path: string;
  git_branch: string;
  model: string;
  is_archived: boolean;
  updated_at_ms: number;
  turn_count: number;
}

interface SearchHit {
  session: StoredSession;
  matched_turn_start: number;
  matched_turn_end: number;
  snippet: string;
  score: number;
}

interface Turn {
  turn_index: number;
  role: string;
  timestamp_ms: number;
  text: string;
}

interface SessionAction {
  id: string;
  label: string;
  description: string;
  is_primary: boolean;
}

interface LaunchOutcome {
  executed: boolean;
  display: string;
  command_line?: string;
  copied_text?: string;
}

interface Citation {
  uid: string;
  provider_id: string;
  client_surface: string;
  is_archived: boolean;
  title: string;
  workspace_path: string;
  turn_start: number;
  turn_end: number;
  snippet: string;
}

interface AskResponse {
  answer: string;
  citations: Citation[];
  steps_taken: number;
  model: string;
}

interface AskEvent {
  kind: "status" | "tool_call" | "final";
  message?: string;
  name?: string;
  summary?: string;
}

interface SettingsPayload {
  api_base: string;
  model: string;
  api_key_configured: boolean;
  hotkey: string;
  preferred_terminal: string;
  redact_before_send: boolean;
  stats: {
    total_sessions: number;
    active_sessions: number;
    archived_sessions: number;
    total_chunks: number;
  };
}

const PROVIDERS = [
  { id: "all", label: "All" },
  { id: "cursor", label: "Cursor" },
  { id: "codex", label: "Codex" },
  { id: "antigravity", label: "Antigravity" },
  { id: "opencode", label: "OpenCode" },
];

const TERMINALS = ["auto", "iterm", "ghostty", "wezterm", "kitty", "terminal"];

function formatRelative(ms: number): string {
  if (!ms) return "";
  const diff = Math.max(0, Date.now() - ms);
  const mins = Math.floor(diff / 60000);
  if (mins < 60) return `${mins}m ago`;
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return `${hrs}h ago`;
  const days = Math.floor(hrs / 24);
  if (days < 30) return `${days}d ago`;
  return new Date(ms).toLocaleDateString();
}

function shortWorkspace(ws: string): string {
  if (!ws) return "";
  const parts = ws.split("/").filter(Boolean);
  return parts.slice(-2).join("/");
}

function renderFormattedText(text: string): React.ReactNode {
  return text.split("\n").map((line, lineIdx) => {
    const tokens = line.split(/(\*\*[^*]+\*\*|`[^`]+`)/g);
    return (
      <div key={lineIdx} className={line.trim() === "" ? "md-blank" : "md-line"}>
        {tokens.map((tok, i) => {
          if (tok.startsWith("**") && tok.endsWith("**")) {
            return <strong key={i}>{tok.slice(2, -2)}</strong>;
          }
          if (tok.startsWith("`") && tok.endsWith("`")) {
            return (
              <code key={i} className="inline-code">
                {tok.slice(1, -1)}
              </code>
            );
          }
          return <React.Fragment key={i}>{tok}</React.Fragment>;
        })}
      </div>
    );
  });
}

export default function App() {
  const [mode, setMode] = useState<"search" | "ai">("search");
  const [query, setQuery] = useState("");
  const [provider, setProvider] = useState("all");
  const [onlyArchived, setOnlyArchived] = useState(false);
  const [hideSubagents, setHideSubagents] = useState(true);

  const [hits, setHits] = useState<SearchHit[]>([]);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const [turns, setTurns] = useState<Turn[]>([]);
  const [actions, setActions] = useState<SessionAction[]>([]);
  const [showActionMenu, setShowActionMenu] = useState(false);
  const [loadingTurns, setLoadingTurns] = useState(false);

  const [aiLoading, setAiLoading] = useState(false);
  const [aiTrace, setAiTrace] = useState<string[]>([]);
  const [aiResp, setAiResp] = useState<AskResponse | null>(null);
  const [aiError, setAiError] = useState<string | null>(null);

  const [toast, setToast] = useState<string | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const [settings, setSettings] = useState<SettingsPayload | null>(null);
  const [apiBaseInput, setApiBaseInput] = useState("");
  const [modelInput, setModelInput] = useState("");
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [hotkeyInput, setHotkeyInput] = useState("Alt+Space");
  const [terminalInput, setTerminalInput] = useState("auto");
  const [syncing, setSyncing] = useState(false);

  const inputRef = useRef<HTMLInputElement>(null);

  const notify = (msg: string) => {
    setToast(msg);
    setTimeout(() => setToast(null), 2800);
  };

  const runSearch = useCallback(async () => {
    const cleanQuery = query.startsWith("?") ? query.slice(1).trim() : query;
    try {
      const res = await invoke<SearchHit[]>("search_sessions", {
        req: {
          query: cleanQuery,
          providers: provider === "all" ? [] : [provider],
          surfaces: [],
          archived: onlyArchived ? true : null,
          exclude_subagents: hideSubagents,
          workspace_contains: null,
          after_ms: null,
          limit: 30,
        },
      });
      setHits(res);
      setSelectedIdx(0);
    } catch (err) {
      notify(`Search error: ${String(err)}`);
    }
  }, [query, provider, onlyArchived, hideSubagents]);

  useEffect(() => {
    if (mode === "search") {
      const t = setTimeout(runSearch, 40);
      return () => clearTimeout(t);
    }
  }, [mode, runSearch]);

  const selectedHit = hits[selectedIdx];
  useEffect(() => {
    if (!selectedHit || mode !== "search") return;
    setShowActionMenu(false);
    setLoadingTurns(true);
    invoke<Turn[]>("get_session_turns", {
      uid: selectedHit.session.uid,
      startTurn: Math.max(1, selectedHit.matched_turn_start - 2),
    })
      .then(setTurns)
      .catch(() => setTurns([]))
      .finally(() => setLoadingTurns(false));

    invoke<SessionAction[]>("get_session_actions", {
      uid: selectedHit.session.uid,
    })
      .then(setActions)
      .catch(() => setActions([]));
  }, [selectedHit?.session.uid, mode]);

  useEffect(() => {
    let active = true;
    const unsubs: Array<() => void> = [];
    listen("recall:focused", () => {
      inputRef.current?.focus();
      inputRef.current?.select();
    }).then((u) => {
      if (active) unsubs.push(u);
      else u();
    });

    listen<AskEvent>("recall:ai-event", (e) => {
      const ev = e.payload;
      if (ev.kind === "status" && ev.message) {
        setAiTrace((prev) => [...prev, ev.message!]);
      } else if (ev.kind === "tool_call") {
        setAiTrace((prev) => [...prev, `${ev.name}: ${ev.summary}`]);
      }
    }).then((u) => {
      if (active) unsubs.push(u);
      else u();
    });

    return () => {
      active = false;
      unsubs.forEach((u) => u());
    };
  }, []);

  useEffect(() => {
    let active = true;
    let unsub: (() => void) | null = null;
    listen("recall:synced", () => {
      if (mode === "search") runSearch();
    }).then((u) => {
      if (active) unsub = u;
      else u();
    });
    return () => {
      active = false;
      if (unsub) unsub();
    };
  }, [mode, runSearch]);

  const runAiAsk = async () => {
    const q = query.startsWith("?") ? query.slice(1).trim() : query.trim();
    if (!q) return;
    setAiLoading(true);
    setAiError(null);
    setAiResp(null);
    setAiTrace([]);
    try {
      const res = await invoke<AskResponse>("ask_ai", {
        opts: {
          question: q,
          providers: provider === "all" ? [] : [provider],
          archived: onlyArchived ? true : null,
          workspace_contains: null,
          model_override: null,
        },
      });
      setAiResp(res);
    } catch (err) {
      setAiError(String(err));
    } finally {
      setAiLoading(false);
    }
  };

  const runSessionAction = async (uid: string, actionId?: string) => {
    try {
      const res = await invoke<LaunchOutcome>("execute_session_action", {
        uid,
        actionId: actionId ?? null,
      });
      if (res.copied_text) {
        await navigator.clipboard.writeText(res.copied_text).catch(() => {});
      }
      setShowActionMenu(false);
      notify(res.executed ? `Launched: ${res.display}` : `Copied: ${res.display}`);
    } catch (err) {
      notify(String(err));
    }
  };

  const openSettings = async () => {
    try {
      const s = await invoke<SettingsPayload>("get_settings");
      setSettings(s);
      setApiBaseInput(s.api_base);
      setModelInput(s.model);
      setHotkeyInput(s.hotkey);
      setTerminalInput(s.preferred_terminal || "auto");
      setApiKeyInput("");
      setShowSettings(true);
    } catch (err) {
      notify(String(err));
    }
  };

  const handleSaveSettings = async () => {
    try {
      await invoke("save_settings", {
        input: {
          api_base: apiBaseInput,
          model: modelInput,
          api_key: apiKeyInput || null,
          hotkey: hotkeyInput,
          preferred_terminal: terminalInput,
          redact_before_send: true,
        },
      });
      setShowSettings(false);
      notify("Settings saved");
    } catch (err) {
      notify(String(err));
    }
  };

  const handleSync = async () => {
    setSyncing(true);
    try {
      const rep = await invoke<{ total_updated: number; elapsed_ms: number }>("sync_now", {
        full: false,
      });
      notify(`Synced ${rep.total_updated} updated sessions in ${rep.elapsed_ms}ms`);
      runSearch();
    } catch (err) {
      notify(String(err));
    } finally {
      setSyncing(false);
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      if (showSettings) {
        setShowSettings(false);
      } else if (showActionMenu) {
        setShowActionMenu(false);
      } else {
        invoke("hide_window");
      }
      return;
    }
    if (e.key === "Tab") {
      e.preventDefault();
      setMode((m) => (m === "search" ? "ai" : "search"));
      return;
    }
    if ((e.metaKey || e.ctrlKey) && e.key === ",") {
      e.preventDefault();
      openSettings();
      return;
    }
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k" && selectedHit) {
      e.preventDefault();
      setShowActionMenu((v) => !v);
      return;
    }
    if (mode === "search") {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIdx((i) => Math.min(hits.length - 1, i + 1));
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIdx((i) => Math.max(0, i - 1));
      } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && selectedHit) {
        e.preventDefault();
        runSessionAction(selectedHit.session.uid);
      }
    } else if (mode === "ai" && e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      runAiAsk();
    }
  };

  const onInputChange = (val: string) => {
    setQuery(val);
    if (val.startsWith("?") && mode !== "ai") {
      setMode("ai");
    }
  };

  const primaryAction = actions[0];

  return (
    <div className="shell" onKeyDown={handleKeyDown}>
      {/* Top Spotlight Search Bar */}
      <div className="search-bar" data-tauri-drag-region>
        <button
          className={`mode-pill ${mode}`}
          onClick={() => setMode((m) => (m === "search" ? "ai" : "search"))}
          title="Press Tab to toggle Search / Cloud AI Ask"
        >
          {mode === "ai" ? "✦ AI Ask" : "⌘ Search"}
        </button>
        <input
          ref={inputRef}
          autoFocus
          className="search-input"
          value={query}
          onChange={(e) => onInputChange(e.target.value)}
          placeholder={
            mode === "ai"
              ? "Ask across all IDE/CLI & archived sessions... (Press Enter)"
              : "Search Cursor, Codex, Antigravity, OpenCode... (@codex @archived in:repo)"
          }
        />
        {mode === "ai" && (
          <button className="ask-btn" onClick={runAiAsk} disabled={aiLoading}>
            {aiLoading ? "Thinking..." : "Ask ↵"}
          </button>
        )}
        <button className="icon-btn" onClick={handleSync} disabled={syncing} title="Sync now">
          {syncing ? "⟳" : "↻"}
        </button>
        <button className="icon-btn" onClick={openSettings} title="Settings (Cmd+,)">
          ⚙
        </button>
      </div>

      {/* Filter Pills */}
      <div className="filters">
        {PROVIDERS.map((p) => (
          <button
            key={p.id}
            className={`chip ${provider === p.id ? "active" : ""}`}
            onClick={() => setProvider(p.id)}
          >
            {p.label}
          </button>
        ))}
        <span className="sep" />
        <button
          className={`chip ${onlyArchived ? "active amber" : ""}`}
          onClick={() => setOnlyArchived((v) => !v)}
        >
          {onlyArchived ? "Archived Only" : "Active + Archived"}
        </button>
        <button
          className={`chip ${hideSubagents ? "active" : ""}`}
          onClick={() => setHideSubagents((v) => !v)}
        >
          {hideSubagents ? "Subagents Hidden" : "Include Subagents"}
        </button>
      </div>

      {/* Main Split Content */}
      {mode === "search" ? (
        <div className="split">
          <div className="list-pane">
            {hits.length === 0 ? (
              <div className="empty">No matching sessions. Click ↻ to sync local IDE history.</div>
            ) : (
              hits.map((h, idx) => (
                <div
                  key={h.session.uid}
                  className={`hit-item ${idx === selectedIdx ? "selected" : ""}`}
                  onClick={() => setSelectedIdx(idx)}
                  onDoubleClick={() => runSessionAction(h.session.uid)}
                >
                  <div className="hit-badges">
                    <span className={`badge p-${h.session.provider_id}`}>
                      {h.session.provider_id}
                    </span>
                    <span className="badge surface">{h.session.client_surface}</span>
                    {h.session.is_archived && <span className="badge archived">archived</span>}
                    <span className="time">{formatRelative(h.session.updated_at_ms)}</span>
                  </div>
                  <div className="hit-title">{h.session.title}</div>
                  <div className="hit-meta">
                    {shortWorkspace(h.session.workspace_path)}
                    {h.matched_turn_start > 0 ? ` · Turn #${h.matched_turn_start}` : ""}
                  </div>
                </div>
              ))
            )}
          </div>

          <div className="preview-pane">
            {selectedHit ? (
              <>
                <div className="preview-header">
                  <div className="preview-meta-col">
                    <div className="preview-title">{selectedHit.session.title}</div>
                    <div className="preview-sub">
                      {selectedHit.session.uid} ·{" "}
                      {selectedHit.session.workspace_path || "No workspace"}
                    </div>
                  </div>
                  <div className="action-group">
                    <button
                      className="resume-btn"
                      onClick={() => runSessionAction(selectedHit.session.uid)}
                      title={primaryAction?.description}
                    >
                      {primaryAction ? primaryAction.label : "Resume"} ⌘↵
                    </button>
                    {actions.length > 1 && (
                      <button
                        className="icon-btn"
                        onClick={() => setShowActionMenu((v) => !v)}
                        title="More jump actions (Cmd+K)"
                      >
                        ▾
                      </button>
                    )}
                    {showActionMenu && (
                      <div className="action-menu">
                        {actions.map((a) => (
                          <button
                            key={a.id}
                            className="action-menu-item"
                            onClick={() => runSessionAction(selectedHit.session.uid, a.id)}
                          >
                            <div className="action-menu-label">{a.label}</div>
                            <div className="action-menu-desc">{a.description}</div>
                          </button>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
                <div className="turns-scroll">
                  {loadingTurns ? (
                    <div className="empty">Loading transcript...</div>
                  ) : turns.length === 0 ? (
                    <div className="turn-card">
                      <div className="turn-body">{selectedHit.snippet}</div>
                    </div>
                  ) : (
                    turns.map((t) => (
                      <div
                        key={t.turn_index}
                        className={`turn-card role-${t.role} ${
                          t.turn_index >= selectedHit.matched_turn_start &&
                          t.turn_index <= selectedHit.matched_turn_end
                            ? "matched"
                            : ""
                        }`}
                      >
                        <div className="turn-role">
                          #{t.turn_index} · {t.role.toUpperCase()}
                        </div>
                        <pre className="turn-body">{t.text}</pre>
                      </div>
                    ))
                  )}
                </div>
              </>
            ) : (
              <div className="empty">Select a session to preview turns</div>
            )}
          </div>
        </div>
      ) : (
        <div className="ai-pane">
          {aiTrace.length > 0 && (
            <div className="ai-trace">
              {aiTrace.map((t, i) => (
                <div key={i} className="trace-line">
                  · {t}
                </div>
              ))}
            </div>
          )}
          {aiError && <div className="ai-error">{aiError}</div>}
          {aiResp ? (
            <div className="ai-result">
              <div className="ai-answer">{renderFormattedText(aiResp.answer)}</div>
              {aiResp.citations.length > 0 && (
                <div className="citations">
                  <div className="cit-header">
                    Cited Sessions ({aiResp.citations.length}) · {aiResp.model}
                  </div>
                  {aiResp.citations.map((c) => (
                    <div
                      key={c.uid}
                      className="cit-card"
                      onClick={() => runSessionAction(c.uid)}
                      title="Click to jump/resume this session"
                    >
                      <span className={`badge p-${c.provider_id}`}>{c.provider_id}</span>
                      {c.is_archived && <span className="badge archived">archived</span>}
                      <span className="cit-title">{c.title}</span>
                      <span className="cit-turn">
                        Turn #{c.turn_start}-{c.turn_end}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          ) : (
            !aiLoading && (
              <div className="empty">
                Cloud AI Agentic Search (zero local models). Ask naturally, e.g.
                <br />
                <code>What was the root cause of the Redis timeout in my archived sessions?</code>
              </div>
            )
          )}
        </div>
      )}

      {/* Footer Shortcut Legend */}
      <div className="footer">
        <span>Tab Search/AI</span>
        <span>↑↓ Navigate</span>
        <span>⌘↵ Jump/Resume</span>
        <span>⌘K Actions</span>
        <span>⌘, Settings</span>
        <span>Esc Hide</span>
        {toast && <span className="toast">{toast}</span>}
      </div>

      {/* Settings Drawer */}
      {showSettings && (
        <div className="modal-backdrop" onClick={() => setShowSettings(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h3>Recall Settings (Cloud LLM · Zero Local Models)</h3>
            {settings && (
              <div className="stats-bar">
                Indexed: {settings.stats.total_sessions} sessions ({settings.stats.active_sessions}{" "}
                active, {settings.stats.archived_sessions} archived) · {settings.stats.total_chunks}{" "}
                chunks
              </div>
            )}
            <label>
              API Base URL (OpenAI-compatible)
              <input value={apiBaseInput} onChange={(e) => setApiBaseInput(e.target.value)} />
            </label>
            <label>
              Model
              <input value={modelInput} onChange={(e) => setModelInput(e.target.value)} />
            </label>
            <label>
              API Key {settings?.api_key_configured ? "(configured — leave blank to keep)" : ""}
              <input
                type="password"
                value={apiKeyInput}
                onChange={(e) => setApiKeyInput(e.target.value)}
                placeholder="sk-..."
              />
            </label>
            <label>
              Preferred Terminal for CLI Resume
              <select
                value={terminalInput}
                onChange={(e) => setTerminalInput(e.target.value)}
                className="select-input"
              >
                {TERMINALS.map((t) => (
                  <option key={t} value={t}>
                    {t}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Global Hotkey (takes effect on restart)
              <input value={hotkeyInput} onChange={(e) => setHotkeyInput(e.target.value)} />
            </label>
            <div className="modal-actions">
              <button className="chip" onClick={() => setShowSettings(false)}>
                Cancel
              </button>
              <button className="ask-btn" onClick={handleSaveSettings}>
                Save
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
