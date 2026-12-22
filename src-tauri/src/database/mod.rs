//! 数据库模块 - SQLite 数据持久化
//!
//! 此模块提供应用的核心数据存储功能，包括：
//! - 供应商配置管理
//! - MCP 服务器配置
//! - 提示词管理
//! - Skills 管理
//! - 通用设置存储
//!
//! ## 架构设计
//!
//! ```text
//! database/
//! ├── mod.rs        - Database 结构体 + 初始化
//! ├── schema.rs     - 表结构定义 + Schema 迁移
//! ├── backup.rs     - SQL 导入导出 + 快照备份
//! ├── migration.rs  - JSON → SQLite 数据迁移
//! └── dao/          - 数据访问对象
//!     ├── providers.rs
//!     ├── mcp.rs
//!     ├── prompts.rs
//!     ├── skills.rs
//!     └── settings.rs
//! ```

pub(crate) mod backup;
mod dao;
mod migration;
mod schema;

#[cfg(test)]
mod tests;

// DAO 类型导出供外部使用
pub(crate) use dao::providers_seed::{
    is_official_seed_id, CLAUDE_DESKTOP_OFFICIAL_PROVIDER_ID, CODEX_OFFICIAL_PROVIDER_ID,
    GROKBUILD_OFFICIAL_PROVIDER_ID,
};
pub(crate) use dao::proxy::{
    validate_cost_multiplier, validate_pricing_source, PRICING_SOURCE_REQUEST,
    PRICING_SOURCE_RESPONSE,
};
pub use dao::FailoverQueueItem;
pub use dao::Profile;

use crate::config::get_app_config_dir;
use crate::error::AppError;
use rusqlite::{hooks::Action, Connection, OpenFlags};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock, TryLockError};

// DAO 方法通过 impl Database 提供，无需额外导出

/// 当前 Schema 版本号
/// 每次修改表结构时递增，并在 schema.rs 中添加相应的迁移逻辑
pub(crate) const SCHEMA_VERSION: i32 = 20;

/// Bounded read-only SQLite connection pool size for file-backed databases.
const READ_POOL_SIZE: usize = 4;

/// SQLite busy timeout (milliseconds) applied to file-backed write and read connections.
const SQLITE_BUSY_TIMEOUT_MS: u64 = 5_000;

/// 安全地序列化 JSON，避免 unwrap panic
pub(crate) fn to_json_string<T: Serialize>(value: &T) -> Result<String, AppError> {
    serde_json::to_string(value)
        .map_err(|e| AppError::Config(format!("JSON serialization failed: {e}")))
}

/// 安全地获取 Mutex 锁，避免 unwrap panic
macro_rules! lock_conn {
    ($mutex:expr) => {
        $mutex
            .lock()
            .map_err(|e| AppError::Database(format!("Mutex lock failed: {}", e)))?
    };
}

// 导出宏供子模块使用
pub(crate) use lock_conn;

/// Bounded pool of read-only SQLite connections for concurrent WAL readers.
///
/// For in-memory databases (`Database::memory`), the pool stays empty and reads
/// transparently fall back to the primary connection.
pub(crate) struct ReadPool {
    conns: RwLock<Vec<Mutex<Connection>>>,
    cursor: AtomicUsize,
}

impl ReadPool {
    fn empty() -> Self {
        Self {
            conns: RwLock::new(Vec::new()),
            cursor: AtomicUsize::new(0),
        }
    }

    fn replace(&self, conns: Vec<Mutex<Connection>>) -> Result<(), AppError> {
        let mut guard = self
            .conns
            .write()
            .map_err(|e| AppError::Database(format!("Read pool lock failed: {e}")))?;
        *guard = conns;
        Ok(())
    }

    fn clear(&self) -> Result<(), AppError> {
        self.replace(Vec::new())
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.conns.read().map(|g| g.len()).unwrap_or(0)
    }

    fn with_conn<T, F>(
        &self,
        fallback_write_conn: &Arc<Mutex<Connection>>,
        f: F,
    ) -> Result<T, AppError>
    where
        F: FnOnce(&Connection) -> Result<T, AppError>,
    {
        // A pool replacement must wait for every borrowed connection to finish.
        let pool = self
            .conns
            .read()
            .map_err(|e| AppError::Database(format!("Read pool lock failed: {e}")))?;
        if pool.is_empty() {
            drop(pool);
            let conn = lock_conn!(fallback_write_conn);
            return f(&conn);
        }

        // Prefer any idle pooled connection first to avoid head-of-line blocking
        // behind a long-running analytics query on another slot.
        let len = pool.len();
        let start = self.cursor.fetch_add(1, Ordering::Relaxed) % len;
        for offset in 0..len {
            let candidate = &pool[(start + offset) % len];
            match candidate.try_lock() {
                Ok(conn) => return f(&conn),
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Poisoned(e)) => {
                    return Err(AppError::Database(format!("Mutex lock failed: {e}")));
                }
            }
        }

        let conn = lock_conn!(pool[start]);
        f(&conn)
    }
}

/// 数据库连接封装
///
/// - `conn`: 单一序列化写连接，绑定 `update_hook` 以触发 WebDAV/S3 自动同步通知。
/// - `read_pool`: 文件型数据库下的只读 WAL 连接池，用于并发读查询；内存数据库回退到 `conn`。
pub struct Database {
    pub(crate) conn: Arc<Mutex<Connection>>,
    db_path: Option<PathBuf>,
    read_pool: Arc<ReadPool>,
}

fn register_db_change_hook(conn: &Connection) {
    conn.update_hook(Some(
        |action: Action, _database: &str, table: &str, _row_id: i64| match action {
            Action::SQLITE_INSERT | Action::SQLITE_UPDATE | Action::SQLITE_DELETE => {
                crate::services::webdav_auto_sync::notify_db_changed(table);
                crate::services::s3_auto_sync::notify_db_changed(table);
            }
            _ => {}
        },
    ));
}

pub(crate) fn configure_file_write_connection(conn: &Connection) -> Result<(), AppError> {
    conn.execute_batch(&format!(
        "PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = {SQLITE_BUSY_TIMEOUT_MS};
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = FULL;"
    ))
    .map_err(|e| AppError::Database(format!("Failed to configure SQLite WAL mode: {e}")))
}

fn open_read_only_connection(db_path: &Path) -> Result<Connection, AppError> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| AppError::Database(format!("Failed to open read-only SQLite connection: {e}")))?;

    conn.execute_batch(&format!(
        "PRAGMA query_only = ON;
         PRAGMA busy_timeout = {SQLITE_BUSY_TIMEOUT_MS};"
    ))
    .map_err(|e| {
        AppError::Database(format!(
            "Failed to configure read-only SQLite connection: {e}"
        ))
    })?;

    Ok(conn)
}

// A custom data location can be a pre-existing shared directory. Create new
// directories privately, but only tighten existing directories owned by the app.
fn prepare_database_dir(path: &Path) -> Result<(), AppError> {
    let default_dir = crate::config::get_home_dir().join(".cc-switch");
    if path == default_dir.as_path() || path == default_dir.join("backups").as_path() {
        return crate::config::ensure_private_dir(path);
    }

    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|e| AppError::io(path, e))
}

fn harden_sqlite_file_permissions(db_path: &Path) -> Result<(), AppError> {
    crate::config::set_file_permissions_private(db_path)?;
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = db_path.as_os_str().to_os_string();
        sidecar.push(suffix);
        crate::config::set_file_permissions_private(Path::new(&sidecar))?;
    }
    Ok(())
}

impl Database {
    /// 初始化数据库连接并创建表
    ///
    /// 数据库文件位于 `~/.cc-switch/cc-switch.db`
    pub fn init() -> Result<Self, AppError> {
        let db_path = get_app_config_dir().join("cc-switch.db");
        Self::init_at_path(db_path)
    }

    pub(crate) fn init_at_path(db_path: PathBuf) -> Result<Self, AppError> {
        let db_exists = db_path.exists();

        if let Some(parent) = db_path.parent() {
            prepare_database_dir(parent)?;
        }

        let conn = Connection::open(&db_path).map_err(|e| AppError::Database(e.to_string()))?;

        if !db_exists {
            // For a brand-new database, configure incremental auto-vacuum
            // before creating any tables so no rebuild is needed later.
            conn.execute("PRAGMA auto_vacuum = INCREMENTAL;", [])
                .map_err(|e| AppError::Database(e.to_string()))?;
        }
        configure_file_write_connection(&conn)?;
        harden_sqlite_file_permissions(&db_path)?;
        register_db_change_hook(&conn);

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path: Some(db_path),
            read_pool: Arc::new(ReadPool::empty()),
        };
        db.create_tables()?;

        // Pre-migration backup: only when upgrading from an existing database
        {
            let conn = lock_conn!(db.conn);
            let version = Self::get_user_version(&conn)?;
            drop(conn);
            if version > 0 && version < SCHEMA_VERSION {
                log::info!(
                    "Creating pre-migration database backup (v{version} → v{SCHEMA_VERSION})"
                );
                if let Err(e) = db.backup_database_file() {
                    log::warn!("Pre-migration backup failed, continuing migration: {e}");
                }
            }
        }

        db.apply_schema_migrations()?;
        {
            let conn = lock_conn!(db.conn);
            let tx = conn.unchecked_transaction()?;
            crate::proxy::usage::fast_pricing::repair(&tx, None)?;
            tx.commit()?;
        }
        if let Err(e) = db.ensure_incremental_auto_vacuum() {
            log::warn!("Failed to ensure incremental auto-vacuum: {e}");
        }
        db.ensure_model_pricing_seeded()?;
        if let Err(e) = crate::services::model_pricing::sync_local_model_pricing(&db) {
            log::warn!("Failed to sync local model pricing file: {e}");
        }

        // Startup cleanup: prune old logs and reclaim space
        if let Err(e) = db.cleanup_old_stream_check_logs(7) {
            log::warn!("Startup stream_check_logs cleanup failed: {e}");
        }
        if let Err(e) = db.rollup_and_prune(30) {
            log::warn!("Startup rollup_and_prune failed: {e}");
        }
        // Reclaim disk space after cleanup
        {
            let conn = lock_conn!(db.conn);
            if let Err(e) = conn.execute_batch("PRAGMA incremental_vacuum;") {
                log::warn!("Startup incremental vacuum failed: {e}");
            }
        }

        // Open the bounded read-only connection pool once schema migrations and
        // startup maintenance have settled.
        db.refresh_read_pool()?;

        if let Some(path) = db.db_path.as_deref() {
            harden_sqlite_file_permissions(path)?;
        }

        Ok(db)
    }

    /// 创建内存数据库（用于测试）
    pub fn memory() -> Result<Self, AppError> {
        let conn = Connection::open_in_memory().map_err(|e| AppError::Database(e.to_string()))?;

        // 启用外键约束
        conn.execute("PRAGMA foreign_keys = ON;", [])
            .map_err(|e| AppError::Database(e.to_string()))?;
        conn.execute("PRAGMA auto_vacuum = INCREMENTAL;", [])
            .map_err(|e| AppError::Database(e.to_string()))?;
        register_db_change_hook(&conn);

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path: None,
            read_pool: Arc::new(ReadPool::empty()),
        };
        db.create_tables()?;
        db.ensure_model_pricing_seeded()?;

        Ok(db)
    }

    pub(crate) fn is_file_backed(&self) -> bool {
        self.db_path.is_some()
    }

    /// Best-effort passive WAL checkpoint on a connection before file-level
    /// backup/snapshot operations that expect consolidated state.
    pub(crate) fn checkpoint_wal_passive_on_conn(conn: &Connection) {
        if let Err(e) = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);") {
            log::warn!("Passive WAL checkpoint failed: {e}");
        }
    }

    /// Close pooled read-only connections (e.g. before replacing the main DB file
    /// via `rusqlite::backup::Backup`). Subsequent reads fall back to `self.conn`
    /// until `refresh_read_pool` re-opens the pool.
    pub(crate) fn clear_read_pool(&self) -> Result<(), AppError> {
        self.read_pool.clear()
    }

    /// Re-open all pooled read-only connections for file-backed databases.
    /// No-op for in-memory databases.
    pub(crate) fn refresh_read_pool(&self) -> Result<(), AppError> {
        let Some(db_path) = self.db_path.as_deref() else {
            return Ok(());
        };
        let mut conns = Vec::with_capacity(READ_POOL_SIZE);
        for _ in 0..READ_POOL_SIZE {
            let conn = open_read_only_connection(db_path)?;
            conns.push(Mutex::new(conn));
        }
        self.read_pool.replace(conns)
    }

    /// Execute a read-only closure on a pooled read connection (or primary
    /// connection for in-memory databases).
    pub(crate) fn with_read_conn<T, F>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&Connection) -> Result<T, AppError>,
    {
        self.read_pool.with_conn(&self.conn, f)
    }

    /// Execute related reads against the same SQLite snapshot.
    pub(crate) fn with_read_snapshot<T, F>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&Connection) -> Result<T, AppError>,
    {
        self.with_read_conn(|conn| {
            let snapshot = conn.unchecked_transaction()?;
            let result = f(&snapshot)?;
            snapshot.commit()?;
            Ok(result)
        })
    }

    /// Execute a closure on the serialized primary write connection.
    pub(crate) fn with_write_conn<T, F>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&Connection) -> Result<T, AppError>,
    {
        let conn = lock_conn!(self.conn);
        f(&conn)
    }

    async fn offload_blocking<T, F>(label: &'static str, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, AppError> + Send + 'static,
    {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle
                .spawn_blocking(f)
                .await
                .map_err(|e| AppError::Database(format!("{label} failed: {e}")))?
        } else {
            f()
        }
    }

    /// Offload a read-only query closure onto Tokio's blocking thread pool using
    /// the bounded read pool. Works from `&self` without requiring `Arc<Self>`.
    pub(crate) async fn spawn_read<T, F>(&self, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
    {
        let read_pool = Arc::clone(&self.read_pool);
        let fallback_conn = Arc::clone(&self.conn);
        Self::offload_blocking("Database read task", move || {
            read_pool.with_conn(&fallback_conn, f)
        })
        .await
    }

    /// Offload a write mutation closure onto Tokio's blocking thread pool using
    /// the serialized primary write connection. Works from `&self`.
    pub(crate) async fn spawn_write<T, F>(&self, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
    {
        let conn_mutex = Arc::clone(&self.conn);
        Self::offload_blocking("Database write task", move || {
            let conn = lock_conn!(conn_mutex);
            f(&conn)
        })
        .await
    }

    /// Offload a read-only SQLite closure on `Arc<Database>` onto Tokio's
    /// blocking thread pool using the read pool.
    pub async fn run_read<T, F>(self: &Arc<Self>, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
    {
        let db = Arc::clone(self);
        Self::offload_blocking("Database read task", move || db.with_read_conn(f)).await
    }

    /// Offload a write SQLite closure on `Arc<Database>` onto Tokio's blocking
    /// thread pool using the serialized primary write connection.
    pub async fn run_write<T, F>(self: &Arc<Self>, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
    {
        let db = Arc::clone(self);
        Self::offload_blocking("Database write task", move || db.with_write_conn(f)).await
    }

    /// Offload a multi-step blocking operation with `&Database` onto Tokio's
    /// blocking thread pool.
    pub async fn run_blocking<T, F>(self: &Arc<Self>, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&Database) -> Result<T, AppError> + Send + 'static,
    {
        let db = Arc::clone(self);
        Self::offload_blocking("Database blocking task", move || f(&db)).await
    }

    pub(crate) fn get_auto_vacuum_mode(conn: &Connection) -> Result<i32, AppError> {
        conn.query_row("PRAGMA auto_vacuum;", [], |row| row.get(0))
            .map_err(|e| AppError::Database(format!("读取 auto_vacuum 失败: {e}")))
    }

    fn has_user_tables(conn: &Connection) -> Result<bool, AppError> {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )
            .map_err(|e| AppError::Database(format!("读取表数量失败: {e}")))?;
        Ok(count > 0)
    }

    pub(crate) fn ensure_incremental_auto_vacuum_on_conn(
        conn: &Connection,
    ) -> Result<bool, AppError> {
        let mode = Self::get_auto_vacuum_mode(conn)?;
        if mode == 2 {
            return Ok(false);
        }

        let has_tables = Self::has_user_tables(conn)?;
        conn.execute("PRAGMA auto_vacuum = INCREMENTAL;", [])
            .map_err(|e| AppError::Database(format!("设置 auto_vacuum 失败: {e}")))?;

        if !has_tables {
            return Ok(false);
        }

        conn.execute("VACUUM;", [])
            .map_err(|e| AppError::Database(format!("执行 VACUUM 失败: {e}")))?;
        conn.execute("PRAGMA foreign_keys = ON;", [])
            .map_err(|e| AppError::Database(format!("恢复 foreign_keys 失败: {e}")))?;
        Ok(true)
    }

    pub(crate) fn ensure_incremental_auto_vacuum(&self) -> Result<bool, AppError> {
        let mode = {
            let conn = lock_conn!(self.conn);
            Self::get_auto_vacuum_mode(&conn)?
        };
        if mode == 2 {
            return Ok(false);
        }

        let has_tables = {
            let conn = lock_conn!(self.conn);
            Self::has_user_tables(&conn)?
        };
        if has_tables {
            log::info!(
                "Detected auto_vacuum={mode}, rebuilding database to enable incremental vacuum"
            );
            self.backup_database_file()?;
        }

        let rebuilt = {
            let conn = lock_conn!(self.conn);
            let rebuilt = Self::ensure_incremental_auto_vacuum_on_conn(&conn)?;
            if rebuilt && self.is_file_backed() {
                configure_file_write_connection(&conn)?;
            }
            rebuilt
        };

        if rebuilt {
            self.refresh_read_pool()?;
            log::info!("Incremental auto-vacuum enabled after database rebuild");
        } else {
            log::info!("Incremental auto-vacuum configured for new database");
        }

        Ok(rebuilt)
    }

    /// 检查 MCP 服务器表是否为空
    pub fn is_mcp_table_empty(&self) -> Result<bool, AppError> {
        self.with_read_conn(|conn| {
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM mcp_servers", [], |row| row.get(0))
                .map_err(|e| AppError::Database(e.to_string()))?;
            Ok(count == 0)
        })
    }

    /// 检查提示词表是否为空
    pub fn is_prompts_table_empty(&self) -> Result<bool, AppError> {
        self.with_read_conn(|conn| {
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM prompts", [], |row| row.get(0))
                .map_err(|e| AppError::Database(e.to_string()))?;
            Ok(count == 0)
        })
    }
}

#[cfg(all(test, unix))]
mod permission_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn custom_database_location_preserves_existing_directory_modes() {
        use std::fs::{self, Permissions};

        let temp = tempfile::tempdir().unwrap();
        let shared = temp.path().join("shared");
        let backups = shared.join("backups");
        fs::create_dir_all(&backups).unwrap();
        fs::set_permissions(&shared, Permissions::from_mode(0o750)).unwrap();
        fs::set_permissions(&backups, Permissions::from_mode(0o755)).unwrap();

        let db_path = shared.join("cc-switch.db");
        let _db = Database::init_at_path(db_path.clone()).unwrap();
        prepare_database_dir(&backups).unwrap();

        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&shared), 0o750);
        assert_eq!(mode(&backups), 0o755);
        assert_eq!(mode(&db_path), 0o600);

        let fresh = shared.join("new");
        prepare_database_dir(&fresh).unwrap();
        assert_eq!(mode(&fresh), 0o700);
    }

    #[test]
    fn init_at_path_and_export_sql_enforce_private_unix_permissions() {
        let temp = tempfile::tempdir().expect("tempdir");
        let app_dir = temp.path().join(".cc-switch");
        let db_path = app_dir.join("cc-switch.db");

        let db = Database::init_at_path(db_path.clone()).expect("init_at_path");

        assert_eq!(
            std::fs::metadata(&app_dir).unwrap().permissions().mode() & 0o777,
            0o700,
            "database parent directory must be 0o700"
        );
        assert_eq!(
            std::fs::metadata(&db_path).unwrap().permissions().mode() & 0o777,
            0o600,
            "cc-switch.db must be 0o600"
        );

        for suffix in ["-wal", "-shm"] {
            let mut sidecar = db_path.as_os_str().to_os_string();
            sidecar.push(suffix);
            let sidecar_path = PathBuf::from(sidecar);
            if sidecar_path.exists() {
                assert_eq!(
                    std::fs::metadata(&sidecar_path)
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    0o600,
                    "SQLite sidecar {} must be 0o600",
                    sidecar_path.display()
                );
            }
        }

        let export_dir = temp.path().join("exports");
        std::fs::create_dir_all(&export_dir).expect("mkdir exports");
        std::fs::set_permissions(&export_dir, std::fs::Permissions::from_mode(0o755))
            .expect("chmod exports 0755");
        let export_path = export_dir.join("dump.sql");
        db.export_sql(&export_path).expect("export_sql");

        assert_eq!(
            std::fs::metadata(&export_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600,
            "exported SQL file must be 0o600"
        );
        assert_eq!(
            std::fs::metadata(&export_dir).unwrap().permissions().mode() & 0o777,
            0o755,
            "user-chosen export parent directory permissions must not be altered"
        );
    }
}
