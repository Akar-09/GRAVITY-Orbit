use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::Connection;

use crate::db::migrations::{query_schema_version, run_migrations};
use crate::db::settings_repo;
use crate::domain::error::{AppError, AppResult};

pub struct Database {
    path: PathBuf,
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(path: PathBuf) -> AppResult<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                AppError::database("Failed to create application database directory.", e)
            })?;
        }

        let mut conn = Connection::open(&path)
            .map_err(|e| AppError::database("Failed to open local SQLite database.", e))?;

        conn.busy_timeout(Duration::from_millis(5_000))
            .map_err(|e| AppError::database("Failed to configure SQLite busy timeout.", e))?;

        let page_count: i64 = conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .unwrap_or(0);
        if page_count <= 1 {
            let _ = conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;");
        }

        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            "#,
        )
        .map_err(|e| AppError::database("Failed to configure SQLite pragmas.", e))?;

        run_migrations(&mut conn)?;
        settings_repo::ensure_defaults(&mut conn)?;

        Ok(Self {
            path,
            conn: Mutex::new(conn),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file_size_bytes(&self) -> u64 {
        let main_len = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        let mut wal_os = self.path.as_os_str().to_os_string();
        wal_os.push("-wal");
        let wal_len = fs::metadata(PathBuf::from(wal_os))
            .map(|m| m.len())
            .unwrap_or(0);
        main_len.saturating_add(wal_len)
    }

    pub fn schema_version(&self) -> AppResult<i64> {
        self.with_conn(|conn| query_schema_version(conn))
    }

    pub fn checkpoint_wal_truncate(&self) -> AppResult<()> {
        self.with_conn(|conn| {
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .map_err(|e| {
                    AppError::database("Failed to checkpoint SQLite WAL before shutdown.", e)
                })
        })
    }

    pub fn with_conn<F, T>(&self, op: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T>,
    {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| AppError::Internal("Database connection lock was poisoned.".into()))?;
        op(&mut guard)
    }
}
