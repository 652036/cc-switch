pub(crate) mod cache;
pub mod providers;
pub mod terminal;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use providers::{claude, codex, gemini, grokbuild, hermes, openclaw, opencode, pi};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMeta {
    pub provider_id: String,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_active_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_command: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMessage {
    pub role: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ts: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSessionRequest {
    pub provider_id: String,
    pub session_id: String,
    pub source_path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSessionOutcome {
    pub provider_id: String,
    pub session_id: String,
    pub source_path: String,
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn scan_sessions() -> Vec<SessionMeta> {
    let (r1, r2, r3, r4, r5, r6, r7, r8) = std::thread::scope(|s| {
        let h1 = s.spawn(codex::scan_sessions);
        let h2 = s.spawn(claude::scan_sessions);
        let h3 = s.spawn(opencode::scan_sessions);
        let h4 = s.spawn(openclaw::scan_sessions);
        let h5 = s.spawn(gemini::scan_sessions);
        let h6 = s.spawn(hermes::scan_sessions);
        let h7 = s.spawn(grokbuild::scan_sessions);
        let h8 = s.spawn(pi::scan_sessions);
        (
            h1.join().unwrap_or_default(),
            h2.join().unwrap_or_default(),
            h3.join().unwrap_or_default(),
            h4.join().unwrap_or_default(),
            h5.join().unwrap_or_default(),
            h6.join().unwrap_or_default(),
            h7.join().unwrap_or_default(),
            h8.join().unwrap_or_default(),
        )
    });

    let mut sessions = Vec::new();
    sessions.extend(r1);
    sessions.extend(r2);
    sessions.extend(r3);
    sessions.extend(r4);
    sessions.extend(r5);
    sessions.extend(r6);
    sessions.extend(r7);
    sessions.extend(r8);

    sessions.sort_by(|a, b| {
        let a_ts = a.last_active_at.or(a.created_at).unwrap_or(0);
        let b_ts = b.last_active_at.or(b.created_at).unwrap_or(0);
        b_ts.cmp(&a_ts)
    });

    sessions
}

pub fn load_messages(provider_id: &str, source_path: &str) -> Result<Vec<SessionMessage>, String> {
    // SQLite sessions use a "sqlite:" prefixed source_path
    if provider_id == "opencode" && source_path.starts_with("sqlite:") {
        return opencode::load_messages_sqlite(source_path);
    }
    if provider_id == "hermes" && source_path.starts_with("sqlite:") {
        return hermes::load_messages_sqlite(source_path);
    }

    let roots = provider_roots(provider_id)?;
    load_messages_with_roots(provider_id, Path::new(source_path), &roots)
}

pub fn delete_session(
    provider_id: &str,
    session_id: &str,
    source_path: &str,
) -> Result<bool, String> {
    // SQLite sessions bypass the file-based deletion path
    if provider_id == "opencode" && source_path.starts_with("sqlite:") {
        return opencode::delete_session_sqlite(session_id, source_path);
    }
    if provider_id == "hermes" && source_path.starts_with("sqlite:") {
        return hermes::delete_session_sqlite(session_id, source_path);
    }

    let roots = provider_roots(provider_id)?;
    delete_session_with_roots(provider_id, session_id, Path::new(source_path), &roots)
}

pub fn delete_sessions(requests: &[DeleteSessionRequest]) -> Vec<DeleteSessionOutcome> {
    collect_delete_session_outcomes(requests, |request| {
        delete_session(
            &request.provider_id,
            &request.session_id,
            &request.source_path,
        )
    })
}

fn resolve_session_path_with_roots(
    provider_id: &str,
    source_path: &Path,
    roots: &[PathBuf],
) -> Result<(PathBuf, PathBuf), String> {
    let validated_source = canonicalize_existing_path(source_path, "session source")?;

    let mut saw_existing_root = false;
    for root in roots {
        if !root.exists() {
            continue;
        }

        saw_existing_root = true;
        let validated_root = canonicalize_existing_path(root, "session root")?;
        if validated_source.starts_with(&validated_root) {
            return Ok((validated_root, validated_source));
        }
    }

    if !saw_existing_root {
        return Err(format!(
            "Session root not found for provider {provider_id}: {}",
            roots
                .first()
                .map(|root| root.display().to_string())
                .unwrap_or_else(|| "<none>".to_string())
        ));
    }

    Err(format!(
        "Session source path is outside provider roots: {}",
        source_path.display()
    ))
}

fn load_messages_with_roots(
    provider_id: &str,
    source_path: &Path,
    roots: &[PathBuf],
) -> Result<Vec<SessionMessage>, String> {
    let (_validated_root, validated_source) =
        resolve_session_path_with_roots(provider_id, source_path, roots)?;

    match provider_id {
        "codex" => codex::load_messages(&validated_source),
        "claude" => claude::load_messages(&validated_source),
        "opencode" => opencode::load_messages(&validated_source),
        "openclaw" => openclaw::load_messages(&validated_source),
        "gemini" => gemini::load_messages(&validated_source),
        "grokbuild" => grokbuild::load_messages(&validated_source),
        "hermes" => hermes::load_messages(&validated_source),
        "pi" => pi::load_messages(&validated_source),
        _ => Err(format!("Unsupported provider: {provider_id}")),
    }
}

fn delete_session_with_roots(
    provider_id: &str,
    session_id: &str,
    source_path: &Path,
    roots: &[PathBuf],
) -> Result<bool, String> {
    let (validated_root, validated_source) =
        resolve_session_path_with_roots(provider_id, source_path, roots)?;

    let deleted = match provider_id {
        "codex" => codex::delete_session(&validated_root, &validated_source, session_id),
        "claude" => claude::delete_session(&validated_root, &validated_source, session_id),
        "opencode" => opencode::delete_session(&validated_root, &validated_source, session_id),
        "openclaw" => openclaw::delete_session(&validated_root, &validated_source, session_id),
        "gemini" => gemini::delete_session(&validated_root, &validated_source, session_id),
        "grokbuild" => grokbuild::delete_session(&validated_root, &validated_source, session_id),
        "hermes" => hermes::delete_session(&validated_root, &validated_source, session_id),
        "pi" => pi::delete_session(&validated_root, &validated_source, session_id),
        _ => Err(format!("Unsupported provider: {provider_id}")),
    }?;
    if deleted {
        cache::evict_deleted_session(
            provider_id,
            session_id,
            &source_path.to_string_lossy(),
            Some(&validated_source),
        );
    }
    Ok(deleted)
}

fn provider_roots(provider_id: &str) -> Result<Vec<PathBuf>, String> {
    let roots = match provider_id {
        "codex" => codex::session_roots(),
        "claude" => vec![crate::config::get_claude_config_dir().join("projects")],
        "opencode" => vec![opencode::get_opencode_data_dir()],
        "openclaw" => vec![crate::openclaw_config::get_openclaw_dir().join("agents")],
        "gemini" => vec![crate::gemini_config::get_gemini_dir().join("tmp")],
        "grokbuild" => grokbuild::session_roots(),
        "hermes" => vec![crate::hermes_config::get_hermes_dir().join("sessions")],
        "pi" => pi::session_roots(),
        _ => return Err(format!("Unsupported provider: {provider_id}")),
    };

    Ok(roots)
}

fn canonicalize_existing_path(path: &Path, label: &str) -> Result<PathBuf, String> {
    if !path.exists() {
        return Err(format!("{label} not found: {}", path.display()));
    }

    path.canonicalize()
        .map_err(|e| format!("Failed to resolve {label} {}: {e}", path.display()))
}

fn collect_delete_session_outcomes<F>(
    requests: &[DeleteSessionRequest],
    mut deleter: F,
) -> Vec<DeleteSessionOutcome>
where
    F: FnMut(&DeleteSessionRequest) -> Result<bool, String>,
{
    requests
        .iter()
        .map(|request| match deleter(request) {
            Ok(true) => DeleteSessionOutcome {
                provider_id: request.provider_id.clone(),
                session_id: request.session_id.clone(),
                source_path: request.source_path.clone(),
                success: true,
                error: None,
            },
            Ok(false) => DeleteSessionOutcome {
                provider_id: request.provider_id.clone(),
                session_id: request.session_id.clone(),
                source_path: request.source_path.clone(),
                success: false,
                error: Some("Session was not deleted".to_string()),
            },
            Err(error) => DeleteSessionOutcome {
                provider_id: request.provider_id.clone(),
                session_id: request.session_id.clone(),
                source_path: request.source_path.clone(),
                success: false,
                error: Some(error),
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write_codex_session(path: &Path, session_id: &str) {
        std::fs::write(
            path,
            format!(
                "{{\"timestamp\":\"2026-03-06T21:50:12Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{session_id}\",\"cwd\":\"/tmp/project\"}}}}\n\
                 {{\"timestamp\":\"2026-03-06T21:50:13Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":\"hello\"}}}}\n",
            ),
        )
        .expect("write source");
    }

    #[test]
    fn accepts_source_path_under_any_allowed_provider_root() {
        let active_root = tempdir().expect("active root");
        let archived_root = tempdir().expect("archived root");
        let source = archived_root.path().join("session.jsonl");
        write_codex_session(&source, "archived-session");

        let deleted = delete_session_with_roots(
            "codex",
            "archived-session",
            &source,
            &[
                active_root.path().to_path_buf(),
                archived_root.path().to_path_buf(),
            ],
        )
        .expect("delete archived session");

        assert!(deleted);
        assert!(!source.exists());
    }

    #[test]
    fn rejects_source_path_outside_provider_root() {
        let root = tempdir().expect("tempdir");
        let outside = tempdir().expect("tempdir");
        let source = outside.path().join("session.jsonl");
        std::fs::write(&source, "{}").expect("write source");

        let err =
            delete_session_with_roots("codex", "session-1", &source, &[root.path().to_path_buf()])
                .expect_err("expected outside-root path to be rejected");

        assert!(err.contains("outside provider roots"));
    }

    #[test]
    fn rejects_missing_source_path() {
        let root = tempdir().expect("tempdir");
        let missing = root.path().join("missing.jsonl");

        let err =
            delete_session_with_roots("codex", "session-1", &missing, &[root.path().to_path_buf()])
                .expect_err("expected missing source path to fail");

        assert!(err.contains("session source not found"));
    }

    #[test]
    fn batch_delete_collects_successes_and_failures_in_order() {
        let requests = vec![
            DeleteSessionRequest {
                provider_id: "codex".to_string(),
                session_id: "s1".to_string(),
                source_path: "/tmp/s1".to_string(),
            },
            DeleteSessionRequest {
                provider_id: "claude".to_string(),
                session_id: "s2".to_string(),
                source_path: "/tmp/s2".to_string(),
            },
            DeleteSessionRequest {
                provider_id: "gemini".to_string(),
                session_id: "s3".to_string(),
                source_path: "/tmp/s3".to_string(),
            },
        ];

        let outcomes = collect_delete_session_outcomes(&requests, |request| {
            match request.session_id.as_str() {
                "s1" => Ok(true),
                "s2" => Err("boom".to_string()),
                _ => Ok(false),
            }
        });

        assert_eq!(outcomes.len(), 3);
        assert!(outcomes[0].success);
        assert_eq!(outcomes[0].error, None);
        assert!(!outcomes[1].success);
        assert_eq!(outcomes[1].error.as_deref(), Some("boom"));
        assert!(!outcomes[2].success);
        assert_eq!(
            outcomes[2].error.as_deref(),
            Some("Session was not deleted")
        );
    }

    #[test]
    fn load_messages_with_roots_rejects_outside_root_and_loads_valid_session() {
        let root = tempdir().expect("root tempdir");
        let outside = tempdir().expect("outside tempdir");

        let valid_path = root.path().join("session.jsonl");
        std::fs::write(
            &valid_path,
            "{\"role\":\"user\",\"content\":\"hello\",\"ts\":1700000000}\n",
        )
        .expect("write valid session");

        let outside_path = outside.path().join("secret.jsonl");
        std::fs::write(
            &outside_path,
            "{\"role\":\"user\",\"content\":\"secret\",\"ts\":1700000000}\n",
        )
        .expect("write outside session");

        let msgs = load_messages_with_roots("hermes", &valid_path, &[root.path().to_path_buf()])
            .expect("valid session inside root should load");
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].content, "hello");

        let err = load_messages_with_roots("hermes", &outside_path, &[root.path().to_path_buf()])
            .expect_err("outside path must be rejected");
        assert!(err.contains("outside provider roots"));

        #[cfg(unix)]
        {
            let link = root.path().join("escape.jsonl");
            std::os::unix::fs::symlink(&outside_path, &link).expect("symlink");
            let err = load_messages_with_roots("hermes", &link, &[root.path().to_path_buf()])
                .expect_err("symlink escaping root must be rejected");
            assert!(err.contains("outside provider roots"));
        }
    }

    // The cold-scan benchmark clears the same process-wide cache.
    static CACHE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn cache_evicts_deleted_session_immediately() {
        let _cache_guard = CACHE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = tempdir().expect("root");
        let source = root.path().join("evict-test.jsonl");
        write_codex_session(&source, "evict-session-1");

        let fp = cache::file_fingerprint(&source).expect("fp");
        cache::put_titled_file_meta(
            "codex",
            source.clone(),
            fp,
            Some(SessionMeta {
                provider_id: "codex".to_string(),
                session_id: "evict-session-1".to_string(),
                title: Some("hello".to_string()),
                summary: None,
                project_dir: Some("/tmp/project".to_string()),
                created_at: Some(1),
                last_active_at: Some(2),
                source_path: Some(source.to_string_lossy().to_string()),
                resume_command: None,
            }),
            Some("hello".to_string()),
        );
        assert!(cache::get_titled_file_meta("codex", &source, fp).is_some());

        // An out-of-scope request must leave both disk and cache unchanged.
        let other = tempdir().expect("other root");
        let denied = delete_session_with_roots(
            "codex",
            "evict-session-1",
            &source,
            &[other.path().to_path_buf()],
        )
        .expect_err("reject deletion outside the configured roots");
        assert!(denied.contains("outside provider roots"));
        assert!(source.exists());
        assert!(cache::get_titled_file_meta("codex", &source, fp).is_some());

        let deleted = delete_session_with_roots(
            "codex",
            "evict-session-1",
            &source,
            &[root.path().to_path_buf()],
        )
        .expect("delete");
        assert!(deleted);
        assert!(cache::get_titled_file_meta("codex", &source, fp).is_none());
    }

    #[test]
    fn sqlite_fingerprint_detects_wal_and_shm_changes() {
        let dir = tempdir().expect("dir");
        let db = dir.path().join("state.db");
        std::fs::write(&db, b"sqlite-main").expect("write main");
        let fp1 = cache::sqlite_fingerprint(&db);

        // Appending WAL file invalidates fingerprint even though main DB is unchanged
        let wal = dir.path().join("state.db-wal");
        std::fs::write(&wal, b"wal-frame-1").expect("write wal");
        let fp2 = cache::sqlite_fingerprint(&db);
        assert_ne!(fp1, fp2);

        // Updating WAL size invalidates again
        std::fs::write(&wal, b"wal-frame-1-and-2").expect("update wal");
        let fp3 = cache::sqlite_fingerprint(&db);
        assert_ne!(fp2, fp3);
    }

    #[test]
    fn benchmark_500_sessions_warm_refresh_faster_than_cold_scan() {
        use std::time::Instant;

        let _cache_guard = CACHE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        cache::clear_all();
        let root = tempdir().expect("root");
        let sessions_dir = root.path().join("sessions");
        std::fs::create_dir_all(&sessions_dir).expect("mkdir");

        // Create 500 synthetic Codex JSONL sessions (>20KB each to exercise seeking + JSON parsing)
        let pad = "x".repeat(250);
        let mut body = String::new();
        for line_i in 0..80 {
            body.push_str(&format!(
                "{{\"timestamp\":\"2026-03-06T21:50:{:02}Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"assistant\",\"content\":\"reply {line_i} {pad}\"}}}}\n",
                line_i % 60
            ));
        }
        for i in 0..500 {
            let sid = format!("bench-session-{i:04}");
            let path = sessions_dir.join(format!("{sid}.jsonl"));
            let content = format!(
                "{{\"timestamp\":\"2026-03-06T21:50:12Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{sid}\",\"cwd\":\"/tmp/project\"}}}}\n\
                 {{\"timestamp\":\"2026-03-06T21:50:13Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":\"Prompt {i}\"}}}}\n\
                 {body}"
            );
            std::fs::write(&path, content).expect("write session");
        }

        // Cold scan (cache empty)
        let t_cold = Instant::now();
        let cold =
            codex::scan_sessions_in_roots_for_bench(&[sessions_dir.clone()], &Default::default());
        let cold_elapsed = t_cold.elapsed();
        assert_eq!(cold.len(), 500);

        // Warm refresh (zero file changes -> zero full-file parses)
        let t_warm = Instant::now();
        let warm =
            codex::scan_sessions_in_roots_for_bench(&[sessions_dir.clone()], &Default::default());
        let warm_elapsed = t_warm.elapsed();
        assert_eq!(warm.len(), 500);

        // Byte-for-byte JSON parity between cold and warm
        assert_eq!(
            serde_json::to_string(&cold).unwrap(),
            serde_json::to_string(&warm).unwrap()
        );

        // Updating thread titles updates cached SessionMeta in memory without rereading JSONL
        let mut updated_titles = std::collections::HashMap::new();
        updated_titles.insert(
            "bench-session-0000".to_string(),
            "Renamed Thread".to_string(),
        );
        let renamed = codex::scan_sessions_in_roots_for_bench(&[sessions_dir], &updated_titles);
        let found = renamed
            .iter()
            .find(|s| s.session_id == "bench-session-0000")
            .expect("session 0");
        assert_eq!(found.title.as_deref(), Some("Renamed Thread"));

        eprintln!(
            "Session Manager 500-session benchmark: cold={:?}, warm={:?} (speedup={:.1}x)",
            cold_elapsed,
            warm_elapsed,
            cold_elapsed.as_secs_f64() / warm_elapsed.as_secs_f64().max(1e-9)
        );
        assert!(
            warm_elapsed < cold_elapsed,
            "expected warm refresh ({warm_elapsed:?}) to be faster than cold scan ({cold_elapsed:?})"
        );
    }
}
