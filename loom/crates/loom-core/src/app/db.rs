//! 应用数据库 `data/app.db`：1 写连接 + 1 读连接，WAL 读写分离。
//! LOOM 只建 `kv`、`schema_meta` 与媒体资料库表；存量库里的旧表一律不 drop、不改。

use crate::app::error::{AppError, ErrorKind, Result};
use crate::app::paths;
use rusqlite::Connection;
use std::cell::Cell;
use std::sync::Mutex;

const SCHEMA_VERSION: u32 = 6;

pub struct Db {
    write: Mutex<Connection>,
    read: Mutex<Connection>,
}

thread_local! {
    static READ_BUSY: Cell<bool> = const { Cell::new(false) };
    static WRITE_BUSY: Cell<bool> = const { Cell::new(false) };
}

struct ReentryGuard {
    slot: &'static std::thread::LocalKey<Cell<bool>>,
    prev: bool,
}

impl ReentryGuard {
    fn enter(slot: &'static std::thread::LocalKey<Cell<bool>>) -> (bool, Self) {
        let prev = slot.with(|cell| cell.replace(true));
        (prev, Self { slot, prev })
    }
}

impl Drop for ReentryGuard {
    fn drop(&mut self) {
        self.slot.with(|cell| cell.set(self.prev));
    }
}

fn warn_reentrant(which: &str) {
    tracing::warn!("Db::{which} 重入：非重入 Mutex，闭包内不可再次调用 {which}");
}

impl Db {
    pub fn open() -> Result<Self> {
        Self::open_at(&paths::app_db())
    }

    /// 测试用：直接指定库路径，不读全局 data_dir，避免用例之间互相踩。
    pub fn open_at(path: &std::path::Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let write = open_conn(path)?;
        let read = open_conn(path)?;
        let db = Self {
            write: Mutex::new(write),
            read: Mutex::new(read),
        };
        db.bootstrap()?;
        Ok(db)
    }

    fn bootstrap(&self) -> Result<()> {
        self.write(|conn| {
            conn.execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA foreign_keys=ON;
                 CREATE TABLE IF NOT EXISTS kv (
                     key        TEXT PRIMARY KEY,
                     value      TEXT NOT NULL,
                     updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS schema_meta (
                     version       INTEGER NOT NULL,
                     migrated_from TEXT,
                     migrated_at   INTEGER
                 );",
            )?;
            crate::app::catalog::store::bootstrap(conn)?;
            let count: i64 =
                conn.query_row("SELECT COUNT(*) FROM schema_meta", [], |r| r.get(0))?;
            if count == 0 {
                conn.execute(
                    "INSERT INTO schema_meta(version) VALUES (?1)",
                    [SCHEMA_VERSION],
                )?;
            } else {
                let stored: i64 =
                    conn.query_row("SELECT MAX(version) FROM schema_meta", [], |r| r.get(0))?;
                if stored > SCHEMA_VERSION as i64 {
                    return Err(AppError::new(
                        ErrorKind::Sqlite,
                        format!("库 schema 版本比程序新：库是 v{stored}，程序是 v{SCHEMA_VERSION}"),
                    ));
                }
                if stored < SCHEMA_VERSION as i64 {
                    conn.execute("UPDATE schema_meta SET version = ?1", [SCHEMA_VERSION])?;
                }
            }
            Ok(())
        })
    }

    pub fn write<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let (reentrant, _guard) = ReentryGuard::enter(&WRITE_BUSY);
        if reentrant {
            warn_reentrant("write");
        }
        let guard = self.write.lock().map_err(|_| poisoned())?;
        f(&guard)
    }

    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let (reentrant, _guard) = ReentryGuard::enter(&READ_BUSY);
        if reentrant {
            warn_reentrant("read");
        }
        let guard = self.read.lock().map_err(|_| poisoned())?;
        f(&guard)
    }

    pub fn kv_get(&self, key: &str) -> Result<Option<String>> {
        self.read(|conn| {
            let mut stmt = conn.prepare("SELECT value FROM kv WHERE key = ?1")?;
            let mut rows = stmt.query([key])?;
            match rows.next()? {
                Some(row) => Ok(Some(row.get(0)?)),
                None => Ok(None),
            }
        })
    }

    pub fn kv_set(&self, key: &str, value: &str) -> Result<()> {
        let now = crate::app::timeutil::now_ms();
        self.write(|conn| {
            conn.execute(
                "INSERT INTO kv(key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value,
                                                updated_at = excluded.updated_at",
                rusqlite::params![key, value, now],
            )?;
            Ok(())
        })
    }

    pub fn kv_delete(&self, key: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM kv WHERE key = ?1", [key])?;
            Ok(())
        })
    }

    pub fn kv_entries(&self) -> Result<Vec<(String, String)>> {
        self.read(|conn| {
            let mut stmt = conn.prepare("SELECT key, value FROM kv ORDER BY key")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn schema_version(&self) -> Result<u32> {
        self.read(|conn| {
            let version: u32 =
                conn.query_row("SELECT version FROM schema_meta LIMIT 1", [], |r| r.get(0))?;
            Ok(version)
        })
    }
}

fn open_conn(path: &std::path::Path) -> Result<Connection> {
    let conn = Connection::open(path)
        .map_err(|e| AppError::new(ErrorKind::Sqlite, format!("打开数据库失败：{e}")))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
    )?;
    Ok(conn)
}

fn poisoned() -> AppError {
    AppError::new(ErrorKind::Sqlite, "数据库锁被污染（上一次操作 panic 过）")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kv_roundtrip_and_schema_version() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Db::open_at(&dir.path().join("app.db")).unwrap();

        assert_eq!(db.kv_get("nope").unwrap(), None);
        db.kv_set("theme", "dark").unwrap();
        assert_eq!(db.kv_get("theme").unwrap().as_deref(), Some("dark"));
        db.kv_set("theme", "light").unwrap();
        assert_eq!(
            db.kv_get("theme").unwrap().as_deref(),
            Some("light"),
            "kv_set 必须是 upsert"
        );
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    }
}
