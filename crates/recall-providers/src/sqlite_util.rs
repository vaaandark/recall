use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::Duration;

/// Open a host IDE SQLite database strictly read-only without interfering with WAL checkpoints.
pub fn open_readonly(path: &Path) -> Result<Connection> {
    let encoded = urlencoding::encode(&path.to_string_lossy()).into_owned();
    let uri_normal = format!("file:{}?mode=ro", encoded.replace("%2F", "/"));

    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    if let Ok(conn) = Connection::open_with_flags(&uri_normal, flags) {
        let _ = conn.busy_timeout(Duration::from_millis(1500));
        let _ = conn.pragma_update(None, "query_only", "ON");
        // Probe sqlite_master to make sure WAL/shm isn't blocking read
        if conn
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            })
            .is_ok()
        {
            return Ok(conn);
        }
    }

    // Fallback to immutable=1 when host process holds restrictive file locks or no -shm write perm
    let uri_immutable = format!("file:{}?mode=ro&immutable=1", encoded.replace("%2F", "/"));
    let conn = Connection::open_with_flags(&uri_immutable, flags)
        .with_context(|| format!("open readonly sqlite {:?}", path))?;
    let _ = conn.pragma_update(None, "query_only", "ON");
    Ok(conn)
}

pub fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type IN ('table', 'view') AND name = ?1 LIMIT 1",
        [table],
        |r| r.get::<_, i32>(0),
    )
    .is_ok()
}

pub fn parse_timestamp_to_ms(raw: i64) -> i64 {
    if raw <= 0 {
        return 0;
    }
    // Seconds vs milliseconds heuristic
    if raw < 10_000_000_000 {
        raw * 1000
    } else {
        raw
    }
}

pub fn parse_rfc3339_to_ms(s: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.timestamp_millis())
        .or_else(|_| {
            // SQLite datetime format "YYYY-MM-DD HH:MM:SS" or with fractional seconds/tz
            let normalized = s.replace(' ', "T");
            chrono::DateTime::parse_from_rfc3339(&normalized).map(|dt| dt.timestamp_millis())
        })
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(
                s.split('.').next().unwrap_or(s).trim_end_matches('Z'),
                "%Y-%m-%d %H:%M:%S",
            )
            .map(|ndt| ndt.and_utc().timestamp_millis())
        })
        .unwrap_or(0)
}
