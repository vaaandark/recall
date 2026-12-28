use anyhow::{Context, Result};
use recall_protocol::{ActionSpec, SessionAction};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    /// OpenAI-compatible base URL (works with OpenAI, Gemini OpenAI-compat, DeepSeek, internal gateways).
    #[serde(default = "default_api_base")]
    pub api_base: String,
    /// Model name (e.g. gpt-4o-mini, gemini-2.5-flash, claude-3-5-haiku).
    #[serde(default = "default_model")]
    pub model: String,
    /// API key (can also be provided via RECALL_API_KEY or OPENAI_API_KEY env var).
    #[serde(default)]
    pub api_key: String,
    /// Optional custom headers for enterprise gateways.
    #[serde(default)]
    pub extra_headers: BTreeMap<String, String>,
    /// Max tool-calling iterations in Agentic Search.
    #[serde(default = "default_max_steps")]
    pub max_agent_steps: usize,
    /// Always scrub secrets before sending snippets to cloud LLM.
    #[serde(default = "default_true")]
    pub redact_before_send: bool,
}

fn default_api_base() -> String {
    "https://api.openai.com/v1".to_string()
}

fn default_model() -> String {
    "gpt-4o-mini".to_string()
}

fn default_max_steps() -> usize {
    6
}

fn default_true() -> bool {
    true
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            api_base: default_api_base(),
            model: default_model(),
            api_key: String::new(),
            extra_headers: BTreeMap::new(),
            max_agent_steps: default_max_steps(),
            redact_before_send: true,
        }
    }
}

impl LlmConfig {
    pub fn resolved_api_key(&self) -> Option<String> {
        if let Ok(v) = std::env::var("RECALL_API_KEY") {
            if !v.trim().is_empty() {
                return Some(v);
            }
        }
        if !self.api_key.trim().is_empty() {
            return Some(self.api_key.clone());
        }
        if let Ok(v) = std::env::var("OPENAI_API_KEY") {
            if !v.trim().is_empty() {
                return Some(v);
            }
        }
        None
    }

    pub fn resolved_api_base(&self) -> String {
        std::env::var("RECALL_API_BASE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                std::env::var("OPENAI_BASE_URL")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            })
            .unwrap_or_else(|| self.api_base.clone())
    }

    pub fn resolved_model(&self) -> String {
        std::env::var("RECALL_MODEL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| self.model.clone())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuiConfig {
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
    #[serde(default = "default_true")]
    pub include_archived_by_default: bool,
    #[serde(default)]
    pub hide_subagents_by_default: bool,
    /// Preferred terminal emulator when resuming CLI sessions from GUI ("auto" | "iterm" | "ghostty" | "wezterm" | "kitty" | "terminal").
    #[serde(default = "default_terminal")]
    pub preferred_terminal: String,
    /// GUI appearance theme ("system" | "light" | "dark").
    #[serde(default = "default_theme")]
    pub theme: String,
}

fn default_hotkey() -> String {
    "CommandOrControl+Shift+K".to_string()
}

fn default_terminal() -> String {
    "auto".to_string()
}

fn default_theme() -> String {
    "system".to_string()
}

impl Default for GuiConfig {
    fn default() -> Self {
        Self {
            hotkey: default_hotkey(),
            include_archived_by_default: true,
            hide_subagents_by_default: false,
            preferred_terminal: default_terminal(),
            theme: default_theme(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RecallConfig {
    #[serde(default)]
    pub llm: LlmConfig,
    #[serde(default)]
    pub gui: GuiConfig,
    /// Workspace path substrings excluded from cloud AI context (still searchable locally via FTS5).
    #[serde(default)]
    pub ai_ignore_workspaces: Vec<String>,
    /// Optional per-provider root path overrides.
    #[serde(default)]
    pub provider_roots: BTreeMap<String, Vec<PathBuf>>,
    /// Disabled provider IDs.
    #[serde(default)]
    pub disabled_providers: Vec<String>,
    /// Optional per-provider default open mode ("auto" | "gui" | "cli").
    #[serde(default)]
    pub default_open_mode: BTreeMap<String, String>,
}

impl RecallConfig {
    pub fn data_dir() -> PathBuf {
        if let Ok(custom) = std::env::var("RECALL_HOME") {
            if !custom.trim().is_empty() {
                return PathBuf::from(custom);
            }
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".recall")
    }

    pub fn config_path() -> PathBuf {
        Self::data_dir().join("config.toml")
    }

    pub fn index_db_path() -> PathBuf {
        Self::data_dir().join("index.db")
    }

    pub fn external_providers_dir() -> PathBuf {
        Self::data_dir().join("providers")
    }

    pub fn load() -> Result<Self> {
        let dir = Self::data_dir();
        fs::create_dir_all(&dir).with_context(|| format!("create recall dir {:?}", dir))?;
        let path = Self::config_path();
        if !path.exists() {
            let cfg = Self::default();
            cfg.save()?;
            return Ok(cfg);
        }
        let raw = fs::read_to_string(&path).with_context(|| format!("read {:?}", path))?;
        let mut cfg: Self = toml::from_str(&raw).with_context(|| format!("parse {:?}", path))?;
        // Also merge optional ~/.recall/.recallignore lines
        let ignore_file = dir.join(".recallignore");
        if ignore_file.exists() {
            if let Ok(content) = fs::read_to_string(&ignore_file) {
                for line in content.lines() {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with('#') {
                        cfg.ai_ignore_workspaces.push(trimmed.to_string());
                    }
                }
            }
        }
        Ok(cfg)
    }

    pub fn save(&self) -> Result<()> {
        let dir = Self::data_dir();
        fs::create_dir_all(&dir)?;
        let raw = toml::to_string_pretty(self)?;
        fs::write(Self::config_path(), raw)?;
        Ok(())
    }

    pub fn is_workspace_ai_ignored(&self, workspace_path: &str) -> bool {
        if workspace_path.is_empty() {
            return false;
        }
        let lower = workspace_path.to_ascii_lowercase();
        self.ai_ignore_workspaces
            .iter()
            .any(|pat| !pat.is_empty() && lower.contains(&pat.to_ascii_lowercase()))
    }

    /// Reorder a provider's session actions according to `[default_open_mode]` ("auto" | "gui" | "cli").
    pub fn order_actions_for_provider(
        &self,
        provider_id: &str,
        mut actions: Vec<SessionAction>,
    ) -> Vec<SessionAction> {
        if actions.len() <= 1 {
            return actions;
        }
        let pref = self
            .default_open_mode
            .get(provider_id)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();

        let target_idx = match pref.as_str() {
            "gui" | "app" | "ide" => actions.iter().position(|a| {
                matches!(a.id.as_str(), "open_app" | "open_ide")
                    || matches!(
                        &a.spec,
                        ActionSpec::OpenUrl { .. } | ActionSpec::OpenPath { app: Some(_), .. }
                    )
            }),
            "cli" | "terminal" => actions.iter().position(|a| {
                a.id == "resume_cli" || matches!(&a.spec, ActionSpec::ShellCommand { .. })
            }),
            _ => None,
        };

        if let Some(idx) = target_idx {
            if idx != 0 {
                let preferred = actions.remove(idx);
                actions.insert(0, preferred);
            }
            for (i, a) in actions.iter_mut().enumerate() {
                a.is_primary = i == 0;
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_actions() -> Vec<SessionAction> {
        vec![
            SessionAction {
                id: "resume_cli".to_string(),
                label: "Resume in CLI".to_string(),
                description: "cli resume".to_string(),
                is_primary: true,
                spec: ActionSpec::ShellCommand {
                    program: "codex".to_string(),
                    args: vec!["resume".to_string(), "1".to_string()],
                    cwd: None,
                    display: "codex resume 1".to_string(),
                },
            },
            SessionAction {
                id: "open_app".to_string(),
                label: "Open in App".to_string(),
                description: "codex://threads/1".to_string(),
                is_primary: false,
                spec: ActionSpec::OpenUrl {
                    url: "codex://threads/1".to_string(),
                    clipboard_hint: None,
                    display: "Open app".to_string(),
                },
            },
        ]
    }

    #[test]
    fn prefers_gui_or_cli_action_per_provider_config() {
        let mut cfg = RecallConfig::default();
        cfg.default_open_mode
            .insert("codex".to_string(), "gui".to_string());

        let gui_first = cfg.order_actions_for_provider("codex", sample_actions());
        assert_eq!(gui_first[0].id, "open_app");
        assert!(gui_first[0].is_primary);
        assert!(!gui_first[1].is_primary);

        cfg.default_open_mode
            .insert("codex".to_string(), "cli".to_string());
        let cli_first = cfg.order_actions_for_provider("codex", gui_first);
        assert_eq!(cli_first[0].id, "resume_cli");
        assert!(cli_first[0].is_primary);
        assert!(!cli_first[1].is_primary);
    }
}
