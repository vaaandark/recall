use crate::chunker::{build_chunks, BuiltChunk};
use crate::db::IndexDb;
use anyhow::Result;
use rayon::prelude::*;
use recall_protocol::{SessionMeta, SessionProvider};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;
use tracing::{debug, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderSyncStats {
    pub provider_id: String,
    pub discovered: usize,
    pub updated: usize,
    pub skipped_unchanged: usize,
    pub deleted: usize,
    pub chunks_written: usize,
    pub elapsed_ms: u128,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub providers: Vec<ProviderSyncStats>,
    pub total_updated: usize,
    pub total_chunks: usize,
    pub elapsed_ms: u128,
}

pub struct SyncEngine;

impl SyncEngine {
    /// Incrementally sync a set of providers into `IndexDb`.
    pub fn sync_providers(
        db: &mut IndexDb,
        providers: &[Arc<dyn SessionProvider>],
        full: bool,
    ) -> Result<SyncReport> {
        let total_start = Instant::now();
        let mut results = Vec::new();
        let mut total_updated = 0;
        let mut total_chunks = 0;

        for provider in providers {
            let stats = Self::sync_one(db, provider.as_ref(), full);
            total_updated += stats.updated;
            total_chunks += stats.chunks_written;
            results.push(stats);
        }

        Ok(SyncReport {
            providers: results,
            total_updated,
            total_chunks,
            elapsed_ms: total_start.elapsed().as_millis(),
        })
    }

    pub fn sync_one(
        db: &mut IndexDb,
        provider: &dyn SessionProvider,
        full: bool,
    ) -> ProviderSyncStats {
        let manifest = provider.manifest();
        let started = Instant::now();
        let mut stats = ProviderSyncStats {
            provider_id: manifest.id.clone(),
            discovered: 0,
            updated: 0,
            skipped_unchanged: 0,
            deleted: 0,
            chunks_written: 0,
            elapsed_ms: 0,
            error: None,
        };

        let mut run = || -> Result<()> {
            if full {
                db.clear_sync_cursor(&manifest.id)?;
            }
            let cursor = if full {
                None
            } else {
                db.get_sync_cursor(&manifest.id)?
            };
            let existing_watermarks = db.existing_watermarks(&manifest.id)?;
            let changes = provider.list_changes(cursor.as_ref())?;
            stats.discovered = changes.upserted.len();

            // Filter to only sessions whose watermark changed (or full rebuild requested)
            let mut to_index: Vec<SessionMeta> = Vec::new();
            for meta in changes.upserted {
                let unchanged = !full
                    && existing_watermarks
                        .get(&meta.uid)
                        .map(|wm| wm == &meta.watermark)
                        .unwrap_or(false);
                if unchanged {
                    stats.skipped_unchanged += 1;
                } else {
                    to_index.push(meta);
                }
            }

            // Fetch turns & build chunks in parallel batches so memory stays bounded
            for batch_metas in to_index.chunks(64) {
                let built: Vec<(SessionMeta, Vec<BuiltChunk>)> = batch_metas
                    .par_iter()
                    .map(|meta| {
                        let turns = match provider.fetch_turns(&meta.locator, None) {
                            Ok(t) => t,
                            Err(err) => {
                                debug!("fetch_turns failed for {}: {}", meta.uid, err);
                                Vec::new()
                            }
                        };
                        let mut meta_out = meta.clone();
                        if !turns.is_empty() {
                            meta_out.message_count = turns.len() as u32;
                            if meta_out.preview.is_empty() {
                                if let Some(first) =
                                    turns.iter().find(|t| !t.text.trim().is_empty())
                                {
                                    meta_out.preview =
                                        crate::chunker::truncate_chars(&first.text, 240);
                                }
                            }
                        }
                        let chunks = build_chunks(&meta_out, &turns);
                        (meta_out, chunks)
                    })
                    .collect();

                for (_, chunks) in &built {
                    stats.chunks_written += chunks.len();
                }
                stats.updated += built.len();
                db.upsert_batch(&built)?;
            }

            if !changes.deleted_uids.is_empty() {
                stats.deleted = changes.deleted_uids.len();
                db.delete_sessions(&changes.deleted_uids)?;
            }

            db.set_sync_cursor(&manifest.id, &changes.next_cursor)?;
            Ok(())
        };

        if let Err(err) = run() {
            warn!("sync failed for {}: {:?}", manifest.id, err);
            stats.error = Some(err.to_string());
        }
        stats.elapsed_ms = started.elapsed().as_millis();
        stats
    }
}
