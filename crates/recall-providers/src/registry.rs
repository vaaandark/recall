use crate::antigravity::AntigravityProvider;
use crate::codex::CodexProvider;
use crate::cursor::CursorProvider;
use crate::external::ExternalProvider;
use crate::opencode::OpenCodeProvider;
use recall_core::RecallConfig;
use recall_protocol::SessionProvider;
use std::collections::HashSet;
use std::fs;
use std::sync::Arc;
use tracing::warn;

pub struct ProviderRegistry {
    providers: Vec<Arc<dyn SessionProvider>>,
}

impl ProviderRegistry {
    /// Load all built-in providers plus any external JSON-RPC plugins in `~/.recall/providers/`.
    pub fn load(config: &RecallConfig) -> Self {
        let disabled: HashSet<String> = config
            .disabled_providers
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();

        let mut providers: Vec<Arc<dyn SessionProvider>> = Vec::new();

        let builtins: Vec<Arc<dyn SessionProvider>> = vec![
            Arc::new(CursorProvider::new(
                config
                    .provider_roots
                    .get("cursor")
                    .cloned()
                    .unwrap_or_default(),
            )),
            Arc::new(CodexProvider::new(
                config
                    .provider_roots
                    .get("codex")
                    .cloned()
                    .unwrap_or_default(),
            )),
            Arc::new(AntigravityProvider::new(
                config
                    .provider_roots
                    .get("antigravity")
                    .cloned()
                    .unwrap_or_default(),
            )),
            Arc::new(OpenCodeProvider::new(
                config
                    .provider_roots
                    .get("opencode")
                    .cloned()
                    .unwrap_or_default(),
            )),
        ];

        for p in builtins {
            if !disabled.contains(&p.manifest().id) {
                providers.push(p);
            }
        }

        // Auto-discover external JSON-RPC provider plugins under `~/.recall/providers/<name>/provider.json`
        let ext_dir = RecallConfig::external_providers_dir();
        if let Ok(entries) = fs::read_dir(&ext_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && path.join("provider.json").is_file() {
                    match ExternalProvider::load_from_dir(&path) {
                        Ok(ext) => {
                            let id = ext.manifest().id.to_ascii_lowercase();
                            if !disabled.contains(&id) {
                                providers.push(Arc::new(ext));
                            }
                        }
                        Err(err) => {
                            warn!("failed to load external provider {:?}: {}", path, err);
                        }
                    }
                }
            }
        }

        Self { providers }
    }

    pub fn all(&self) -> &[Arc<dyn SessionProvider>] {
        &self.providers
    }

    pub fn by_id(&self, id: &str) -> Option<Arc<dyn SessionProvider>> {
        let lower = id.to_ascii_lowercase();
        let canonical = match lower.as_str() {
            "agy" => "antigravity",
            "oc" => "opencode",
            other => other,
        };
        self.providers
            .iter()
            .find(|p| p.manifest().id == canonical)
            .cloned()
    }

    pub fn filter_ids(&self, ids: &[String]) -> Vec<Arc<dyn SessionProvider>> {
        if ids.is_empty() {
            return self.providers.clone();
        }
        ids.iter().filter_map(|id| self.by_id(id)).collect()
    }
}
