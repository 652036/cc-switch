use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};
use std::time::UNIX_EPOCH;

use super::SessionMeta;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileFingerprint {
    pub size: u64,
    pub modified_nanos: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SqliteFingerprint {
    pub main: Option<FileFingerprint>,
    pub wal: Option<FileFingerprint>,
    pub shm: Option<FileFingerprint>,
}

pub(crate) fn file_fingerprint(path: &Path) -> Option<FileFingerprint> {
    let meta = std::fs::metadata(path).ok()?;
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(FileFingerprint {
        size: meta.len(),
        modified_nanos,
    })
}

pub(crate) fn sqlite_fingerprint(db_path: &Path) -> SqliteFingerprint {
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let mut shm_os = db_path.as_os_str().to_os_string();
    shm_os.push("-shm");
    SqliteFingerprint {
        main: file_fingerprint(db_path),
        wal: file_fingerprint(Path::new(&wal_os)),
        shm: file_fingerprint(Path::new(&shm_os)),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CachedSessionEntry {
    pub fingerprint: FileFingerprint,
    pub meta: Option<SessionMeta>,
}

#[derive(Debug, Clone)]
pub(crate) struct CachedTitledSessionEntry {
    pub fingerprint: FileFingerprint,
    pub meta: Option<SessionMeta>,
    /// Fallback title computed from the session file itself (without external index overrides).
    pub fallback_title: Option<String>,
}

#[derive(Default)]
struct SessionCacheStore {
    /// Generic file-backed provider caches keyed by (provider_id -> path -> entry).
    files: HashMap<&'static str, HashMap<PathBuf, CachedSessionEntry>>,
    /// Providers whose titles can be overridden by an external index (codex, openclaw).
    titled_files: HashMap<&'static str, HashMap<PathBuf, CachedTitledSessionEntry>>,
    /// Auxiliary JSON / JSONL string-map indexes (Codex session_index.jsonl, OpenClaw sessions.json).
    file_indexes: HashMap<PathBuf, (FileFingerprint, HashMap<String, String>)>,
    /// Auxiliary SQLite string-map indexes (Codex state DB thread titles).
    sqlite_title_indexes: HashMap<PathBuf, (SqliteFingerprint, HashMap<String, String>)>,
    /// Full SQLite session snapshots (OpenCode opencode.db, Hermes state.db).
    sqlite_sessions: HashMap<PathBuf, (SqliteFingerprint, Vec<SessionMeta>)>,
}

static CACHE: LazyLock<RwLock<SessionCacheStore>> =
    LazyLock::new(|| RwLock::new(SessionCacheStore::default()));

/// Lookup a cached `Option<SessionMeta>` for `provider_id` and `path` matching `fp`.
/// Returns `Some(cached_result)` on cache hit, `None` on cache miss.
pub(crate) fn get_file_meta(
    provider_id: &'static str,
    path: &Path,
    fp: FileFingerprint,
) -> Option<Option<SessionMeta>> {
    let guard = CACHE.read().ok()?;
    let entry = guard.files.get(provider_id)?.get(path)?;
    if entry.fingerprint == fp {
        Some(entry.meta.clone())
    } else {
        None
    }
}

pub(crate) fn put_file_meta(
    provider_id: &'static str,
    path: PathBuf,
    fp: FileFingerprint,
    meta: Option<SessionMeta>,
) {
    if let Ok(mut guard) = CACHE.write() {
        guard.files.entry(provider_id).or_default().insert(
            path,
            CachedSessionEntry {
                fingerprint: fp,
                meta,
            },
        );
    }
}

pub(crate) fn prune_provider_files(provider_id: &'static str, seen_paths: &HashSet<PathBuf>) {
    if let Ok(mut guard) = CACHE.write() {
        if let Some(map) = guard.files.get_mut(provider_id) {
            map.retain(|path, _| seen_paths.contains(path));
        }
    }
}

pub(crate) fn get_titled_file_meta(
    provider_id: &'static str,
    path: &Path,
    fp: FileFingerprint,
) -> Option<(Option<SessionMeta>, Option<String>)> {
    let guard = CACHE.read().ok()?;
    let entry = guard.titled_files.get(provider_id)?.get(path)?;
    if entry.fingerprint == fp {
        Some((entry.meta.clone(), entry.fallback_title.clone()))
    } else {
        None
    }
}

pub(crate) fn put_titled_file_meta(
    provider_id: &'static str,
    path: PathBuf,
    fp: FileFingerprint,
    meta: Option<SessionMeta>,
    fallback_title: Option<String>,
) {
    if let Ok(mut guard) = CACHE.write() {
        guard.titled_files.entry(provider_id).or_default().insert(
            path,
            CachedTitledSessionEntry {
                fingerprint: fp,
                meta,
                fallback_title,
            },
        );
    }
}

pub(crate) fn prune_titled_provider_files(
    provider_id: &'static str,
    seen_paths: &HashSet<PathBuf>,
) {
    if let Ok(mut guard) = CACHE.write() {
        if let Some(map) = guard.titled_files.get_mut(provider_id) {
            map.retain(|path, _| seen_paths.contains(path));
        }
    }
}

pub(crate) fn get_file_index(path: &Path, fp: FileFingerprint) -> Option<HashMap<String, String>> {
    let guard = CACHE.read().ok()?;
    let (cached_fp, map) = guard.file_indexes.get(path)?;
    if *cached_fp == fp {
        Some(map.clone())
    } else {
        None
    }
}

pub(crate) fn put_file_index(path: PathBuf, fp: FileFingerprint, map: HashMap<String, String>) {
    if let Ok(mut guard) = CACHE.write() {
        guard.file_indexes.insert(path, (fp, map));
    }
}

pub(crate) fn get_sqlite_title_index(
    db_path: &Path,
    fp: SqliteFingerprint,
) -> Option<HashMap<String, String>> {
    let guard = CACHE.read().ok()?;
    let (cached_fp, map) = guard.sqlite_title_indexes.get(db_path)?;
    if *cached_fp == fp {
        Some(map.clone())
    } else {
        None
    }
}

pub(crate) fn put_sqlite_title_index(
    db_path: PathBuf,
    fp: SqliteFingerprint,
    map: HashMap<String, String>,
) {
    if let Ok(mut guard) = CACHE.write() {
        guard.sqlite_title_indexes.insert(db_path, (fp, map));
    }
}

pub(crate) fn get_sqlite_sessions(
    db_path: &Path,
    fp: SqliteFingerprint,
) -> Option<Vec<SessionMeta>> {
    let guard = CACHE.read().ok()?;
    let (cached_fp, sessions) = guard.sqlite_sessions.get(db_path)?;
    if *cached_fp == fp {
        Some(sessions.clone())
    } else {
        None
    }
}

pub(crate) fn put_sqlite_sessions(
    db_path: PathBuf,
    fp: SqliteFingerprint,
    sessions: Vec<SessionMeta>,
) {
    if let Ok(mut guard) = CACHE.write() {
        guard.sqlite_sessions.insert(db_path, (fp, sessions));
    }
}

pub(crate) fn invalidate_sqlite_sessions(db_path: &Path) {
    if let Ok(mut guard) = CACHE.write() {
        guard.sqlite_sessions.remove(db_path);
        if let Ok(canonical) = db_path.canonicalize() {
            guard.sqlite_sessions.remove(&canonical);
        }
    }
}

/// Immediately evict a deleted session from the cache by path (and canonical path / session_id).
pub(crate) fn evict_deleted_session(
    provider_id: &str,
    session_id: &str,
    raw_source_path: &str,
    canonical_source_path: Option<&Path>,
) {
    let raw_path = Path::new(raw_source_path);
    if let Ok(mut guard) = CACHE.write() {
        if let Some(map) = guard.files.get_mut(provider_id) {
            map.remove(raw_path);
            if let Some(canon) = canonical_source_path {
                map.remove(canon);
            }
            // Also evict any entry whose session_id or source_path matches
            // (important for OpenCode JSON where source_path is the message dir, not the session JSON file).
            map.retain(|_, entry| {
                entry.meta.as_ref().is_none_or(|m| {
                    m.session_id != session_id && m.source_path.as_deref() != Some(raw_source_path)
                })
            });
        }
        if let Some(map) = guard.titled_files.get_mut(provider_id) {
            map.remove(raw_path);
            if let Some(canon) = canonical_source_path {
                map.remove(canon);
            }
            map.retain(|_, entry| {
                entry.meta.as_ref().is_none_or(|m| {
                    m.session_id != session_id && m.source_path.as_deref() != Some(raw_source_path)
                })
            });
        }
        // If OpenClaw deleted a session, it also pruned sessions.json in the same directory
        if provider_id == "openclaw" {
            if let Some(parent) = raw_path.parent() {
                guard.file_indexes.remove(&parent.join("sessions.json"));
            }
            if let Some(parent) = canonical_source_path.and_then(|p| p.parent()) {
                guard.file_indexes.remove(&parent.join("sessions.json"));
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn clear_all() {
    if let Ok(mut guard) = CACHE.write() {
        guard.files.clear();
        guard.titled_files.clear();
        guard.file_indexes.clear();
        guard.sqlite_title_indexes.clear();
        guard.sqlite_sessions.clear();
    }
}
