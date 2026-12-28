use anyhow::{anyhow, Result};
use recall_protocol::ActionSpec;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub enum LaunchMode {
    /// Execute interactive shell commands directly in the current terminal (for CLI `recall resume`).
    InCurrentTerminal,
    /// Open a new terminal tab/window on the desktop (for floating GUI popup).
    InNewTerminal { preferred_terminal: String },
    /// Do not execute; only format the shell command / action description.
    DryRun,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaunchOutcome {
    pub executed: bool,
    pub display: String,
    pub command_line: Option<String>,
    pub copied_text: Option<String>,
}

/// Format a `ShellCommand` as a safe single-line POSIX command string.
pub fn format_shell_command(program: &str, args: &[String], cwd: Option<&str>) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(shell_escape(program));
    for a in args {
        parts.push(shell_escape(a));
    }
    let cmd = parts.join(" ");
    match cwd {
        Some(dir) if !dir.trim().is_empty() => format!("cd {} && {}", shell_escape(dir), cmd),
        _ => cmd,
    }
}

fn shell_escape(s: &str) -> String {
    if !s.is_empty()
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ':' | '=' | '+')
        })
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Execute any `ActionSpec` cleanly across CLI and Desktop GUI contexts.
pub fn execute_action(spec: &ActionSpec, mode: &LaunchMode) -> Result<LaunchOutcome> {
    match spec {
        ActionSpec::ShellCommand {
            program,
            args,
            cwd,
            display,
        } => {
            let full_cmd = format_shell_command(program, args, cwd.as_deref());
            match mode {
                LaunchMode::DryRun => Ok(LaunchOutcome {
                    executed: false,
                    display: display.clone(),
                    command_line: Some(full_cmd.clone()),
                    copied_text: Some(full_cmd),
                }),
                LaunchMode::InCurrentTerminal => {
                    let mut cmd = Command::new(program);
                    cmd.args(args);
                    if let Some(dir) = cwd {
                        if PathBuf::from(dir).is_dir() {
                            cmd.current_dir(dir);
                        }
                    }
                    let status = cmd.status()?;
                    if !status.success() {
                        return Err(anyhow!(
                            "resume command '{}' exited with {}",
                            display,
                            status
                        ));
                    }
                    Ok(LaunchOutcome {
                        executed: true,
                        display: display.clone(),
                        command_line: Some(full_cmd),
                        copied_text: None,
                    })
                }
                LaunchMode::InNewTerminal { preferred_terminal } => {
                    let effective_cwd = cwd.as_deref().filter(|d| Path::new(d).is_dir());
                    let launch_cmd = format_shell_command(program, args, effective_cwd);
                    let launched = launch_in_desktop_terminal(&launch_cmd, preferred_terminal)?;
                    Ok(LaunchOutcome {
                        executed: launched,
                        display: display.clone(),
                        command_line: Some(launch_cmd.clone()),
                        copied_text: Some(launch_cmd),
                    })
                }
            }
        }
        ActionSpec::OpenPath {
            path,
            app,
            reveal_in_finder,
            clipboard_hint,
            display,
        } => {
            let copied = clipboard_hint.clone().or_else(|| Some(path.clone()));
            if matches!(mode, LaunchMode::DryRun) {
                return Ok(LaunchOutcome {
                    executed: false,
                    display: display.clone(),
                    command_line: None,
                    copied_text: copied,
                });
            }
            if let Some(hint) = clipboard_hint {
                let _ = copy_to_clipboard_native(hint);
            }
            open_path_native(path, app.as_deref(), *reveal_in_finder)?;
            Ok(LaunchOutcome {
                executed: true,
                display: display.clone(),
                command_line: None,
                copied_text: copied,
            })
        }
        ActionSpec::OpenUrl {
            url,
            clipboard_hint,
            display,
        } => {
            let copied = clipboard_hint.clone().or_else(|| Some(url.clone()));
            if matches!(mode, LaunchMode::DryRun) {
                return Ok(LaunchOutcome {
                    executed: false,
                    display: display.clone(),
                    command_line: None,
                    copied_text: copied,
                });
            }
            if let Some(hint) = clipboard_hint {
                let _ = copy_to_clipboard_native(hint);
            }
            open_url_native(url)?;
            Ok(LaunchOutcome {
                executed: true,
                display: display.clone(),
                command_line: None,
                copied_text: copied,
            })
        }
        ActionSpec::CopyText { text, display } => {
            if !matches!(mode, LaunchMode::DryRun) {
                let _ = copy_to_clipboard_native(text);
            }
            Ok(LaunchOutcome {
                executed: true,
                display: display.clone(),
                command_line: None,
                copied_text: Some(text.clone()),
            })
        }
    }
}

fn open_path_native(path: &str, app: Option<&str>, reveal_in_finder: bool) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        if reveal_in_finder {
            cmd.arg("-R");
        } else if let Some(app_name) = app {
            cmd.arg("-a").arg(app_name);
        }
        cmd.arg(path);
        cmd.spawn()?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let target = if reveal_in_finder {
            Path::new(path)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string())
        } else {
            path.to_string()
        };
        if let Some(app_bin) = app {
            if Command::new(app_bin.to_ascii_lowercase())
                .arg(&target)
                .spawn()
                .is_ok()
            {
                return Ok(());
            }
        }
        Command::new("xdg-open").arg(&target).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let _ = (app, reveal_in_finder);
        Command::new("cmd")
            .args(["/C", "start", "", path])
            .spawn()?;
        Ok(())
    }
}

fn open_url_native(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(url).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd").args(["/C", "start", "", url]).spawn()?;
        Ok(())
    }
}

fn copy_to_clipboard_native(text: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        use std::process::Stdio;
        let mut child = Command::new("pbcopy").stdin(Stdio::piped()).spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        let _ = child.wait();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
    }
    Ok(())
}

fn launch_in_desktop_terminal(full_cmd: &str, preferred: &str) -> Result<bool> {
    #[cfg(target_os = "macos")]
    {
        let pref = preferred.to_ascii_lowercase();
        let choice = if pref == "auto" || pref.is_empty() {
            detect_macos_terminal()
        } else {
            pref
        };

        let escaped_for_as = escape_applescript_string(full_cmd);
        let interactive_cmd = format!("{}; exec ${{SHELL:-/bin/zsh}} -il", full_cmd);

        match choice.as_str() {
            "iterm" | "iterm2" => {
                // Use `write text` into a normal login shell session instead of `command "..."`,
                // because iTerm2 runs `command` via execvp directly (which breaks shell builtins
                // like `cd ... && ...` and skips ~/.zshrc PATH entries like nvm / ~/.local/bin).
                let script = format!(
                    r#"
tell application "iTerm"
    activate
    if (count of windows) = 0 then
        set newWin to (create window with default profile)
        tell current session of newWin
            write text "{cmd}"
        end tell
    else
        tell current window
            set newTab to (create tab with default profile)
            tell current session of newTab
                write text "{cmd}"
            end tell
        end tell
    end if
end tell
"#,
                    cmd = escaped_for_as
                );
                if run_osascript(&script) {
                    return Ok(true);
                }
                // Fallback when macOS Automation permission is not granted for Recall -> iTerm:
                // open an executable `.command` file directly in iTerm (requires no Apple Events).
                launch_macos_command_file(full_cmd, Some("iTerm"))
            }
            "ghostty" => {
                let status = Command::new("open")
                    .args([
                        "-na",
                        "Ghostty",
                        "--args",
                        "-e",
                        "/bin/zsh",
                        "-lic",
                        &interactive_cmd,
                    ])
                    .status()?;
                if status.success() {
                    Ok(true)
                } else {
                    launch_macos_command_file(full_cmd, Some("Ghostty"))
                }
            }
            "wezterm" => {
                let bin = resolve_macos_bin(
                    "wezterm",
                    &[
                        "/Applications/WezTerm.app/Contents/MacOS/wezterm",
                        "/opt/homebrew/bin/wezterm",
                        "/usr/local/bin/wezterm",
                    ],
                );
                if Command::new(&bin)
                    .args(["start", "--", "/bin/zsh", "-lic", &interactive_cmd])
                    .spawn()
                    .is_ok()
                {
                    Ok(true)
                } else {
                    launch_macos_command_file(full_cmd, Some("WezTerm"))
                }
            }
            "kitty" => {
                let bin = resolve_macos_bin(
                    "kitty",
                    &[
                        "/Applications/kitty.app/Contents/MacOS/kitty",
                        "/opt/homebrew/bin/kitty",
                        "/usr/local/bin/kitty",
                    ],
                );
                if Command::new(&bin)
                    .args(["/bin/zsh", "-lic", &interactive_cmd])
                    .spawn()
                    .is_ok()
                {
                    Ok(true)
                } else {
                    launch_macos_command_file(full_cmd, Some("kitty"))
                }
            }
            _ => {
                let script = format!(
                    "tell application \"Terminal\"\n    activate\n    do script \"{}\"\nend tell",
                    escaped_for_as
                );
                if run_osascript(&script) {
                    return Ok(true);
                }
                launch_macos_command_file(full_cmd, Some("Terminal"))
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = preferred;
        for (term, args) in [
            ("x-terminal-emulator", vec!["-e", "sh", "-lc", full_cmd]),
            ("gnome-terminal", vec!["--", "sh", "-lc", full_cmd]),
            ("kitty", vec!["sh", "-lc", full_cmd]),
        ] {
            if Command::new(term).args(&args).spawn().is_ok() {
                return Ok(true);
            }
        }
        Ok(false)
    }
    #[cfg(target_os = "windows")]
    {
        let _ = preferred;
        Command::new("cmd")
            .args(["/C", "start", "cmd", "/K", full_cmd])
            .spawn()?;
        Ok(true)
    }
}

#[cfg(target_os = "macos")]
fn escape_applescript_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
fn run_osascript(script: &str) -> bool {
    Command::new("/usr/bin/osascript")
        .args(["-e", script])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn resolve_macos_bin(default_name: &str, candidates: &[&str]) -> String {
    for c in candidates {
        if Path::new(c).is_file() {
            return (*c).to_string();
        }
    }
    default_name.to_string()
}

/// Write a temporary executable `.command` wrapper that loads the user's interactive login shell
/// (preserving nvm, Homebrew, ~/.local/bin) and open it in the target macOS terminal app.
#[cfg(target_os = "macos")]
fn launch_macos_command_file(full_cmd: &str, app_name: Option<&str>) -> Result<bool> {
    use std::os::unix::fs::PermissionsExt;

    let tmp_dir = crate::RecallConfig::data_dir().join("tmp");
    std::fs::create_dir_all(&tmp_dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let script_path = tmp_dir.join(format!("recall-launch-{}.command", ts));

    let script_body = format!(
        "#!/bin/zsh\nrm -f {}\n[ -f \"$HOME/.zprofile\" ] && source \"$HOME/.zprofile\" 2>/dev/null\n[ -f \"$HOME/.zshrc\" ] && source \"$HOME/.zshrc\" 2>/dev/null\n{}\nexec ${{SHELL:-/bin/zsh}} -il\n",
        shell_escape(&script_path.to_string_lossy()),
        full_cmd
    );
    std::fs::write(&script_path, script_body)?;
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o700))?;

    let mut cmd = Command::new("/usr/bin/open");
    if let Some(app) = app_name {
        cmd.args(["-a", app]);
    }
    cmd.arg(&script_path);
    let status = cmd.status()?;
    Ok(status.success())
}

#[cfg(target_os = "macos")]
fn detect_macos_terminal() -> String {
    for (app, id) in [
        ("/Applications/iTerm.app", "iterm"),
        ("/Applications/Ghostty.app", "ghostty"),
        ("/Applications/WezTerm.app", "wezterm"),
        ("/Applications/kitty.app", "kitty"),
    ] {
        if Path::new(app).exists() {
            return id.to_string();
        }
    }
    "terminal".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_shell_command_escaping() {
        let cmd = format_shell_command(
            "codex",
            &["resume".into(), "demo-thread-0001".into()],
            Some("/Users/dev/my project/repo"),
        );
        assert_eq!(
            cmd,
            "cd '/Users/dev/my project/repo' && codex resume demo-thread-0001"
        );
    }

    #[test]
    fn test_dry_run_outcome() {
        let spec = ActionSpec::ShellCommand {
            program: "opencode".into(),
            args: vec!["-s".into(), "sess-123".into()],
            cwd: Some("/tmp".into()),
            display: "opencode -s sess-123".into(),
        };
        let out = execute_action(&spec, &LaunchMode::DryRun).unwrap();
        assert!(!out.executed);
        assert_eq!(
            out.command_line.as_deref(),
            Some("cd /tmp && opencode -s sess-123")
        );
    }
}
