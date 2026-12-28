use crate::chunker::{truncate_chars, BuiltChunk};
use crate::tokenizer::{build_fts_query, parse_query_dsl, ArchivedFilter};
use anyhow::{Context, Result};
use chrono::Utc;
use recall_protocol::{Capability, ClientSurface, SessionLocator, SessionMeta, SyncCursor};
use rusqlite::{params, params_from_iter, types::Value as SqlValue, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredSession {
    pub uid: String,
    pub provider_id: String,
    pub native_id: String,
    pub client_surface: ClientSurface,
    pub parent_uid: Option<String>,
    pub is_subagent: bool,
    pub title: String,
    pub preview: String,
    pub workspace_path: String,
    pub git_branch: String,
    pub model: String,
    pub agent_name: String,
    pub is_archived: bool,
    pub archived_at_ms: Option<i64>,
    pub is_pinned: bool,
    pub tags: Vec<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub turn_count: u32,
    pub locator: SessionLocator,
    pub watermark: String,
    pub capabilities: Vec<Capability>,
}

impl StoredSession {
    pub fn to_meta(&self) -> SessionMeta {
        SessionMeta {
            uid: self.uid.clone(),
            provider_id: self.provider_id.clone(),
            native_id: self.native_id.clone(),
            client_surface: self.client_surface.clone(),
            parent_uid: self.parent_uid.clone(),
            is_subagent: self.is_subagent,
            title: self.title.clone(),
            preview: self.preview.clone(),
            workspace_path: self.workspace_path.clone(),
            git_branch: self.git_branch.clone(),
            model: self.model.clone(),
            agent_name: self.agent_name.clone(),
            is_archived: self.is_archived,
            archived_at_ms: self.archived_at_ms,
            is_pinned: self.is_pinned,
            tags: self.tags.clone(),
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
            message_count: self.turn_count,
            locator: self.locator.clone(),
            watermark: self.watermark.clone(),
            capabilities: self.capabilities.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredChunk {
    pub id: i64,
    pub session_uid: String,
    pub turn_start: u32,
    pub turn_end: u32,
    pub role_summary: String,
    pub raw_excerpt: String,
    pub files: Vec<String>,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub session: StoredSession,
    pub matched_turn_start: u32,
    pub matched_turn_end: u32,
    pub snippet: String,
    pub score: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchRequest {
    pub query: String,
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub surfaces: Vec<String>,
    /// None = use DSL/default (All); Some(true) = only archived; Some(false) = only active.
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub exclude_subagents: bool,
    #[serde(default)]
    pub workspace_contains: Option<String>,
    #[serde(default)]
    pub after_ms: Option<i64>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    20
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IndexStats {
    pub total_sessions: usize,
    pub archived_sessions: usize,
    pub active_sessions: usize,
    pub subagent_sessions: usize,
    pub total_chunks: usize,
    pub by_provider: BTreeMap<String, ProviderCounts>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderCounts {
    pub total: usize,
    pub active: usize,
    pub archived: usize,
    pub cli: usize,
    pub subagents: usize,
}

pub struct IndexDb {
    conn: Connection,
}

impl IndexDb {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_URI,
        )
        .with_context(|| format!("open index db {:?}", path))?;

        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;

        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS sessions (
                uid               TEXT PRIMARY KEY,
                provider_id       TEXT NOT NULL,
                native_id         TEXT NOT NULL,
                client_surface    TEXT NOT NULL,
                parent_uid        TEXT,
                is_subagent       INTEGER NOT NULL DEFAULT 0,
                title             TEXT NOT NULL DEFAULT '',
                preview           TEXT NOT NULL DEFAULT '',
                workspace_path    TEXT NOT NULL DEFAULT '',
                git_branch        TEXT NOT NULL DEFAULT '',
                model             TEXT NOT NULL DEFAULT '',
                agent_name        TEXT NOT NULL DEFAULT '',
                is_archived       INTEGER NOT NULL DEFAULT 0,
                archived_at_ms    INTEGER,
                is_pinned         INTEGER NOT NULL DEFAULT 0,
                tags_json         TEXT NOT NULL DEFAULT '[]',
                created_at_ms     INTEGER NOT NULL,
                updated_at_ms     INTEGER NOT NULL,
                turn_count        INTEGER NOT NULL DEFAULT 0,
                locator_json      TEXT NOT NULL,
                watermark         TEXT NOT NULL,
                capabilities_json TEXT NOT NULL DEFAULT '[]'
            );

            CREATE INDEX IF NOT EXISTS idx_sessions_provider_updated
                ON sessions(provider_id, updated_at_ms DESC);
            CREATE INDEX IF NOT EXISTS idx_sessions_archived_updated
                ON sessions(is_archived, updated_at_ms DESC);
            CREATE INDEX IF NOT EXISTS idx_sessions_updated
                ON sessions(updated_at_ms DESC);

            CREATE TABLE IF NOT EXISTS chunks (
                id               INTEGER PRIMARY KEY AUTOINCREMENT,
                session_uid      TEXT NOT NULL REFERENCES sessions(uid) ON DELETE CASCADE,
                turn_start       INTEGER NOT NULL,
                turn_end         INTEGER NOT NULL,
                role_summary     TEXT NOT NULL,
                raw_excerpt      TEXT NOT NULL,
                files_json       TEXT NOT NULL DEFAULT '[]',
                timestamp_ms     INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_chunks_session_turn
                ON chunks(session_uid, turn_start);

            CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
                title_tokens,
                workspace_tokens,
                user_tokens,
                assistant_tokens,
                tools_tokens,
                content='',
                contentless_delete=1,
                tokenize='unicode61 remove_diacritics 2',
                prefix='2 3'
            );

            CREATE TABLE IF NOT EXISTS sync_cursors (
                provider_id   TEXT PRIMARY KEY,
                cursor_value  TEXT NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );
            "#,
        )?;
        Ok(())
    }

    pub fn get_sync_cursor(&self, provider_id: &str) -> Result<Option<SyncCursor>> {
        let mut stmt = self.conn.prepare(
            "SELECT cursor_value, updated_at_ms FROM sync_cursors WHERE provider_id = ?1",
        )?;
        let mut rows = stmt.query(params![provider_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(SyncCursor {
                value: row.get(0)?,
                updated_at_ms: row.get(1)?,
            }))
        } else {
            Ok(None)
        }
    }

    pub fn set_sync_cursor(&self, provider_id: &str, cursor: &SyncCursor) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_cursors(provider_id, cursor_value, updated_at_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(provider_id) DO UPDATE SET
                cursor_value = excluded.cursor_value,
                updated_at_ms = excluded.updated_at_ms",
            params![provider_id, cursor.value, cursor.updated_at_ms],
        )?;
        Ok(())
    }

    pub fn clear_sync_cursor(&self, provider_id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM sync_cursors WHERE provider_id = ?1",
            params![provider_id],
        )?;
        Ok(())
    }

    pub fn existing_watermarks(&self, provider_id: &str) -> Result<HashMap<String, String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT uid, watermark FROM sessions WHERE provider_id = ?1")?;
        let mut map = HashMap::new();
        let rows = stmt.query_map(params![provider_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for r in rows {
            let (uid, wm) = r?;
            map.insert(uid, wm);
        }
        Ok(map)
    }

    /// Upsert a batch of sessions and their rebuilt chunks inside a single transaction.
    pub fn upsert_batch(&mut self, batch: &[(SessionMeta, Vec<BuiltChunk>)]) -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut upsert_sess = tx.prepare(
                r#"
                INSERT INTO sessions (
                    uid, provider_id, native_id, client_surface, parent_uid, is_subagent,
                    title, preview, workspace_path, git_branch, model, agent_name,
                    is_archived, archived_at_ms, is_pinned, tags_json,
                    created_at_ms, updated_at_ms, turn_count, locator_json, watermark, capabilities_json
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11, ?12,
                    ?13, ?14, ?15, ?16,
                    ?17, ?18, ?19, ?20, ?21, ?22
                )
                ON CONFLICT(uid) DO UPDATE SET
                    client_surface = excluded.client_surface,
                    parent_uid = excluded.parent_uid,
                    is_subagent = excluded.is_subagent,
                    title = excluded.title,
                    preview = excluded.preview,
                    workspace_path = excluded.workspace_path,
                    git_branch = excluded.git_branch,
                    model = excluded.model,
                    agent_name = excluded.agent_name,
                    is_archived = excluded.is_archived,
                    archived_at_ms = excluded.archived_at_ms,
                    is_pinned = excluded.is_pinned,
                    tags_json = excluded.tags_json,
                    created_at_ms = excluded.created_at_ms,
                    updated_at_ms = excluded.updated_at_ms,
                    turn_count = excluded.turn_count,
                    locator_json = excluded.locator_json,
                    watermark = excluded.watermark,
                    capabilities_json = excluded.capabilities_json
                "#,
            )?;
            let mut del_fts = tx.prepare(
                "DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE session_uid = ?1)",
            )?;
            let mut del_chunks = tx.prepare("DELETE FROM chunks WHERE session_uid = ?1")?;
            let mut ins_chunk = tx.prepare(
                r#"
                INSERT INTO chunks (
                    session_uid, turn_start, turn_end, role_summary, raw_excerpt, files_json, timestamp_ms
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                "#,
            )?;
            let mut ins_fts = tx.prepare(
                r#"
                INSERT INTO chunks_fts (
                    rowid, title_tokens, workspace_tokens, user_tokens, assistant_tokens, tools_tokens
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                "#,
            )?;

            for (meta, chunks) in batch {
                let tags_json = serde_json::to_string(&meta.tags)?;
                let locator_json = serde_json::to_string(&meta.locator)?;
                let caps_json = serde_json::to_string(&meta.capabilities)?;

                upsert_sess.execute(params![
                    meta.uid,
                    meta.provider_id,
                    meta.native_id,
                    meta.client_surface.as_str(),
                    meta.parent_uid,
                    meta.is_subagent as i32,
                    meta.title,
                    meta.preview,
                    meta.workspace_path,
                    meta.git_branch,
                    meta.model,
                    meta.agent_name,
                    meta.is_archived as i32,
                    meta.archived_at_ms,
                    meta.is_pinned as i32,
                    tags_json,
                    meta.created_at_ms,
                    meta.updated_at_ms,
                    meta.message_count,
                    locator_json,
                    meta.watermark,
                    caps_json,
                ])?;

                del_fts.execute(params![meta.uid])?;
                del_chunks.execute(params![meta.uid])?;
                for c in chunks {
                    let files_json = serde_json::to_string(&c.files)?;
                    ins_chunk.execute(params![
                        meta.uid,
                        c.turn_start,
                        c.turn_end,
                        c.role_summary,
                        c.raw_excerpt,
                        files_json,
                        c.timestamp_ms,
                    ])?;
                    let rowid = tx.last_insert_rowid();
                    ins_fts.execute(params![
                        rowid,
                        c.title_tokens,
                        c.workspace_tokens,
                        c.user_tokens,
                        c.assistant_tokens,
                        c.tools_tokens,
                    ])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_sessions(&mut self, uids: &[String]) -> Result<()> {
        if uids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut del_fts = tx.prepare(
                "DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE session_uid = ?1)",
            )?;
            let mut stmt = tx.prepare("DELETE FROM sessions WHERE uid = ?1")?;
            for uid in uids {
                del_fts.execute(params![uid])?;
                stmt.execute(params![uid])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_session(&self, uid: &str) -> Result<Option<StoredSession>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT uid, provider_id, native_id, client_surface, parent_uid, is_subagent,
                   title, preview, workspace_path, git_branch, model, agent_name,
                   is_archived, archived_at_ms, is_pinned, tags_json,
                   created_at_ms, updated_at_ms, turn_count, locator_json, watermark, capabilities_json
            FROM sessions WHERE uid = ?1
            "#,
        )?;
        let mut rows = stmt.query(params![uid])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row_to_session(row, 0)?))
        } else {
            // Allow prefix matching for convenient CLI usage (e.g. `codex:00000001`)
            let mut stmt2 = self.conn.prepare(
                r#"
                SELECT uid, provider_id, native_id, client_surface, parent_uid, is_subagent,
                       title, preview, workspace_path, git_branch, model, agent_name,
                       is_archived, archived_at_ms, is_pinned, tags_json,
                       created_at_ms, updated_at_ms, turn_count, locator_json, watermark, capabilities_json
                FROM sessions WHERE uid LIKE ?1 OR native_id LIKE ?1
                ORDER BY updated_at_ms DESC LIMIT 1
                "#,
            )?;
            let mut rows2 = stmt2.query(params![format!("{}%", uid)])?;
            if let Some(row) = rows2.next()? {
                Ok(Some(row_to_session(row, 0)?))
            } else {
                Ok(None)
            }
        }
    }

    pub fn get_chunks(&self, session_uid: &str, limit: usize) -> Result<Vec<StoredChunk>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, session_uid, turn_start, turn_end, role_summary, raw_excerpt, files_json, timestamp_ms
            FROM chunks
            WHERE session_uid = ?1
            ORDER BY turn_start ASC
            LIMIT ?2
            "#,
        )?;
        let rows = stmt.query_map(params![session_uid, limit as i64], |r| {
            let files_json: String = r.get(6)?;
            let files: Vec<String> = serde_json::from_str(&files_json).unwrap_or_default();
            Ok(StoredChunk {
                id: r.get(0)?,
                session_uid: r.get(1)?,
                turn_start: r.get(2)?,
                turn_end: r.get(3)?,
                role_summary: r.get(4)?,
                raw_excerpt: r.get(5)?,
                files,
                timestamp_ms: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Hybrid local search: DSL filters + FTS5 BM25 (AND -> OR) + SQL fuzzy LIKE fallback + recency boost.
    pub fn search(&self, req: &SearchRequest) -> Result<Vec<SearchHit>> {
        let dsl = parse_query_dsl(&req.query);

        let mut providers = req.providers.clone();
        providers.extend(dsl.providers);
        let mut surfaces = req.surfaces.clone();
        surfaces.extend(dsl.surfaces);

        let archived = match req.archived {
            Some(true) => ArchivedFilter::OnlyArchived,
            Some(false) => ArchivedFilter::OnlyActive,
            None => dsl.archived,
        };
        let exclude_subagents = req.exclude_subagents || dsl.exclude_subagents;
        let workspace_contains = req.workspace_contains.clone().or(dsl.workspace_contains);
        let after_ms = req.after_ms.or(dsl.after_ms);
        let limit = req.limit.clamp(1, 100);

        if dsl.text.trim().is_empty() {
            return self.list_recent(
                &providers,
                &surfaces,
                archived,
                exclude_subagents,
                workspace_contains.as_deref(),
                after_ms,
                limit,
            );
        }

        // 1. Strict FTS5 AND query
        let mut hits = if let Some(fts_q) = build_fts_query(&dsl.text, true) {
            self.fts_search(
                &fts_q,
                &providers,
                &surfaces,
                archived,
                exclude_subagents,
                workspace_contains.as_deref(),
                after_ms,
                limit,
            )?
        } else {
            Vec::new()
        };

        // 2. If few results, relax to FTS5 OR query
        if hits.len() < limit {
            if let Some(fts_or) = build_fts_query(&dsl.text, false) {
                let extra = self.fts_search(
                    &fts_or,
                    &providers,
                    &surfaces,
                    archived,
                    exclude_subagents,
                    workspace_contains.as_deref(),
                    after_ms,
                    limit,
                )?;
                merge_unique_hits(&mut hits, extra, 0.65, limit);
            }
        }

        // 3. Substring / fuzzy LIKE fallback (great for partial filenames, CJK substrings, symbols)
        if hits.len() < limit {
            let like_hits = self.like_search(
                &dsl.text,
                &providers,
                &surfaces,
                archived,
                exclude_subagents,
                workspace_contains.as_deref(),
                after_ms,
                limit,
            )?;
            merge_unique_hits(&mut hits, like_hits, 0.45, limit);
        }

        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.session.is_archived.cmp(&b.session.is_archived))
                .then_with(|| b.session.updated_at_ms.cmp(&a.session.updated_at_ms))
        });
        hits.truncate(limit);
        Ok(hits)
    }

    #[allow(clippy::too_many_arguments)]
    fn list_recent(
        &self,
        providers: &[String],
        surfaces: &[String],
        archived: ArchivedFilter,
        exclude_subagents: bool,
        workspace_contains: Option<&str>,
        after_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let mut sql = String::from(
            r#"
            SELECT s.uid, s.provider_id, s.native_id, s.client_surface, s.parent_uid, s.is_subagent,
                   s.title, s.preview, s.workspace_path, s.git_branch, s.model, s.agent_name,
                   s.is_archived, s.archived_at_ms, s.is_pinned, s.tags_json,
                   s.created_at_ms, s.updated_at_ms, s.turn_count, s.locator_json, s.watermark, s.capabilities_json
            FROM sessions s
            WHERE 1=1
            "#,
        );
        let mut args: Vec<SqlValue> = Vec::new();
        append_filters(
            &mut sql,
            &mut args,
            providers,
            surfaces,
            archived,
            exclude_subagents,
            workspace_contains,
            after_ms,
        );
        sql.push_str(" ORDER BY s.is_archived ASC, s.updated_at_ms DESC LIMIT ?");
        args.push(SqlValue::Integer(limit as i64));

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), |r| row_to_session(r, 0))?;
        let mut hits = Vec::new();
        for (idx, r) in rows.enumerate() {
            let sess = r?;
            let snippet = if !sess.preview.is_empty() {
                truncate_chars(&sess.preview, 220)
            } else {
                truncate_chars(&sess.title, 220)
            };
            hits.push(SearchHit {
                session: sess,
                matched_turn_start: 0,
                matched_turn_end: 0,
                snippet,
                score: 1.0 / (1.0 + idx as f64 * 0.05),
            });
        }
        Ok(hits)
    }

    #[allow(clippy::too_many_arguments)]
    fn fts_search(
        &self,
        fts_query: &str,
        providers: &[String],
        surfaces: &[String],
        archived: ArchivedFilter,
        exclude_subagents: bool,
        workspace_contains: Option<&str>,
        after_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let mut sql = String::from(
            r#"
            SELECT s.uid, s.provider_id, s.native_id, s.client_surface, s.parent_uid, s.is_subagent,
                   s.title, s.preview, s.workspace_path, s.git_branch, s.model, s.agent_name,
                   s.is_archived, s.archived_at_ms, s.is_pinned, s.tags_json,
                   s.created_at_ms, s.updated_at_ms, s.turn_count, s.locator_json, s.watermark, s.capabilities_json,
                   c.turn_start, c.turn_end, c.raw_excerpt,
                   bm25(chunks_fts, 5.0, 2.0, 3.0, 1.8, 0.8) AS rank
            FROM chunks_fts
            JOIN chunks c ON c.id = chunks_fts.rowid
            JOIN sessions s ON s.uid = c.session_uid
            WHERE chunks_fts MATCH ?
            "#,
        );
        let mut args: Vec<SqlValue> = vec![SqlValue::Text(fts_query.to_string())];
        append_filters(
            &mut sql,
            &mut args,
            providers,
            surfaces,
            archived,
            exclude_subagents,
            workspace_contains,
            after_ms,
        );
        sql.push_str(" ORDER BY rank ASC LIMIT ?");
        args.push(SqlValue::Integer((limit * 8) as i64));

        let mut stmt = self.conn.prepare(&sql)?;
        let now_ms = Utc::now().timestamp_millis();
        let rows = stmt.query_map(params_from_iter(args), |r| {
            let sess = row_to_session(r, 0)?;
            let turn_start: u32 = r.get(22)?;
            let turn_end: u32 = r.get(23)?;
            let excerpt: String = r.get(24)?;
            let rank: f64 = r.get(25)?;
            Ok((sess, turn_start, turn_end, excerpt, rank))
        })?;

        let mut best_by_session: HashMap<String, SearchHit> = HashMap::new();
        for row in rows {
            let (sess, turn_start, turn_end, excerpt, rank) = row?;
            // SQLite FTS5 bm25 returns negative values (more negative = better match).
            let lexical_score = (-rank).max(0.01);
            let age_days = ((now_ms - sess.updated_at_ms).max(0) as f64) / 86_400_000.0;
            let recency_boost = 1.0 + 0.25 / (1.0 + age_days / 14.0);
            let archive_factor = if sess.is_archived { 0.65 } else { 1.25 };
            let subagent_penalty = if sess.is_subagent { 0.85 } else { 1.0 };
            let final_score = lexical_score * recency_boost * archive_factor * subagent_penalty;

            let replace = best_by_session
                .get(&sess.uid)
                .map(|existing| final_score > existing.score)
                .unwrap_or(true);
            if replace {
                let uid = sess.uid.clone();
                best_by_session.insert(
                    uid,
                    SearchHit {
                        session: sess,
                        matched_turn_start: turn_start,
                        matched_turn_end: turn_end,
                        snippet: truncate_chars(&excerpt, 320),
                        score: final_score,
                    },
                );
            }
        }

        let mut hits: Vec<SearchHit> = best_by_session.into_values().collect();
        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.session.is_archived.cmp(&b.session.is_archived))
                .then_with(|| b.session.updated_at_ms.cmp(&a.session.updated_at_ms))
        });
        hits.truncate(limit);
        Ok(hits)
    }

    #[allow(clippy::too_many_arguments)]
    fn like_search(
        &self,
        text: &str,
        providers: &[String],
        surfaces: &[String],
        archived: ArchivedFilter,
        exclude_subagents: bool,
        workspace_contains: Option<&str>,
        after_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let pattern = format!("%{}%", text.trim());
        let mut sql = String::from(
            r#"
            SELECT s.uid, s.provider_id, s.native_id, s.client_surface, s.parent_uid, s.is_subagent,
                   s.title, s.preview, s.workspace_path, s.git_branch, s.model, s.agent_name,
                   s.is_archived, s.archived_at_ms, s.is_pinned, s.tags_json,
                   s.created_at_ms, s.updated_at_ms, s.turn_count, s.locator_json, s.watermark, s.capabilities_json,
                   c.turn_start, c.turn_end, c.raw_excerpt
            FROM chunks c
            JOIN sessions s ON s.uid = c.session_uid
            WHERE (s.title LIKE ? OR s.workspace_path LIKE ? OR c.raw_excerpt LIKE ?)
            "#,
        );
        let mut args: Vec<SqlValue> = vec![
            SqlValue::Text(pattern.clone()),
            SqlValue::Text(pattern.clone()),
            SqlValue::Text(pattern),
        ];
        append_filters(
            &mut sql,
            &mut args,
            providers,
            surfaces,
            archived,
            exclude_subagents,
            workspace_contains,
            after_ms,
        );
        sql.push_str(" ORDER BY s.is_archived ASC, s.updated_at_ms DESC LIMIT ?");
        args.push(SqlValue::Integer((limit * 3) as i64));

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), |r| {
            let sess = row_to_session(r, 0)?;
            let turn_start: u32 = r.get(22)?;
            let turn_end: u32 = r.get(23)?;
            let excerpt: String = r.get(24)?;
            Ok((sess, turn_start, turn_end, excerpt))
        })?;

        let mut seen = HashMap::new();
        for (idx, row) in rows.enumerate() {
            let (sess, turn_start, turn_end, excerpt) = row?;
            let uid = sess.uid.clone();
            let archive_factor = if sess.is_archived { 0.65 } else { 1.25 };
            seen.entry(uid).or_insert_with(|| SearchHit {
                session: sess,
                matched_turn_start: turn_start,
                matched_turn_end: turn_end,
                snippet: truncate_chars(&excerpt, 320),
                score: archive_factor / (1.0 + idx as f64 * 0.1),
            });
        }
        Ok(seen.into_values().collect())
    }

    pub fn stats(&self) -> Result<IndexStats> {
        let total_chunks = self
            .conn
            .query_row("SELECT count(*) FROM chunks", [], |r| r.get::<_, i64>(0))?
            as usize;
        let mut stats = IndexStats {
            total_chunks,
            ..Default::default()
        };

        let mut stmt = self.conn.prepare(
            r#"
            SELECT provider_id,
                   count(*),
                   sum(CASE WHEN is_archived = 1 THEN 1 ELSE 0 END),
                   sum(CASE WHEN is_archived = 0 THEN 1 ELSE 0 END),
                   sum(CASE WHEN client_surface IN ('cli', 'exec', 'tui') THEN 1 ELSE 0 END),
                   sum(CASE WHEN is_subagent = 1 THEN 1 ELSE 0 END)
            FROM sessions
            GROUP BY provider_id
            "#,
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)? as usize,
                r.get::<_, i64>(2)? as usize,
                r.get::<_, i64>(3)? as usize,
                r.get::<_, i64>(4)? as usize,
                r.get::<_, i64>(5)? as usize,
            ))
        })?;
        for r in rows {
            let (pid, total, archived, active, cli, subagents) = r?;
            stats.total_sessions += total;
            stats.archived_sessions += archived;
            stats.active_sessions += active;
            stats.subagent_sessions += subagents;
            stats.by_provider.insert(
                pid,
                ProviderCounts {
                    total,
                    active,
                    archived,
                    cli,
                    subagents,
                },
            );
        }
        Ok(stats)
    }
}

#[allow(clippy::too_many_arguments)]
fn append_filters(
    sql: &mut String,
    args: &mut Vec<SqlValue>,
    providers: &[String],
    surfaces: &[String],
    archived: ArchivedFilter,
    exclude_subagents: bool,
    workspace_contains: Option<&str>,
    after_ms: Option<i64>,
) {
    if !providers.is_empty() {
        let placeholders = vec!["?"; providers.len()].join(",");
        sql.push_str(&format!(" AND s.provider_id IN ({})", placeholders));
        for p in providers {
            args.push(SqlValue::Text(p.to_ascii_lowercase()));
        }
    }
    if !surfaces.is_empty() {
        let placeholders = vec!["?"; surfaces.len()].join(",");
        sql.push_str(&format!(" AND s.client_surface IN ({})", placeholders));
        for s in surfaces {
            args.push(SqlValue::Text(s.to_ascii_lowercase()));
        }
    }
    match archived {
        ArchivedFilter::All => {}
        ArchivedFilter::OnlyArchived => sql.push_str(" AND s.is_archived = 1"),
        ArchivedFilter::OnlyActive => sql.push_str(" AND s.is_archived = 0"),
    }
    if exclude_subagents {
        sql.push_str(" AND s.is_subagent = 0");
    }
    if let Some(ws) = workspace_contains {
        if !ws.trim().is_empty() {
            sql.push_str(" AND s.workspace_path LIKE ?");
            args.push(SqlValue::Text(format!("%{}%", ws.trim())));
        }
    }
    if let Some(ts) = after_ms {
        sql.push_str(" AND s.updated_at_ms >= ?");
        args.push(SqlValue::Integer(ts));
    }
}

fn merge_unique_hits(
    target: &mut Vec<SearchHit>,
    extra: Vec<SearchHit>,
    score_scale: f64,
    limit: usize,
) {
    let mut existing: HashMap<String, usize> = target
        .iter()
        .enumerate()
        .map(|(i, h)| (h.session.uid.clone(), i))
        .collect();
    for mut h in extra {
        h.score *= score_scale;
        if !existing.contains_key(&h.session.uid) {
            existing.insert(h.session.uid.clone(), target.len());
            target.push(h);
            if target.len() >= limit * 2 {
                break;
            }
        }
    }
}

fn row_to_session(r: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<StoredSession> {
    let surface_str: String = r.get(offset + 3)?;
    let tags_json: String = r.get(offset + 15)?;
    let locator_json: String = r.get(offset + 19)?;
    let caps_json: String = r.get(offset + 21)?;

    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    let locator: SessionLocator =
        serde_json::from_str(&locator_json).unwrap_or_else(|_| SessionLocator {
            kind: "unknown".to_string(),
            primary_path: String::new(),
            secondary_path: None,
            key: None,
            extra: Default::default(),
        });
    let capabilities: Vec<Capability> = serde_json::from_str(&caps_json).unwrap_or_default();

    Ok(StoredSession {
        uid: r.get(offset)?,
        provider_id: r.get(offset + 1)?,
        native_id: r.get(offset + 2)?,
        client_surface: ClientSurface::from_str_lossy(&surface_str),
        parent_uid: r.get(offset + 4)?,
        is_subagent: r.get::<_, i32>(offset + 5)? != 0,
        title: r.get(offset + 6)?,
        preview: r.get(offset + 7)?,
        workspace_path: r.get(offset + 8)?,
        git_branch: r.get(offset + 9)?,
        model: r.get(offset + 10)?,
        agent_name: r.get(offset + 11)?,
        is_archived: r.get::<_, i32>(offset + 12)? != 0,
        archived_at_ms: r.get(offset + 13)?,
        is_pinned: r.get::<_, i32>(offset + 14)? != 0,
        tags,
        created_at_ms: r.get(offset + 16)?,
        updated_at_ms: r.get(offset + 17)?,
        turn_count: r.get(offset + 18)?,
        locator,
        watermark: r.get(offset + 20)?,
        capabilities,
    })
}
