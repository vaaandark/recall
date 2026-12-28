use crate::model::*;
use anyhow::Result;
use std::path::PathBuf;

/// Unified SessionProvider protocol.
///
/// Any IDE, AI coding CLI, or external JSON-RPC plugin implements these
/// methods to gain full indexing, fuzzy/FTS5 search, cloud AI Agentic Q&A,
/// archived filtering, CLI, GUI popup, and MCP support automatically.
pub trait SessionProvider: Send + Sync {
    /// 1. Static provider metadata & declared capabilities.
    fn manifest(&self) -> ProviderManifest;

    /// 2. Auto-detect whether this tool has local session data on this machine.
    fn detect(&self, override_roots: &[PathBuf]) -> DetectResult;

    /// 3. Incrementally discover created/updated/deleted sessions since `cursor`.
    fn list_changes(&self, cursor: Option<&SyncCursor>) -> Result<ChangeSet>;

    /// 4. Fetch normalized turns for a given session, optionally resuming from `from_turn`.
    fn fetch_turns(&self, locator: &SessionLocator, from_turn: Option<u32>) -> Result<Vec<Turn>>;

    /// 5. Paths to watch via FSEvents/inotify for near-real-time updates.
    fn watch_targets(&self) -> Vec<WatchSpec>;

    /// [Optional] 6. Build the primary native resume/open action for this session.
    fn build_resume_action(&self, _session: &SessionMeta) -> Option<ActionSpec> {
        None
    }

    /// [Optional] 7. List all available jump/resume actions for this session (primary first).
    fn list_actions(&self, session: &SessionMeta) -> Vec<SessionAction> {
        let mut actions = Vec::new();
        if let Some(primary) = self.build_resume_action(session) {
            let desc = match &primary {
                ActionSpec::ShellCommand { display, .. }
                | ActionSpec::OpenPath { display, .. }
                | ActionSpec::OpenUrl { display, .. }
                | ActionSpec::CopyText { display, .. } => display.clone(),
            };
            actions.push(SessionAction {
                id: "resume".to_string(),
                label: "Resume Session".to_string(),
                description: desc,
                is_primary: true,
                spec: primary,
            });
        }
        actions
    }

    /// [Optional] 8. Diagnostic check surfaced by `recall doctor`.
    fn health_check(&self) -> HealthStatus {
        let detected = self.detect(&[]);
        if detected.available {
            HealthStatus::ok(detected.detail)
        } else {
            HealthStatus::fail(detected.detail)
        }
    }
}
