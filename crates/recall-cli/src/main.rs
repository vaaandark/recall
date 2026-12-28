mod mcp;

use anyhow::{anyhow, Result};
use chrono::DateTime;
use clap::{Parser, Subcommand};
use recall_ai::{AgenticSearcher, AskEvent, AskOptions};
use recall_core::{
    execute_action, run_watch_loop, IndexDb, LaunchMode, RecallConfig, SearchRequest, SyncEngine,
};
use recall_providers::ProviderRegistry;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "recall",
    version,
    about = "Unified AI-powered search and jump across Cursor, Codex, Antigravity (IDE & CLI), OpenCode, and extensible providers"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Check detected IDE/CLI providers, index health, and cloud LLM configuration
    Doctor,

    /// List registered built-in and external providers
    Providers {
        #[arg(long)]
        json: bool,
    },

    /// Incrementally sync sessions (including archived & CLI) from all or selected providers
    Sync {
        /// Comma-separated provider IDs (e.g. cursor,codex,antigravity,opencode)
        #[arg(short, long, value_delimiter = ',')]
        provider: Vec<String>,
        /// Force full re-index ignoring saved watermarks
        #[arg(long)]
        full: bool,
        #[arg(long)]
        json: bool,
    },

    /// Watch all provider directories via filesystem events and incrementally sync in real time
    Watch {
        /// Debounce window in milliseconds after filesystem events
        #[arg(long, default_value_t = 1500)]
        debounce_ms: u64,
        /// Periodic fallback sync interval in seconds
        #[arg(long, default_value_t = 60)]
        poll_secs: u64,
    },

    /// Fast local fuzzy + FTS5 search across active & archived sessions (supports DSL: @codex @archived in:repo after:7d)
    Search {
        /// Search query (leave empty to browse recent sessions)
        #[arg(default_value = "")]
        query: Vec<String>,
        #[arg(short, long, value_delimiter = ',')]
        provider: Vec<String>,
        /// Only show archived sessions
        #[arg(long, conflicts_with = "active_only")]
        archived: bool,
        /// Exclude archived sessions
        #[arg(long)]
        active_only: bool,
        /// Exclude subagent child sessions
        #[arg(long)]
        no_subagents: bool,
        /// Filter by workspace substring
        #[arg(long = "in")]
        workspace: Option<String>,
        /// Filter by recency (e.g. 7d, 24h, 2026-12-01)
        #[arg(long)]
        after: Option<String>,
        #[arg(short, long, default_value_t = 15)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },

    /// Cloud AI Agentic Search (multi-query FTS5 + turn drill-down + citations; zero local models)
    Ask {
        /// Natural language question
        question: Vec<String>,
        #[arg(short, long, value_delimiter = ',')]
        provider: Vec<String>,
        #[arg(long, conflicts_with = "active_only")]
        archived: bool,
        #[arg(long)]
        active_only: bool,
        #[arg(long = "in")]
        workspace: Option<String>,
        #[arg(short, long)]
        model: Option<String>,
        #[arg(long)]
        json: bool,
    },

    /// Show full turns of a session or export clean Markdown
    Show {
        /// Session UID or prefix (e.g. codex:00000001)
        uid: String,
        /// Focus around a 1-based turn index
        #[arg(long)]
        turn: Option<u32>,
        /// Number of turns before/after `--turn` to display
        #[arg(long, default_value_t = 4)]
        context: u32,
        /// Export clean Markdown transcript to file
        #[arg(long)]
        export: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },

    /// Jump into or resume a session in its native CLI / IDE / App
    Resume {
        /// Session UID or prefix (e.g. codex:00000001, antigravity:00000002)
        uid: String,
        /// Specific action ID to execute (e.g. resume_cli, open_ide, open_app, reveal_source, copy_id)
        #[arg(short, long)]
        action: Option<String>,
        /// List all available jump/resume actions for this session
        #[arg(long)]
        list_actions: bool,
        /// Launch shell commands in a new desktop terminal window instead of the current terminal
        #[arg(long)]
        new_terminal: bool,
        /// Print the resume command/action without executing
        #[arg(long)]
        print_only: bool,
        #[arg(long)]
        json: bool,
    },

    /// Show index statistics across providers (active / archived / CLI / subagents)
    Stats {
        #[arg(long)]
        json: bool,
    },

    /// Run Recall as a stdio MCP Server so any IDE agent can search other IDEs' sessions
    Mcp,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let config = RecallConfig::load()?;
    let registry = ProviderRegistry::load(&config);
    let db_path = RecallConfig::index_db_path();
    let mut db = IndexDb::open(&db_path)?;

    match cli.command {
        Commands::Doctor => {
            println!("Recall home: {}", RecallConfig::data_dir().display());
            println!("Config file: {}", RecallConfig::config_path().display());
            println!("Index DB:    {}", db_path.display());
            println!(
                "Cloud LLM:   {} (model: {}, key configured: {})",
                config.llm.resolved_api_base(),
                config.llm.resolved_model(),
                config.llm.resolved_api_key().is_some()
            );
            println!("Terminal:    {}", config.gui.preferred_terminal);
            println!("\nProviders:");
            for p in registry.all() {
                let m = p.manifest();
                let d = p.detect(&[]);
                let status = if d.available { "OK" } else { "NOT FOUND" };
                let kind = if m.is_external {
                    "external"
                } else {
                    "built-in"
                };
                println!(
                    "  - {:<12} [{}] ({}) -> {} | {}",
                    m.id, status, kind, m.display_name, d.detail
                );
            }
            let stats = db.stats()?;
            println!(
                "\nIndexed: {} sessions ({} active, {} archived, {} subagents), {} chunks",
                stats.total_sessions,
                stats.active_sessions,
                stats.archived_sessions,
                stats.subagent_sessions,
                stats.total_chunks
            );
        }

        Commands::Providers { json } => {
            let manifests: Vec<_> = registry.all().iter().map(|p| p.manifest()).collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&manifests)?);
            } else {
                for m in manifests {
                    let surfaces: Vec<_> = m.surfaces.iter().map(|s| s.as_str()).collect();
                    println!(
                        "{:<12} {:<28} surfaces=[{}] {}",
                        m.id,
                        m.display_name,
                        surfaces.join(","),
                        if m.is_external { "(external)" } else { "" }
                    );
                }
            }
        }

        Commands::Sync {
            provider,
            full,
            json,
        } => {
            let selected = registry.filter_ids(&provider);
            let report = SyncEngine::sync_providers(&mut db, &selected, full)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                for p in &report.providers {
                    if let Some(err) = &p.error {
                        println!(
                            "  [ERR] {:<12} {} ({} ms)",
                            p.provider_id, err, p.elapsed_ms
                        );
                    } else {
                        println!(
                            "  [OK]  {:<12} discovered={:<4} updated={:<4} skipped={:<4} chunks={:<5} ({} ms)",
                            p.provider_id,
                            p.discovered,
                            p.updated,
                            p.skipped_unchanged,
                            p.chunks_written,
                            p.elapsed_ms
                        );
                    }
                }
                println!(
                    "Sync complete: {} sessions updated, {} chunks written in {} ms",
                    report.total_updated, report.total_chunks, report.elapsed_ms
                );
            }
        }

        Commands::Watch {
            debounce_ms,
            poll_secs,
        } => {
            drop(db);
            println!(
                "Watching {} providers for session updates (Ctrl+C to stop)...",
                registry.all().len()
            );
            run_watch_loop(
                db_path,
                registry.all().to_vec(),
                Duration::from_millis(debounce_ms),
                Duration::from_secs(poll_secs),
                |report| {
                    if report.total_updated > 0 {
                        println!(
                            "[{}] synced {} updated sessions ({} chunks) in {} ms",
                            chrono::Local::now().format("%H:%M:%S"),
                            report.total_updated,
                            report.total_chunks,
                            report.elapsed_ms
                        );
                    }
                },
            )?;
        }

        Commands::Search {
            query,
            provider,
            archived,
            active_only,
            no_subagents,
            workspace,
            after,
            limit,
            json,
        } => {
            let archived_opt = if archived {
                Some(true)
            } else if active_only {
                Some(false)
            } else {
                None
            };
            let after_ms = after
                .as_deref()
                .and_then(recall_core::tokenizer::parse_after_spec);

            let req = SearchRequest {
                query: query.join(" "),
                providers: provider,
                surfaces: Vec::new(),
                archived: archived_opt,
                exclude_subagents: no_subagents,
                workspace_contains: workspace,
                after_ms,
                limit,
            };
            let hits = db.search(&req)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&hits)?);
            } else if hits.is_empty() {
                println!("No matching sessions found. Run `recall sync` first if index is empty.");
            } else {
                for (i, h) in hits.iter().enumerate() {
                    let s = &h.session;
                    let arch = if s.is_archived { " [ARCHIVED]" } else { "" };
                    let sub = if s.is_subagent { " [SUB]" } else { "" };
                    let ts = format_ts(s.updated_at_ms);
                    let short_ws = shorten_home(&s.workspace_path);
                    println!(
                        "{:>2}. [{}:{}]{}{}  {}  ({})",
                        i + 1,
                        s.provider_id,
                        s.client_surface.as_str(),
                        arch,
                        sub,
                        s.title,
                        ts
                    );
                    println!(
                        "    uid={}  turns={}-{}  ws={}",
                        s.uid, h.matched_turn_start, h.matched_turn_end, short_ws
                    );
                    let one_line = h.snippet.replace('\n', " ");
                    println!(
                        "    {}\n",
                        recall_core::chunker::truncate_chars(&one_line, 160)
                    );
                }
            }
        }

        Commands::Ask {
            question,
            provider,
            archived,
            active_only,
            workspace,
            model,
            json,
        } => {
            let q = question.join(" ");
            if q.trim().is_empty() {
                return Err(anyhow!(
                    "Please provide a question, e.g. `recall ask \"What was the root cause of the Redis timeout last week?\"`"
                ));
            }
            let archived_opt = if archived {
                Some(true)
            } else if active_only {
                Some(false)
            } else {
                None
            };
            let searcher = AgenticSearcher::new(config);
            let opts = AskOptions {
                question: q,
                providers: provider,
                archived: archived_opt,
                workspace_contains: workspace,
                model_override: model,
            };
            let resp = searcher
                .ask(&db_path, &registry, &opts, |ev| {
                    if !json {
                        match ev {
                            AskEvent::Status { message } => eprintln!("· {}", message),
                            AskEvent::ToolCall { name, summary } => {
                                eprintln!("· [{}] {}", name, summary)
                            }
                            AskEvent::Final { .. } => {}
                        }
                    }
                })
                .await?;

            if json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("\n{}\n", resp.answer);
                if !resp.citations.is_empty() {
                    println!("--- Referenced Sessions ---");
                    for c in &resp.citations {
                        let arch = if c.is_archived { " [ARCHIVED]" } else { "" };
                        println!(
                            "• [{}:{}]{} {} ({}) [Turn #{}-#{}]",
                            c.provider_id,
                            c.client_surface,
                            arch,
                            c.title,
                            c.uid,
                            c.turn_start,
                            c.turn_end
                        );
                    }
                }
            }
        }

        Commands::Show {
            uid,
            turn,
            context,
            export,
            json,
        } => {
            let sess = db
                .get_session(&uid)?
                .ok_or_else(|| anyhow!("Session '{}' not found", uid))?;
            let turns = if let Some(provider) = registry.by_id(&sess.provider_id) {
                provider
                    .fetch_turns(&sess.locator, None)
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

            let filtered: Vec<_> = if let Some(center) = turn {
                let lo = center.saturating_sub(context);
                let hi = center.saturating_add(context);
                turns
                    .into_iter()
                    .filter(|t| t.turn_index >= lo && t.turn_index <= hi)
                    .collect()
            } else {
                turns
            };

            if let Some(export_path) = export {
                let mut md = format!(
                    "# {}\n\n- UID: `{}`\n- Provider: `{}` ({})\n- Archived: `{}`\n- Workspace: `{}`\n- Updated: {}\n\n---\n\n",
                    sess.title,
                    sess.uid,
                    sess.provider_id,
                    sess.client_surface.as_str(),
                    sess.is_archived,
                    sess.workspace_path,
                    format_ts(sess.updated_at_ms)
                );
                for t in &filtered {
                    md.push_str(&format!(
                        "## Turn #{} ({})\n\n{}\n\n",
                        t.turn_index,
                        t.role.as_str(),
                        t.text
                    ));
                }
                std::fs::write(&export_path, md)?;
                println!(
                    "Exported {} turns to {}",
                    filtered.len(),
                    export_path.display()
                );
            } else if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "session": sess,
                        "turns": filtered
                    }))?
                );
            } else {
                println!(
                    "[{}] {} (archived={}, ws={})\n",
                    sess.uid,
                    sess.title,
                    sess.is_archived,
                    shorten_home(&sess.workspace_path)
                );
                if filtered.is_empty() {
                    for c in db.get_chunks(&sess.uid, 30)? {
                        println!(
                            "--- Chunk Turn {}-{} ---\n{}\n",
                            c.turn_start, c.turn_end, c.raw_excerpt
                        );
                    }
                } else {
                    for t in &filtered {
                        println!(
                            "=== Turn #{} [{}] ===\n{}\n",
                            t.turn_index,
                            t.role.as_str().to_uppercase(),
                            t.text
                        );
                    }
                }
            }
        }

        Commands::Resume {
            uid,
            action,
            list_actions,
            new_terminal,
            print_only,
            json,
        } => {
            let sess = db
                .get_session(&uid)?
                .ok_or_else(|| anyhow!("Session '{}' not found", uid))?;
            let provider = registry
                .by_id(&sess.provider_id)
                .ok_or_else(|| anyhow!("Provider '{}' not registered", sess.provider_id))?;
            let actions = config.order_actions_for_provider(
                &sess.provider_id,
                provider.list_actions(&sess.to_meta()),
            );
            if actions.is_empty() {
                return Err(anyhow!(
                    "Provider '{}' has no jump/resume actions for this session",
                    sess.provider_id
                ));
            }

            if list_actions {
                if json {
                    println!("{}", serde_json::to_string_pretty(&actions)?);
                } else {
                    println!("Available actions for {} ({}):", sess.uid, sess.title);
                    for a in &actions {
                        let primary_tag = if a.is_primary { " [primary]" } else { "" };
                        println!(
                            "  - {:<16} {}{}: {}",
                            a.id, a.label, primary_tag, a.description
                        );
                    }
                }
                return Ok(());
            }

            let chosen = if let Some(aid) = action {
                actions.into_iter().find(|a| a.id == aid).ok_or_else(|| {
                    anyhow!("Action '{}' not found. Use --list-actions to inspect.", aid)
                })?
            } else {
                actions.into_iter().next().unwrap()
            };

            let mode = if print_only {
                LaunchMode::DryRun
            } else if new_terminal {
                LaunchMode::InNewTerminal {
                    preferred_terminal: config.gui.preferred_terminal.clone(),
                }
            } else {
                LaunchMode::InCurrentTerminal
            };

            let outcome = execute_action(&chosen.spec, &mode)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&outcome)?);
            } else {
                println!("Action:  {} ({})", chosen.label, chosen.id);
                if let Some(cmd) = &outcome.command_line {
                    println!("Command: {}", cmd);
                } else {
                    println!("Target:  {}", outcome.display);
                }
            }
        }

        Commands::Stats { json } => {
            let stats = db.stats()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&stats)?);
            } else {
                println!(
                    "Total: {} sessions ({} active, {} archived, {} subagents) | {} chunks\n",
                    stats.total_sessions,
                    stats.active_sessions,
                    stats.archived_sessions,
                    stats.subagent_sessions,
                    stats.total_chunks
                );
                println!(
                    "{:<14} {:>7} {:>7} {:>9} {:>6} {:>9}",
                    "PROVIDER", "TOTAL", "ACTIVE", "ARCHIVED", "CLI", "SUBAGENT"
                );
                for (pid, c) in &stats.by_provider {
                    println!(
                        "{:<14} {:>7} {:>7} {:>9} {:>6} {:>9}",
                        pid, c.total, c.active, c.archived, c.cli, c.subagents
                    );
                }
            }
        }

        Commands::Mcp => {
            mcp::run_mcp_stdio(&db, &registry, &config)?;
        }
    }

    Ok(())
}

fn format_ts(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

fn shorten_home(path: &str) -> String {
    if let Some(home) = std::env::var_os("HOME") {
        let home_str = home.to_string_lossy();
        if let Some(rest) = path.strip_prefix(home_str.as_ref()) {
            return format!("~{}", rest);
        }
    }
    path.to_string()
}
