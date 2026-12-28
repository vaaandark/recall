use crate::db::IndexDb;
use crate::sync::{SyncEngine, SyncReport};
use anyhow::Result;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use recall_protocol::SessionProvider;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

/// Watch all registered providers' filesystem targets with debouncing and run incremental syncs.
pub fn run_watch_loop<F>(
    db_path: PathBuf,
    providers: Vec<Arc<dyn SessionProvider>>,
    debounce: Duration,
    poll_fallback: Duration,
    mut on_sync: F,
) -> Result<()>
where
    F: FnMut(SyncReport),
{
    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher: RecommendedWatcher = notify::recommended_watcher(move |res| {
        let _ = tx.send(res);
    })?;

    let mut watched_count = 0usize;
    for provider in &providers {
        for spec in provider.watch_targets() {
            if !spec.path.exists() {
                continue;
            }
            let mode = if spec.recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            match watcher.watch(&spec.path, mode) {
                Ok(_) => {
                    watched_count += 1;
                    debug!("watching {:?}", spec.path);
                }
                Err(err) => {
                    warn!("failed to watch {:?}: {}", spec.path, err);
                }
            }
        }
    }

    info!(
        "Recall watcher active on {} paths (debounce={}ms)",
        watched_count,
        debounce.as_millis()
    );

    // Perform an initial incremental sync immediately
    if let Ok(mut db) = IndexDb::open(&db_path) {
        if let Ok(report) = SyncEngine::sync_providers(&mut db, &providers, false) {
            on_sync(report);
        }
    }

    let mut last_event: Option<Instant> = None;
    let mut last_sync = Instant::now();

    loop {
        match rx.recv_timeout(Duration::from_millis(400)) {
            Ok(Ok(_ev)) => {
                last_event = Some(Instant::now());
            }
            Ok(Err(err)) => {
                debug!("watcher event error: {}", err);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        let should_sync_from_event = last_event.map(|t| t.elapsed() >= debounce).unwrap_or(false);
        let should_sync_from_poll = last_sync.elapsed() >= poll_fallback;

        if should_sync_from_event || should_sync_from_poll {
            last_event = None;
            last_sync = Instant::now();
            match IndexDb::open(&db_path) {
                Ok(mut db) => match SyncEngine::sync_providers(&mut db, &providers, false) {
                    Ok(report) => {
                        if report.total_updated > 0 || should_sync_from_event {
                            on_sync(report);
                        }
                    }
                    Err(err) => warn!("watch sync failed: {}", err),
                },
                Err(err) => warn!("open index db in watcher failed: {}", err),
            }
        }
    }

    Ok(())
}
