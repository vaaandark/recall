use anyhow::{anyhow, Context, Result};
use recall_protocol::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

/// Wraps any external executable implementing the Recall SessionProvider JSON-RPC 2.0 protocol.
/// Drop `provider.json` + script into `~/.recall/providers/<name>/` to adapt any new IDE/CLI.
pub struct ExternalProvider {
    config: ExternalProviderConfig,
    plugin_dir: PathBuf,
    req_seq: AtomicU64,
}

impl ExternalProvider {
    pub fn load_from_dir(dir: &Path) -> Result<Self> {
        let manifest_path = dir.join("provider.json");
        let raw = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("read {:?}", manifest_path))?;
        let config: ExternalProviderConfig =
            serde_json::from_str(&raw).with_context(|| format!("parse {:?}", manifest_path))?;
        if config.command.is_empty() {
            return Err(anyhow!(
                "external provider '{}' has empty command",
                config.id
            ));
        }
        Ok(Self {
            config,
            plugin_dir: dir.to_path_buf(),
            req_seq: AtomicU64::new(1),
        })
    }

    fn call_rpc(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.req_seq.fetch_add(1, Ordering::Relaxed);
        let req = JsonRpcRequest::new(id, method, params);
        let req_line = serde_json::to_string(&req)?;

        let mut cmd = Command::new(&self.config.command[0]);
        cmd.args(&self.config.command[1..])
            .current_dir(&self.plugin_dir)
            .envs(&self.config.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().with_context(|| {
            format!(
                "spawn external provider '{}' ({:?})",
                self.config.id, self.config.command
            )
        })?;

        if let Some(mut stdin) = child.stdin.take() {
            writeln!(stdin, "{}", req_line)?;
            stdin.flush()?;
        }

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("external provider stdout unavailable"))?;
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line)?;

        let _ = child.wait();

        if line.trim().is_empty() {
            return Err(anyhow!(
                "external provider '{}' returned empty response for {}",
                self.config.id,
                method
            ));
        }

        let resp: JsonRpcResponse = serde_json::from_str(line.trim()).with_context(|| {
            format!(
                "invalid JSON-RPC response from '{}': {}",
                self.config.id,
                line.trim()
            )
        })?;
        if let Some(err) = resp.error {
            return Err(anyhow!(
                "external provider '{}' error ({}): {}",
                self.config.id,
                err.code,
                err.message
            ));
        }
        Ok(resp.result.unwrap_or(Value::Null))
    }
}

impl SessionProvider for ExternalProvider {
    fn manifest(&self) -> ProviderManifest {
        ProviderManifest {
            id: self.config.id.clone(),
            display_name: self.config.display_name.clone(),
            version: self.config.version.clone(),
            surfaces: self.config.surfaces.clone(),
            capabilities: self.config.capabilities.clone(),
            is_external: true,
        }
    }

    fn detect(&self, override_roots: &[PathBuf]) -> DetectResult {
        match self.call_rpc("detect", json!({ "override_roots": override_roots })) {
            Ok(v) => serde_json::from_value(v).unwrap_or(DetectResult {
                available: false,
                roots: Vec::new(),
                detail: "invalid detect payload".to_string(),
            }),
            Err(e) => DetectResult {
                available: false,
                roots: Vec::new(),
                detail: e.to_string(),
            },
        }
    }

    fn list_changes(&self, cursor: Option<&SyncCursor>) -> Result<ChangeSet> {
        let res = self.call_rpc("list_changes", json!({ "cursor": cursor }))?;
        let changes: ChangeSet = serde_json::from_value(res)?;
        Ok(changes)
    }

    fn fetch_turns(&self, locator: &SessionLocator, from_turn: Option<u32>) -> Result<Vec<Turn>> {
        let res = self.call_rpc(
            "fetch_turns",
            json!({ "locator": locator, "from_turn": from_turn }),
        )?;
        let turns: Vec<Turn> = serde_json::from_value(res)?;
        Ok(turns)
    }

    fn watch_targets(&self) -> Vec<WatchSpec> {
        self.call_rpc("watch_targets", json!({}))
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    fn build_resume_action(&self, session: &SessionMeta) -> Option<ActionSpec> {
        self.call_rpc("build_resume_action", json!({ "session": session }))
            .ok()
            .and_then(|v| {
                if v.is_null() {
                    None
                } else {
                    serde_json::from_value(v).ok()
                }
            })
    }

    fn list_actions(&self, session: &SessionMeta) -> Vec<SessionAction> {
        if let Ok(v) = self.call_rpc("list_actions", json!({ "session": session })) {
            if let Ok(actions) = serde_json::from_value::<Vec<SessionAction>>(v) {
                if !actions.is_empty() {
                    return actions;
                }
            }
        }
        // Fall back to wrapping build_resume_action if the plugin doesn't implement list_actions
        if let Some(primary) = self.build_resume_action(session) {
            let desc = match &primary {
                ActionSpec::ShellCommand { display, .. }
                | ActionSpec::OpenPath { display, .. }
                | ActionSpec::OpenUrl { display, .. }
                | ActionSpec::CopyText { display, .. } => display.clone(),
            };
            vec![SessionAction {
                id: "resume".to_string(),
                label: "Resume Session".to_string(),
                description: desc,
                is_primary: true,
                spec: primary,
            }]
        } else {
            Vec::new()
        }
    }
}
