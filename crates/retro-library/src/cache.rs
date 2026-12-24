//! SQLite metadata cache: every indexed track per source, with fetch
//! timestamps. It is what makes search instant and browsing work offline.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{io_err, Result};
use crate::track::{FormatFilter, Track, TrackFormat};

const SCHEMA_VERSION: i64 = 1;

/// What the cache knows about one source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceState {
    pub track_count: u64,
    /// Unix seconds of the last successful refresh.
    pub fetched_at: Option<u64>,
    /// Why the most recent refresh failed, if it did.
    pub last_error: Option<String>,
}

pub struct MetadataCache {
    conn: Mutex<Connection>,
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

const TRACK_COLUMNS: &str = "id, source_id, title, collection, author, format, file_name, \
                             download_url, size, archive_member, is_archive, local_path";

fn row_to_track(row: &rusqlite::Row<'_>) -> rusqlite::Result<Track> {
    Ok(Track {
        id: row.get(0)?,
        source_id: row.get(1)?,
        title: row.get(2)?,
        collection: row.get(3)?,
        author: row.get(4)?,
        format: TrackFormat::from_db(&row.get::<_, String>(5)?),
        file_name: row.get(6)?,
        download_url: row.get(7)?,
        size: row.get::<_, Option<i64>>(8)?.map(|s| s as u64),
        archive_member: row.get(9)?,
        is_archive: row.get(10)?,
        local_path: row.get::<_, Option<String>>(11)?.map(PathBuf::from),
    })
}

fn insert_track(tx: &rusqlite::Transaction<'_>, track: &Track) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO tracks (id, source_id, title, collection, author, format, \
         file_name, download_url, size, archive_member, is_archive, local_path, search_text) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            track.id,
            track.source_id,
            track.title,
            track.collection,
            track.author,
            track.format.as_db(),
            track.file_name,
            track.download_url,
            track.size.map(|s| s as i64),
            track.archive_member,
            track.is_archive,
            track.local_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            track.search_text(),
        ],
    )?;
    Ok(())
}

/// Escape `%`, `_` and `\` for a `LIKE ... ESCAPE '\'` pattern.
fn like_pattern(term: &str) -> String {
    let mut out = String::with_capacity(term.len() + 2);
    out.push('%');
    for c in term.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

impl MetadataCache {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            // It is only a cache: rebuild rather than migrate.
            conn.execute_batch("DROP TABLE IF EXISTS tracks; DROP TABLE IF EXISTS sources;")?;
        }
        conn.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS tracks (
                 source_id      TEXT NOT NULL,
                 id             TEXT NOT NULL,
                 title          TEXT NOT NULL,
                 collection     TEXT NOT NULL,
                 author         TEXT NOT NULL,
                 format         TEXT NOT NULL,
                 file_name      TEXT NOT NULL,
                 download_url   TEXT NOT NULL,
                 size           INTEGER,
                 archive_member TEXT,
                 is_archive     INTEGER NOT NULL,
                 local_path     TEXT,
                 search_text    TEXT NOT NULL,
                 PRIMARY KEY (source_id, id)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS sources (
                 source_id  TEXT PRIMARY KEY,
                 fetched_at INTEGER,
                 last_error TEXT
             );
             PRAGMA user_version = {SCHEMA_VERSION};"
        ))?;
        Ok(MetadataCache { conn: Mutex::new(conn) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Replace everything indexed for `source_id` with `tracks` and stamp
    /// the source as freshly fetched.
    ///
    /// Archives that were expanded earlier stay expanded: when `tracks`
    /// lists an archive whose members are already cached (ids starting with
    /// `"<archive id>/"`), the members are kept in its place.
    pub fn replace_source(&self, source_id: &str, tracks: &[Track]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let mut kept: Vec<Track> = Vec::new();
        let mut expanded: std::collections::HashSet<&str> = std::collections::HashSet::new();
        {
            let mut members = tx.prepare(&format!(
                "SELECT {TRACK_COLUMNS} FROM tracks \
                 WHERE source_id = ?1 AND id >= ?2 AND id < ?3 AND is_archive = 0"
            ))?;
            for archive in tracks.iter().filter(|t| t.is_archive) {
                // Ids in ["<id>/", "<id>0") are exactly those prefixed "<id>/".
                let low = format!("{}/", archive.id);
                let high = format!("{}0", archive.id);
                let rows = members.query_map(params![source_id, low, high], row_to_track)?;
                for row in rows {
                    kept.push(row?);
                    expanded.insert(archive.id.as_str());
                }
            }
        }
        tx.execute("DELETE FROM tracks WHERE source_id = ?1", params![source_id])?;
        for track in tracks {
            if !expanded.contains(track.id.as_str()) {
                insert_track(&tx, track)?;
            }
        }
        for track in &kept {
            insert_track(&tx, track)?;
        }
        tx.execute(
            "INSERT INTO sources (source_id, fetched_at, last_error) VALUES (?1, ?2, NULL) \
             ON CONFLICT(source_id) DO UPDATE SET fetched_at = ?2, last_error = NULL",
            params![source_id, unix_now() as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Add or update tracks without removing anything (remote search results).
    pub fn upsert(&self, tracks: &[Track]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        for track in tracks {
            insert_track(&tx, track)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Swap an archive entry for its member tracks.
    pub fn replace_archive(&self, archive: &Track, members: &[Track]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM tracks WHERE source_id = ?1 AND id = ?2",
            params![archive.source_id, archive.id],
        )?;
        for member in members {
            insert_track(&tx, member)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Remember that refreshing `source_id` failed (cached tracks are kept).
    pub fn record_error(&self, source_id: &str, message: &str) -> Result<()> {
        self.lock().execute(
            "INSERT INTO sources (source_id, fetched_at, last_error) VALUES (?1, NULL, ?2) \
             ON CONFLICT(source_id) DO UPDATE SET last_error = ?2",
            params![source_id, message],
        )?;
        Ok(())
    }

    pub fn source_state(&self, source_id: &str) -> Result<SourceState> {
        let conn = self.lock();
        let track_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tracks WHERE source_id = ?1",
            params![source_id],
            |r| r.get(0),
        )?;
        let row: Option<(Option<i64>, Option<String>)> = conn
            .query_row(
                "SELECT fetched_at, last_error FROM sources WHERE source_id = ?1",
                params![source_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (fetched_at, last_error) = row.unwrap_or((None, None));
        Ok(SourceState {
            track_count: track_count as u64,
            fetched_at: fetched_at.map(|t| t as u64),
            last_error,
        })
    }

    /// All cached tracks of one source, ordered for display.
    pub fn tracks(&self, source_id: &str) -> Result<Vec<Track>> {
        self.search(Some(&[source_id.to_string()]), "", FormatFilter::All, usize::MAX)
    }

    /// Substring search over title, collection, author and file name. Every
    /// whitespace-separated term must match. `sources: None` searches all.
    pub fn search(
        &self,
        sources: Option<&[String]>,
        query: &str,
        filter: FormatFilter,
        limit: usize,
    ) -> Result<Vec<Track>> {
        let mut sql = format!("SELECT {TRACK_COLUMNS} FROM tracks WHERE 1=1");
        let mut args: Vec<String> = Vec::new();
        if let Some(sources) = sources {
            if sources.is_empty() {
                return Ok(Vec::new());
            }
            let marks: Vec<String> = sources
                .iter()
                .map(|s| {
                    args.push(s.clone());
                    format!("?{}", args.len())
                })
                .collect();
            sql.push_str(&format!(" AND source_id IN ({})", marks.join(", ")));
        }
        match filter {
            FormatFilter::All => {}
            FormatFilter::Mid => sql.push_str(" AND format = 'mid'"),
            FormatFilter::Tracker => sql.push_str(" AND format <> 'mid'"),
            FormatFilter::Local => sql.push_str(" AND local_path IS NOT NULL"),
        }
        for term in query.to_lowercase().split_whitespace() {
            args.push(like_pattern(term));
            sql.push_str(&format!(" AND search_text LIKE ?{} ESCAPE '\\'", args.len()));
        }
        sql.push_str(
            " ORDER BY collection COLLATE NOCASE, title COLLATE NOCASE, source_id, id LIMIT ",
        );
        sql.push_str(&(limit.min(i64::MAX as usize) as i64).to_string());

        let conn = self.lock();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), row_to_track)?;
        let mut tracks = Vec::new();
        for row in rows {
            tracks.push(row?);
        }
        Ok(tracks)
    }

    /// Forget a source entirely (it was removed from the config).
    pub fn remove_source(&self, source_id: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute("DELETE FROM tracks WHERE source_id = ?1", params![source_id])?;
        conn.execute("DELETE FROM sources WHERE source_id = ?1", params![source_id])?;
        Ok(())
    }

    /// Source ids that have any cached state.
    pub fn known_sources(&self) -> Result<Vec<String>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT source_id FROM sources UNION SELECT DISTINCT source_id FROM tracks ORDER BY 1",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row?);
        }
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(source: &str, id: &str, title: &str, file: &str) -> Track {
        let mut t = Track::remote(source, id, title, file, format!("http://x/{file}"));
        t.collection = "Game".into();
        t
    }

    #[test]
    fn replace_search_and_filters() {
        let cache = MetadataCache::in_memory().unwrap();
        let mut local = track("local", "a/b.xm", "Local Tune", "b.xm");
        local.local_path = Some(PathBuf::from("/music/a/b.xm"));
        cache
            .replace_source(
                "vg",
                &[
                    track("vg", "1", "Main Theme", "1942.mid"),
                    track("vg", "2", "Commando 100% Remix", "commando.mid"),
                ],
            )
            .unwrap();
        cache.replace_source("ma", &[track("ma", "9", "c64_tune", "c64_tune.mod")]).unwrap();
        cache.replace_source("local", &[local]).unwrap();

        let all = cache.search(None, "", FormatFilter::All, 100).unwrap();
        assert_eq!(all.len(), 4);
        let mids = cache.search(None, "", FormatFilter::Mid, 100).unwrap();
        assert!(mids.len() == 2 && mids.iter().all(|t| t.format == TrackFormat::Mid));
        let trackers = cache.search(None, "", FormatFilter::Tracker, 100).unwrap();
        assert_eq!(trackers.len(), 2);
        let locals = cache.search(None, "", FormatFilter::Local, 100).unwrap();
        assert_eq!(locals.len(), 1);
        assert_eq!(locals[0].local_path, Some(PathBuf::from("/music/a/b.xm")));

        // Case-insensitive, all terms must match, LIKE wildcards are literal.
        assert_eq!(cache.search(None, "MAIN theme", FormatFilter::All, 100).unwrap().len(), 1);
        assert_eq!(cache.search(None, "theme commando", FormatFilter::All, 100).unwrap().len(), 0);
        assert_eq!(cache.search(None, "100%", FormatFilter::All, 100).unwrap().len(), 1);
        assert_eq!(cache.search(None, "c64_", FormatFilter::All, 100).unwrap().len(), 1);
        assert_eq!(cache.search(None, "c_4", FormatFilter::All, 100).unwrap().len(), 0);
        assert_eq!(cache.search(None, "game", FormatFilter::All, 2).unwrap().len(), 2);
        let only_vg = cache.search(Some(&["vg".into()]), "", FormatFilter::All, 100).unwrap();
        assert_eq!(only_vg.len(), 2);
        assert!(cache.search(Some(&[]), "", FormatFilter::All, 100).unwrap().is_empty());

        // Replacing drops what is no longer listed; round trip is lossless.
        let replacement = track("vg", "3", "New", "new.mid");
        cache.replace_source("vg", std::slice::from_ref(&replacement)).unwrap();
        assert_eq!(cache.tracks("vg").unwrap(), vec![replacement]);
    }

    #[test]
    fn source_state_tracks_success_and_failure() {
        let cache = MetadataCache::in_memory().unwrap();
        assert_eq!(cache.source_state("vg").unwrap(), SourceState::default());
        cache.record_error("vg", "offline").unwrap();
        let state = cache.source_state("vg").unwrap();
        assert_eq!((state.fetched_at, state.last_error.as_deref()), (None, Some("offline")));

        cache.replace_source("vg", &[track("vg", "1", "A", "a.mid")]).unwrap();
        let state = cache.source_state("vg").unwrap();
        assert_eq!(state.track_count, 1);
        assert!(state.fetched_at.unwrap() > 1_700_000_000);
        assert_eq!(state.last_error, None);

        // A later failure keeps the tracks and the timestamp.
        cache.record_error("vg", "timeout").unwrap();
        let state = cache.source_state("vg").unwrap();
        assert_eq!(state.track_count, 1);
        assert!(state.fetched_at.is_some());
        assert_eq!(state.last_error.as_deref(), Some("timeout"));

        cache.remove_source("vg").unwrap();
        assert_eq!(cache.source_state("vg").unwrap(), SourceState::default());
    }

    #[test]
    fn expanded_archives_survive_a_refresh() {
        let cache = MetadataCache::in_memory().unwrap();
        let mut album = track("mir", "mid:14006", "Game: Game rip", "game.zip");
        album.is_archive = true;
        let mut other = track("mir", "mid:14", "Other: Game rip", "other.zip");
        other.is_archive = true;
        cache.replace_source("mir", &[album.clone(), other.clone()]).unwrap();

        let members = vec![
            track("mir", "mid:14006/a.mid", "a", "a.mid"),
            track("mir", "mid:14006/b.mid", "b", "b.mid"),
        ];
        cache.replace_archive(&album, &members).unwrap();
        let ids = |c: &MetadataCache| -> Vec<String> {
            let mut v: Vec<String> = c.tracks("mir").unwrap().into_iter().map(|t| t.id).collect();
            v.sort();
            v
        };
        assert_eq!(ids(&cache), ["mid:14", "mid:14006/a.mid", "mid:14006/b.mid"]);

        // Refresh lists both albums again: the expanded one stays expanded,
        // and "mid:14" is not confused with "mid:14006/...".
        cache.replace_source("mir", &[album, other]).unwrap();
        assert_eq!(ids(&cache), ["mid:14", "mid:14006/a.mid", "mid:14006/b.mid"]);
    }

    #[test]
    fn persists_on_disk_and_rebuilds_on_schema_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep").join("catalog.sqlite");
        {
            let cache = MetadataCache::open(&path).unwrap();
            cache.replace_source("vg", &[track("vg", "1", "A", "a.mid")]).unwrap();
        }
        {
            let cache = MetadataCache::open(&path).unwrap();
            assert_eq!(cache.tracks("vg").unwrap().len(), 1);
            assert_eq!(cache.known_sources().unwrap(), ["vg"]);
            cache.lock().execute_batch("PRAGMA user_version = 999").unwrap();
        }
        let cache = MetadataCache::open(&path).unwrap();
        assert!(cache.tracks("vg").unwrap().is_empty());
    }
}
