use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Client surface where a session originated.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientSurface {
    Ide,
    Cli,
    App,
    Tui,
    Exec,
    Subagent,
    Unknown,
}

impl ClientSurface {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ide => "ide",
            Self::Cli => "cli",
            Self::App => "app",
            Self::Tui => "tui",
            Self::Exec => "exec",
            Self::Subagent => "subagent",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "ide" | "vscode" => Self::Ide,
            "cli" => Self::Cli,
            "app" | "desktop" => Self::App,
            "tui" => Self::Tui,
            "exec" => Self::Exec,
            "subagent" => Self::Subagent,
            _ => Self::Unknown,
        }
    }
}

/// Capabilities declared by a provider or an individual session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    ArchivedSessions,
    Subagents,
    Resume,
    OpenWorkspace,
    IncrementalTurns,
    ExportMarkdown,
}

/// Static manifest describing a provider implementation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderManifest {
    pub id: String,
    pub display_name: String,
    pub version: String,
    pub surfaces: Vec<ClientSurface>,
    pub capabilities: Vec<Capability>,
    #[serde(default)]
    pub is_external: bool,
}

/// Detection outcome for a provider on the current machine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectResult {
    pub available: bool,
    pub roots: Vec<PathBuf>,
    pub detail: String,
}

/// Health check report for `recall doctor`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthStatus {
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl HealthStatus {
    pub fn ok(msg: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: msg.into(),
            warnings: Vec::new(),
        }
    }

    pub fn warn(msg: impl Into<String>, warnings: Vec<String>) -> Self {
        Self {
            ok: true,
            message: msg.into(),
            warnings,
        }
    }

    pub fn fail(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: msg.into(),
            warnings: Vec::new(),
        }
    }
}

/// Opaque incremental sync cursor persisted per provider.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncCursor {
    pub value: String,
    #[serde(default)]
    pub updated_at_ms: i64,
}

/// Opaque handle allowing a provider to locate & lazily load a session's turns.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionLocator {
    pub kind: String,
    pub primary_path: String,
    #[serde(default)]
    pub secondary_path: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub extra: BTreeMap<String, String>,
}

/// Canonical session metadata normalized across all IDE/CLI providers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    /// Globally unique ID: `<provider_id>:<native_id>`.
    pub uid: String,
    pub provider_id: String,
    pub native_id: String,
    pub client_surface: ClientSurface,
    #[serde(default)]
    pub parent_uid: Option<String>,
    #[serde(default)]
    pub is_subagent: bool,
    pub title: String,
    pub preview: String,
    pub workspace_path: String,
    #[serde(default)]
    pub git_branch: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub agent_name: String,
    pub is_archived: bool,
    #[serde(default)]
    pub archived_at_ms: Option<i64>,
    #[serde(default)]
    pub is_pinned: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    #[serde(default)]
    pub message_count: u32,
    pub locator: SessionLocator,
    pub watermark: String,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
}

/// Incremental discovery batch returned by `list_changes`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChangeSet {
    pub upserted: Vec<SessionMeta>,
    #[serde(default)]
    pub deleted_uids: Vec<String>,
    pub next_cursor: SyncCursor,
}

/// Role of a normalized conversation turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnRole {
    User,
    Assistant,
    System,
    Tool,
}

impl TurnRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::System => "system",
            Self::Tool => "tool",
        }
    }
}

/// Compact summary of a tool call inside an agent turn (noise stripped).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolCallSummary {
    pub name: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub error_excerpt: Option<String>,
}

/// Single normalized conversation turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    pub turn_index: u32,
    pub role: TurnRole,
    pub timestamp_ms: i64,
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallSummary>,
    #[serde(default)]
    pub files: Vec<String>,
}

/// File-system watch specification for live incremental indexing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchSpec {
    pub path: PathBuf,
    pub recursive: bool,
    pub debounce_ms: u64,
}

/// Native action to jump back into, inspect, or resume a session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActionSpec {
    ShellCommand {
        program: String,
        args: Vec<String>,
        cwd: Option<String>,
        display: String,
    },
    OpenPath {
        path: String,
        app: Option<String>,
        #[serde(default)]
        reveal_in_finder: bool,
        #[serde(default)]
        clipboard_hint: Option<String>,
        display: String,
    },
    OpenUrl {
        url: String,
        #[serde(default)]
        clipboard_hint: Option<String>,
        display: String,
    },
    CopyText {
        text: String,
        display: String,
    },
}

/// Named, user-facing action available for a session (primary resume + secondary jump options).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionAction {
    pub id: String,
    pub label: String,
    pub description: String,
    pub is_primary: bool,
    pub spec: ActionSpec,
}

pub fn make_uid(provider_id: &str, native_id: &str) -> String {
    format!("{}:{}", provider_id, native_id)
}
