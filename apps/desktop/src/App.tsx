import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { ContextChip, ParsedQuote, parseUserPrompt } from "./promptParser";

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

type ThemeMode = "system" | "light" | "dark";
type ArchiveFilter = "all" | "active" | "archived";
type OpenMode = "auto" | "gui" | "cli";

interface SettingsPayload {
  api_base: string;
  model: string;
  api_key_configured: boolean;
  hotkey: string;
  preferred_terminal: string;
  theme: ThemeMode;
  redact_before_send: boolean;
  default_open_mode: Record<string, string>;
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

const OPEN_MODE_PROVIDERS = [
  { id: "cursor", label: "Cursor" },
  { id: "codex", label: "Codex" },
  { id: "antigravity", label: "Antigravity" },
  { id: "opencode", label: "OpenCode" },
];

const OPEN_MODES: OpenMode[] = ["auto", "gui", "cli"];

const TERMINALS = ["auto", "iterm", "ghostty", "wezterm", "kitty", "terminal"];
const THEMES: ThemeMode[] = ["system", "light", "dark"];

function formatRelative(ms: number): string {
  if (!ms) return "";
  const diff = Math.max(0, Date.now() - ms);
  const mins = Math.floor(diff / 60000);
  if (mins < 60) return `${mins}m`;
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return `${hrs}h`;
  const days = Math.floor(hrs / 24);
  if (days < 30) return `${days}d`;
  return new Date(ms).toLocaleDateString();
}

function shortWorkspace(ws: string): string {
  if (!ws) return "";
  const parts = ws.split("/").filter(Boolean);
  return parts.slice(-2).join("/");
}

function providerLabel(id: string): string {
  switch (id) {
    case "cursor":
      return "Cursor";
    case "codex":
      return "Codex";
    case "antigravity":
      return "Antigravity";
    case "opencode":
      return "OpenCode";
    default:
      return id;
  }
}

function normalizeMarkdown(raw: string): string {
  const segments = raw.split(/(```[\s\S]*?```)/g);
  return segments
    .map((seg, idx) => {
      if (idx % 2 === 1) return seg;
      return seg.replace(/\*\*([^\n*]+?)\s+\*\*/g, "**$1**");
    })
    .join("");
}

const MarkdownContent = React.memo(function MarkdownContent({
  content,
}: {
  content: string;
}) {
  return (
    <div className="sp-md">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          a: ({ ...props }) => (
            <a {...props} target="_blank" rel="noreferrer" />
          ),
          table: ({ children }) => (
            <div className="sp-md-table-wrap">
              <table>{children}</table>
            </div>
          ),
        }}
      >
        {normalizeMarkdown(content)}
      </ReactMarkdown>
    </div>
  );
});

function chipIcon(kind: ContextChip["kind"]): string {
  switch (kind) {
    case "file":
      return "📄";
    case "image":
      return "🖼";
    case "skill":
      return "⚡";
    case "browser":
      return "🌐";
    case "reply":
      return "↩";
    case "ide":
    default:
      return "⌘";
  }
}

function QuoteCard({ quote }: { quote: ParsedQuote }) {
  const [expanded, setExpanded] = useState(false);
  const isLong = quote.text.length > 260 || quote.text.split("\n").length > 5;
  const shownText =
    isLong && !expanded
      ? quote.text.split("\n").slice(0, 5).join("\n").slice(0, 260).trimEnd() + "…"
      : quote.text;

  return (
    <div className={`sp-quote-card kind-${quote.kind}`}>
      <div className="sp-quote-head">
        <span className="sp-quote-badge">{quote.label}</span>
        {quote.source && (
          <span className="sp-quote-source" title={quote.source}>
            {quote.source}
          </span>
        )}
        {isLong && (
          <button
            className="sp-quote-toggle"
            onClick={() => setExpanded((v) => !v)}
          >
            {expanded ? "Collapse" : "Expand"}
          </button>
        )}
      </div>
      {shownText && <div className="sp-quote-body">{shownText}</div>}
      {quote.comment && (
        <div className="sp-quote-comment">
          <MarkdownContent content={quote.comment} />
        </div>
      )}
    </div>
  );
}

function UserTurnContent({
  text,
  providerId,
}: {
  text: string;
  providerId: string;
}) {
  const [showRaw, setShowRaw] = useState(false);
  const parsed = parseUserPrompt(text, providerId);

  if (parsed.isSystemNotice) {
    return (
      <div className="sp-system-notice">
        <div className="sp-system-notice-bar">
          <span className="sp-system-notice-label">
            {parsed.systemLabel || "Context metadata"}
          </span>
          {parsed.rawFallback && (
            <button
              className="sp-quote-toggle"
              onClick={() => setShowRaw((v) => !v)}
            >
              {showRaw ? "Hide" : "Show"}
            </button>
          )}
        </div>
        {showRaw && parsed.rawFallback && (
          <pre className="sp-system-raw">{parsed.rawFallback}</pre>
        )}
      </div>
    );
  }

  return (
    <div className="sp-user-structured">
      {parsed.chips.length > 0 && (
        <div className="sp-chips">
          {parsed.chips.map((chip, i) => (
            <span
              key={`${chip.kind}-${chip.label}-${i}`}
              className={`sp-chip chip-${chip.kind}`}
              title={chip.detail || chip.label}
            >
              <span className="sp-chip-icon">{chipIcon(chip.kind)}</span>
              <span className="sp-chip-text">{chip.label}</span>
            </span>
          ))}
        </div>
      )}
      {parsed.quotes.length > 0 && (
        <div className="sp-quotes">
          {parsed.quotes.map((q, i) => (
            <QuoteCard key={i} quote={q} />
          ))}
        </div>
      )}
      {parsed.body && <MarkdownContent content={parsed.body} />}
    </div>
  );
}

function SearchIcon() {
  return (
    <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round">
      <circle cx="11" cy="11" r="7.5" />
      <line x1="20" y1="20" x2="16.5" y2="16.5" />
    </svg>
  );
}

function SparkleIcon() {
  return (
    <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor">
      <path d="M12 2l2.1 6.4L20.5 10.5l-6.4 2.1L12 19l-2.1-6.4-6.4-2.1 6.4-2.1L12 2z" />
    </svg>
  );
}

function ThemeIcon({ resolved }: { resolved: "light" | "dark" }) {
  if (resolved === "dark") {
    return (
      <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
        <circle cx="12" cy="12" r="4.5" />
        <path d="M12 2v2.5M12 19.5V22M4.93 4.93l1.77 1.77M17.3 17.3l1.77 1.77M2 12h2.5M19.5 12H22M4.93 19.07l1.77-1.77M17.3 6.7l1.77-1.77" />
      </svg>
    );
  }
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
      <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" />
    </svg>
  );
}

function SettingsIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
    </svg>
  );
}

function SyncIcon({ spinning }: { spinning: boolean }) {
  return (
    <svg className={spinning ? "spin" : ""} width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
      <path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8" />
      <path d="M3 3v5h5" />
      <path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16" />
      <path d="M16 16h5v5" />
    </svg>
  );
}

export default function App() {
  const [mode, setMode] = useState<"search" | "ai">("search");
  const [query, setQuery] = useState("");
  const [provider, setProvider] = useState("all");
  const [archiveFilter, setArchiveFilter] = useState<ArchiveFilter>("all");
  const [hideSubagents, setHideSubagents] = useState(true);

  const [themePref, setThemePref] = useState<ThemeMode>("system");
  const [systemDark, setSystemDark] = useState(() =>
    typeof window !== "undefined"
      ? window.matchMedia("(prefers-color-scheme: dark)").matches
      : true
  );

  const [hits, setHits] = useState<SearchHit[]>([]);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const [turns, setTurns] = useState<Turn[]>([]);
  const [actions, setActions] = useState<SessionAction[]>([]);
  const [showActionMenu, setShowActionMenu] = useState(false);
  const [loadingTurns, setLoadingTurns] = useState(false);

  const [aiLoading, setAiLoading] = useState(false);
  const [aiTrace, setAiTrace] = useState<string[]>([]);
  const [aiTraceExpanded, setAiTraceExpanded] = useState(false);
  const [aiResp, setAiResp] = useState<AskResponse | null>(null);
  const [aiError, setAiError] = useState<string | null>(null);
  const [aiSelectedIdx, setAiSelectedIdx] = useState(0);
  const [lastAskedQuery, setLastAskedQuery] = useState("");

  const [toast, setToast] = useState<string | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const [settings, setSettings] = useState<SettingsPayload | null>(null);
  const [apiBaseInput, setApiBaseInput] = useState("");
  const [modelInput, setModelInput] = useState("");
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [hotkeyInput, setHotkeyInput] = useState("CommandOrControl+Shift+K");
  const [terminalInput, setTerminalInput] = useState("auto");
  const [themeInput, setThemeInput] = useState<ThemeMode>("system");
  const [openModesInput, setOpenModesInput] = useState<Record<string, OpenMode>>({});
  const [syncing, setSyncing] = useState(false);

  const inputRef = useRef<HTMLInputElement>(null);
  const selectedUidRef = useRef<string | null>(null);

  const resolvedTheme: "light" | "dark" =
    themePref === "system" ? (systemDark ? "dark" : "light") : themePref;

  useEffect(() => {
    document.documentElement.dataset.theme = resolvedTheme;
  }, [resolvedTheme]);

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", onChange);
    // Load initial saved theme preference from backend
    invoke<SettingsPayload>("get_settings")
      .then((s) => {
        if (s && s.theme) {
          setThemePref(s.theme);
          setThemeInput(s.theme);
          setSettings(s);
        }
      })
      .catch(() => {});
    return () => mq.removeEventListener("change", onChange);
  }, []);

  const notify = (msg: string) => {
    setToast(msg);
    setTimeout(() => setToast(null), 2600);
  };

  const toggleThemeQuick = async () => {
    const next: ThemeMode = resolvedTheme === "dark" ? "light" : "dark";
    setThemePref(next);
    setThemeInput(next);
    try {
      const s = settings ?? (await invoke<SettingsPayload>("get_settings"));
      await invoke("save_settings", {
        input: {
          api_base: s.api_base,
          model: s.model,
          api_key: null,
          hotkey: s.hotkey,
          preferred_terminal: s.preferred_terminal || "auto",
          theme: next,
          redact_before_send: s.redact_before_send,
          default_open_mode: s.default_open_mode || {},
        },
      });
    } catch {
      // Theme still updates locally even in preview/offline mode
    }
  };

  const archivedParam =
    archiveFilter === "archived"
      ? true
      : archiveFilter === "active"
        ? false
        : null;

  const runSearch = useCallback(
    async (preserveSelection = false) => {
      const cleanQuery = query.startsWith("?") ? query.slice(1).trim() : query;
      try {
        const res = await invoke<SearchHit[]>("search_sessions", {
          req: {
            query: cleanQuery,
            providers: provider === "all" ? [] : [provider],
            surfaces: [],
            archived: archivedParam,
            exclude_subagents: hideSubagents,
            workspace_contains: null,
            after_ms: null,
            limit: 30,
          },
        });
        const ordered = [
          ...res.filter((h) => !h.session.is_archived),
          ...res.filter((h) => h.session.is_archived),
        ];
        setHits(ordered);
        if (preserveSelection && selectedUidRef.current) {
          const keptIdx = ordered.findIndex(
            (h) => h.session.uid === selectedUidRef.current
          );
          setSelectedIdx(keptIdx >= 0 ? keptIdx : 0);
        } else {
          setSelectedIdx(0);
        }
      } catch (err) {
        notify(`Search error: ${String(err)}`);
      }
    },
    [query, provider, archivedParam, hideSubagents]
  );

  useEffect(() => {
    if (mode === "search") {
      const t = setTimeout(() => runSearch(false), 40);
      return () => clearTimeout(t);
    }
  }, [mode, runSearch]);

  const selectedHit = hits[selectedIdx];
  selectedUidRef.current = selectedHit?.session.uid ?? null;

  const rawAiCitations = aiResp?.citations ?? [];
  const aiCitations = [
    ...rawAiCitations.filter((c) => !c.is_archived),
    ...rawAiCitations.filter((c) => c.is_archived),
  ];
  const selectedAiCitation =
    mode === "ai" && aiSelectedIdx > 0 ? aiCitations[aiSelectedIdx - 1] ?? null : null;

  const activeSession =
    mode === "search" && selectedHit
      ? {
          uid: selectedHit.session.uid,
          provider_id: selectedHit.session.provider_id,
          client_surface: selectedHit.session.client_surface,
          is_archived: selectedHit.session.is_archived,
          title: selectedHit.session.title,
          workspace_path: selectedHit.session.workspace_path,
          matched_turn_start: selectedHit.matched_turn_start,
          matched_turn_end: selectedHit.matched_turn_end,
          snippet: selectedHit.snippet,
        }
      : selectedAiCitation
        ? {
            uid: selectedAiCitation.uid,
            provider_id: selectedAiCitation.provider_id,
            client_surface: selectedAiCitation.client_surface,
            is_archived: selectedAiCitation.is_archived,
            title: selectedAiCitation.title,
            workspace_path: selectedAiCitation.workspace_path,
            matched_turn_start: selectedAiCitation.turn_start,
            matched_turn_end: selectedAiCitation.turn_end,
            snippet: selectedAiCitation.snippet,
          }
        : null;

  useEffect(() => {
    if (!activeSession) return;
    setShowActionMenu(false);
    setLoadingTurns(true);
    invoke<Turn[]>("get_session_turns", {
      uid: activeSession.uid,
      startTurn: Math.max(1, activeSession.matched_turn_start - 2),
    })
      .then(setTurns)
      .catch(() => setTurns([]))
      .finally(() => setLoadingTurns(false));

    invoke<SessionAction[]>("get_session_actions", {
      uid: activeSession.uid,
    })
      .then(setActions)
      .catch(() => setActions([]));
  }, [activeSession?.uid, activeSession?.matched_turn_start]);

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
      if (mode === "search") runSearch(true);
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
    setLastAskedQuery(q);
    setAiLoading(true);
    setAiError(null);
    setAiResp(null);
    setAiTrace([]);
    setAiTraceExpanded(true);
    setAiSelectedIdx(0);
    try {
      const res = await invoke<AskResponse>("ask_ai", {
        opts: {
          question: q,
          providers: provider === "all" ? [] : [provider],
          archived: archivedParam,
          workspace_contains: null,
          model_override: null,
        },
      });
      setAiResp(res);
      setAiTraceExpanded(false);
      setAiSelectedIdx(0);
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
      notify(res.executed ? res.display : `Copied: ${res.display}`);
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
      setThemeInput(s.theme || "system");
      const modes: Record<string, OpenMode> = {};
      for (const p of OPEN_MODE_PROVIDERS) {
        const raw = (s.default_open_mode?.[p.id] || "auto").toLowerCase();
        modes[p.id] = raw === "gui" || raw === "cli" ? raw : "auto";
      }
      setOpenModesInput(modes);
      setApiKeyInput("");
      setShowSettings(true);
    } catch (err) {
      notify(String(err));
    }
  };

  const handleSaveSettings = async () => {
    try {
      const payloadModes: Record<string, string> = {};
      for (const [k, v] of Object.entries(openModesInput)) {
        if (v === "gui" || v === "cli") {
          payloadModes[k] = v;
        }
      }
      await invoke("save_settings", {
        input: {
          api_base: apiBaseInput,
          model: modelInput,
          api_key: apiKeyInput || null,
          hotkey: hotkeyInput,
          preferred_terminal: terminalInput,
          theme: themeInput,
          redact_before_send: true,
          default_open_mode: payloadModes,
        },
      });
      setThemePref(themeInput);
      setSettings((prev) =>
        prev
          ? {
              ...prev,
              api_base: apiBaseInput,
              model: modelInput,
              hotkey: hotkeyInput,
              preferred_terminal: terminalInput,
              theme: themeInput,
              default_open_mode: payloadModes,
            }
          : prev
      );
      if (activeSession) {
        invoke<SessionAction[]>("get_session_actions", {
          uid: activeSession.uid,
        })
          .then(setActions)
          .catch(() => {});
      }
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
      notify(`Synced ${rep.total_updated} updates in ${rep.elapsed_ms}ms`);
      runSearch(true);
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
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k" && activeSession) {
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
      } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && activeSession) {
        e.preventDefault();
        runSessionAction(activeSession.uid);
      }
    } else if (mode === "ai") {
      const maxAiIdx = aiCitations.length;
      if (e.key === "ArrowDown" && (aiResp || aiLoading)) {
        e.preventDefault();
        setAiSelectedIdx((i) => Math.min(maxAiIdx, i + 1));
      } else if (e.key === "ArrowUp" && (aiResp || aiLoading)) {
        e.preventDefault();
        setAiSelectedIdx((i) => Math.max(0, i - 1));
      } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && activeSession) {
        e.preventDefault();
        runSessionAction(activeSession.uid);
      } else if (e.key === "Enter" && !e.shiftKey) {
        e.preventDefault();
        const cleanQ = query.startsWith("?") ? query.slice(1).trim() : query.trim();
        if (activeSession && cleanQ === lastAskedQuery) {
          runSessionAction(activeSession.uid);
        } else {
          runAiAsk();
        }
      }
    }
  };

  const onInputChange = (val: string) => {
    setQuery(val);
    if (val.startsWith("?") && mode !== "ai") {
      setMode("ai");
    }
  };

  const primaryAction = actions[0];

  const renderSessionInspector = (sess: NonNullable<typeof activeSession>) => (
    <>
      <div className="sp-inspector-head">
        <div className="sp-inspector-meta">
          <div className="sp-inspector-kicker">
            <span className={`sp-dot dot-${sess.provider_id}`} />
            <span>{providerLabel(sess.provider_id)}</span>
            <span>·</span>
            <span>{sess.client_surface.toUpperCase()}</span>
            {sess.is_archived && <span className="sp-archived-tag">Archived</span>}
          </div>
          <div className="sp-inspector-title">{sess.title}</div>
          <div className="sp-inspector-path">{sess.workspace_path || sess.uid}</div>
        </div>

        <div className="sp-action-wrap">
          <button
            className="sp-open-btn"
            onClick={() => runSessionAction(sess.uid)}
            title={primaryAction?.description}
          >
            {primaryAction ? primaryAction.label : "Open"}
          </button>
          {actions.length > 1 && (
            <button
              className="sp-more-btn"
              onClick={() => setShowActionMenu((v) => !v)}
              title="More actions (⌘K)"
            >
              ⋯
            </button>
          )}
          {showActionMenu && (
            <div className="sp-popover">
              {actions.map((a) => (
                <button
                  key={a.id}
                  className="sp-popover-item"
                  onClick={() => runSessionAction(sess.uid, a.id)}
                >
                  <div className="sp-popover-title">{a.label}</div>
                  <div className="sp-popover-desc">{a.description}</div>
                </button>
              ))}
            </div>
          )}
        </div>
      </div>

      <div className="sp-transcript">
        {loadingTurns ? (
          <div className="sp-empty">Loading transcript…</div>
        ) : (() => {
            const visibleTurns = turns.filter((t) => t.text.trim().length > 0);
            if (visibleTurns.length === 0) {
              return (
                <div className="sp-turn">
                  <MarkdownContent content={sess.snippet} />
                </div>
              );
            }
            return visibleTurns.map((t) => {
              const isMatch =
                t.turn_index >= sess.matched_turn_start &&
                t.turn_index <= sess.matched_turn_end;
              return (
                <div
                  key={t.turn_index}
                  className={`sp-turn ${t.role === "user" ? "role-user" : "role-assistant"} ${isMatch ? "matched" : ""}`}
                >
                  <div className="sp-turn-label">
                    <span className={`sp-role-pill ${t.role === "user" ? "user" : "assistant"}`}>
                      {t.role === "user" ? "You" : "Assistant"}
                    </span>
                    <span className="sp-turn-num">#{t.turn_index}</span>
                  </div>
                  {t.role === "user" ? (
                    <UserTurnContent text={t.text} providerId={sess.provider_id} />
                  ) : (
                    <MarkdownContent content={t.text} />
                  )}
                </div>
              );
            });
          })()}
      </div>
    </>
  );

  return (
    <div className="spotlight" onKeyDown={handleKeyDown}>
      {/* Spotlight Search Header */}
      <div className="sp-search-row" data-tauri-drag-region>
        <span className={`sp-leading-icon ${mode === "ai" ? "ai" : ""}`}>
          {mode === "ai" ? <SparkleIcon /> : <SearchIcon />}
        </span>
        <input
          ref={inputRef}
          autoFocus
          className="sp-input"
          value={query}
          onChange={(e) => onInputChange(e.target.value)}
          placeholder={
            mode === "ai"
              ? "Ask Recall AI across your sessions..."
              : "Recall Search"
          }
        />
        <div className="sp-header-right">
          {mode === "ai" ? (
            <button className="sp-primary-pill" onClick={runAiAsk} disabled={aiLoading}>
              {aiLoading ? "Thinking…" : "Ask ↵"}
            </button>
          ) : (
            <button
              className="sp-mode-hint"
              onClick={() => setMode("ai")}
              title="Switch to Cloud AI Ask (Tab)"
            >
              Ask AI <kbd>Tab</kbd>
            </button>
          )}
          <button
            className="sp-icon-btn"
            onClick={toggleThemeQuick}
            title={`Switch to ${resolvedTheme === "dark" ? "Light" : "Dark"} mode`}
          >
            <ThemeIcon resolved={resolvedTheme} />
          </button>
          <button className="sp-icon-btn" onClick={handleSync} disabled={syncing} title="Sync sessions">
            <SyncIcon spinning={syncing} />
          </button>
          <button className="sp-icon-btn" onClick={openSettings} title="Settings (⌘,)">
            <SettingsIcon />
          </button>
        </div>
      </div>

      {/* Subtle macOS Scope Bar */}
      <div className="sp-scope-bar">
        <div className="sp-scope-tabs">
          {PROVIDERS.map((p) => (
            <button
              key={p.id}
              className={`sp-tab ${provider === p.id ? "active" : ""}`}
              onClick={() => setProvider(p.id)}
            >
              {p.label}
            </button>
          ))}
        </div>
        <div className="sp-scope-toggles">
          <div className="sp-archive-group" role="group" aria-label="Archive filter">
            {(["all", "active", "archived"] as ArchiveFilter[]).map((f) => (
              <button
                key={f}
                className={`sp-toggle ${archiveFilter === f ? "active" : ""}`}
                onClick={() => setArchiveFilter(f)}
              >
                {f === "all" ? "All" : f === "active" ? "Active" : "Archived"}
              </button>
            ))}
          </div>
          <span className="sp-scope-sep" />
          <button
            className={`sp-toggle ${!hideSubagents ? "active" : ""}`}
            onClick={() => setHideSubagents((v) => !v)}
          >
            Subagents
          </button>
        </div>
      </div>

      {/* Main Content Area */}
      {mode === "search" ? (
        <div className="sp-body">
          {/* Left Spotlight Results List */}
          <div className="sp-sidebar">
            {hits.length === 0 ? (
              <div className="sp-empty">No matching sessions</div>
            ) : (() => {
                const activeHits = hits.filter((h) => !h.session.is_archived);
                const archivedHits = hits.filter((h) => h.session.is_archived);
                const renderHitRow = (h: SearchHit, idx: number) => {
                  const isSelected = idx === selectedIdx;
                  return (
                    <div
                      key={h.session.uid}
                      className={`sp-row ${h.session.is_archived ? "archived" : ""} ${isSelected ? "selected" : ""}`}
                      onClick={() => setSelectedIdx(idx)}
                      onDoubleClick={() => runSessionAction(h.session.uid)}
                    >
                      <span className={`sp-dot dot-${h.session.provider_id}`} />
                      <div className="sp-row-main">
                        <div className="sp-row-title-line">
                          <span className="sp-row-title">{h.session.title}</span>
                          {h.session.is_archived && (
                            <span className="sp-row-archived-badge">Archived</span>
                          )}
                        </div>
                        <div className="sp-row-sub">
                          {providerLabel(h.session.provider_id)}
                          {" · "}
                          {h.session.client_surface.toUpperCase()}
                          {h.session.workspace_path
                            ? ` · ${shortWorkspace(h.session.workspace_path)}`
                            : ""}
                        </div>
                      </div>
                      <span className="sp-row-time">{formatRelative(h.session.updated_at_ms)}</span>
                    </div>
                  );
                };
                return (
                  <>
                    {activeHits.length > 0 && (
                      <>
                        <div className="sp-section-label">
                          Active ({activeHits.length})
                        </div>
                        {activeHits.map((h, i) => renderHitRow(h, i))}
                      </>
                    )}
                    {archivedHits.length > 0 && (
                      <>
                        <div
                          className={`sp-section-label ${activeHits.length > 0 ? "sp-section-gap sp-section-archived" : "sp-section-archived"}`}
                        >
                          Archived ({archivedHits.length})
                        </div>
                        {archivedHits.map((h, i) =>
                          renderHitRow(h, activeHits.length + i)
                        )}
                      </>
                    )}
                  </>
                );
              })()}
          </div>

          {/* Right Spotlight Inspector / Preview */}
          <div className="sp-inspector">
            {activeSession ? (
              renderSessionInspector(activeSession)
            ) : (
              <div className="sp-empty">Select a session to preview</div>
            )}
          </div>
        </div>
      ) : aiLoading || aiResp || aiError ? (
        <div className="sp-body">
          {/* Left Spotlight AI Candidates Sidebar */}
          <div className="sp-sidebar">
            <div className="sp-section-label">AI Summary</div>
            <div
              className={`sp-row ${aiSelectedIdx === 0 ? "selected" : ""}`}
              onClick={() => setAiSelectedIdx(0)}
            >
              <span className="sp-row-sparkle">✦</span>
              <div className="sp-row-main">
                <div className="sp-row-title">AI Answer</div>
                <div className="sp-row-sub">
                  {aiLoading
                    ? "Searching sessions…"
                    : aiResp
                      ? `${aiResp.model} · ${aiResp.steps_taken} steps`
                      : "Search error"}
                </div>
              </div>
            </div>

            {aiLoading && aiCitations.length === 0 ? (
              <>
                <div className="sp-section-label sp-section-gap">Matched Sessions</div>
                <div className="sp-sidebar-hint">Finding matching sessions…</div>
              </>
            ) : aiCitations.length === 0 ? (
              <>
                <div className="sp-section-label sp-section-gap">Matched Sessions (0)</div>
                <div className="sp-sidebar-hint">No matching sessions</div>
              </>
            ) : (() => {
                const activeCits = aiCitations.filter((c) => !c.is_archived);
                const archivedCits = aiCitations.filter((c) => c.is_archived);
                const renderCitRow = (c: Citation, flatIdx: number) => {
                  const rowIdx = flatIdx + 1;
                  const isSelected = aiSelectedIdx === rowIdx;
                  return (
                    <div
                      key={c.uid}
                      className={`sp-row ${c.is_archived ? "archived" : ""} ${isSelected ? "selected" : ""}`}
                      onClick={() => setAiSelectedIdx(rowIdx)}
                      onDoubleClick={() => runSessionAction(c.uid)}
                      title="Click to preview · Double-click or ⌘↵ to open"
                    >
                      <span className={`sp-dot dot-${c.provider_id}`} />
                      <div className="sp-row-main">
                        <div className="sp-row-title-line">
                          <span className="sp-row-title">{c.title}</span>
                          {c.is_archived && (
                            <span className="sp-row-archived-badge">Archived</span>
                          )}
                        </div>
                        <div className="sp-row-sub">
                          {providerLabel(c.provider_id)}
                          {" · "}
                          {c.client_surface.toUpperCase()}
                          {c.workspace_path ? ` · ${shortWorkspace(c.workspace_path)}` : ""}
                        </div>
                      </div>
                      <span className="sp-row-time">#{c.turn_start}</span>
                    </div>
                  );
                };
                return (
                  <>
                    {activeCits.length > 0 && (
                      <>
                        <div className="sp-section-label sp-section-gap">
                          Active ({activeCits.length})
                        </div>
                        {activeCits.map((c, i) => renderCitRow(c, i))}
                      </>
                    )}
                    {archivedCits.length > 0 && (
                      <>
                        <div className="sp-section-label sp-section-gap sp-section-archived">
                          Archived ({archivedCits.length})
                        </div>
                        {archivedCits.map((c, i) =>
                          renderCitRow(c, activeCits.length + i)
                        )}
                      </>
                    )}
                  </>
                );
              })()}
          </div>

          {/* Right Spotlight Inspector: AI Answer OR Selected Candidate Session */}
          <div className="sp-inspector">
            {activeSession ? (
              renderSessionInspector(activeSession)
            ) : (
              <div className="sp-ai-inspector">
                <div className="sp-ai-summary-head">
                  <div className="sp-ai-summary-title">
                    <span className="sp-ai-sparkle-inline">✦</span>
                    <span>{aiLoading ? "Searching across sessions…" : "AI Summary"}</span>
                  </div>
                  {aiTrace.length > 0 && (
                    <button
                      className="sp-trace-toggle"
                      onClick={() => setAiTraceExpanded((v) => !v)}
                    >
                      {aiTrace.length} steps {aiTraceExpanded ? "▾" : "▸"}
                    </button>
                  )}
                </div>

                <div className="sp-ai-scroll">
                  {aiTraceExpanded && aiTrace.length > 0 && (
                    <div className="sp-ai-steps">
                      {aiTrace.map((line, i) => (
                        <div key={i} className="sp-ai-step">
                          <span className="sp-ai-bullet" />
                          <span>{line}</span>
                        </div>
                      ))}
                    </div>
                  )}
                  {aiError && <div className="sp-ai-error">{aiError}</div>}
                  {aiResp && (
                    <div className="sp-ai-answer">
                      <MarkdownContent content={aiResp.answer} />
                    </div>
                  )}
                </div>
              </div>
            )}
          </div>
        </div>
      ) : (
        <div className="sp-ai-view">
          <div className="sp-empty sp-ai-placeholder">
            <div className="sp-ai-placeholder-title">Ask Recall AI</div>
            <div>
              Search across Cursor, Codex, Antigravity, and OpenCode — including archived
              sessions.
            </div>
            <div className="sp-ai-example">
              “What caused the Redis connection pool timeout in my archived sessions?”
            </div>
          </div>
        </div>
      )}

      {/* Quiet Native Footer */}
      <div className="sp-footer">
        <span>
          <kbd>Tab</kbd> {mode === "search" ? "Ask AI" : "Search"}
        </span>
        <span>
          <kbd>⌘</kbd>
          <kbd>↵</kbd> Open
        </span>
        <span>
          <kbd>⌘</kbd>
          <kbd>K</kbd> Actions
        </span>
        <span>
          <kbd>⌘</kbd>
          <kbd>,</kbd> Settings
        </span>
        {toast ? (
          <span className="sp-toast">{toast}</span>
        ) : (
          <span className="sp-footer-right">
            <kbd>Esc</kbd> Close
          </span>
        )}
      </div>

      {/* Native Sheet Settings Modal */}
      {showSettings && (
        <div className="sp-modal-backdrop" onClick={() => setShowSettings(false)}>
          <div className="sp-modal" onClick={(e) => e.stopPropagation()}>
            <div className="sp-modal-head">
              <h3>Preferences</h3>
              {settings && (
                <span className="sp-modal-stats">
                  {settings.stats.total_sessions} sessions · {settings.stats.archived_sessions}{" "}
                  archived
                </span>
              )}
            </div>

            <div className="sp-field">
              <label>Appearance</label>
              <div className="sp-segmented">
                {THEMES.map((t) => (
                  <button
                    key={t}
                    className={`sp-seg-btn ${themeInput === t ? "active" : ""}`}
                    onClick={() => {
                      setThemeInput(t);
                      setThemePref(t);
                    }}
                  >
                    {t.charAt(0).toUpperCase() + t.slice(1)}
                  </button>
                ))}
              </div>
            </div>

            <div className="sp-field">
              <label>Cloud LLM Base URL</label>
              <input value={apiBaseInput} onChange={(e) => setApiBaseInput(e.target.value)} />
            </div>

            <div className="sp-field-row">
              <div className="sp-field">
                <label>Model</label>
                <input value={modelInput} onChange={(e) => setModelInput(e.target.value)} />
              </div>
              <div className="sp-field">
                <label>Terminal</label>
                <select
                  value={terminalInput}
                  onChange={(e) => setTerminalInput(e.target.value)}
                >
                  {TERMINALS.map((t) => (
                    <option key={t} value={t}>
                      {t}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="sp-field">
              <label>
                API Key {settings?.api_key_configured ? "(configured — blank keeps current)" : ""}
              </label>
              <input
                type="password"
                value={apiKeyInput}
                onChange={(e) => setApiKeyInput(e.target.value)}
                placeholder="sk-..."
              />
            </div>

            <div className="sp-field">
              <label>Default Open Mode per Agent</label>
              <div className="sp-open-modes">
                {OPEN_MODE_PROVIDERS.map((p) => {
                  const current = openModesInput[p.id] || "auto";
                  return (
                    <div key={p.id} className="sp-open-mode-row">
                      <span className="sp-open-mode-name">
                        <span className={`sp-dot dot-${p.id}`} />
                        {p.label}
                      </span>
                      <div className="sp-segmented sp-segmented-sm">
                        {OPEN_MODES.map((m) => (
                          <button
                            key={m}
                            className={`sp-seg-btn ${current === m ? "active" : ""}`}
                            onClick={() =>
                              setOpenModesInput((prev) => ({ ...prev, [p.id]: m }))
                            }
                          >
                            {m === "auto" ? "Auto" : m.toUpperCase()}
                          </button>
                        ))}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>

            <div className="sp-field">
              <label>Global Hotkey (restart to apply)</label>
              <input value={hotkeyInput} onChange={(e) => setHotkeyInput(e.target.value)} />
            </div>

            <div className="sp-modal-actions">
              <button className="sp-btn-secondary" onClick={() => setShowSettings(false)}>
                Cancel
              </button>
              <button className="sp-open-btn" onClick={handleSaveSettings}>
                Done
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
