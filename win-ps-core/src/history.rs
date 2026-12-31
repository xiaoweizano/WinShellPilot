//! 命令历史持久化（SQLite，design 决定）。
//!
//! 按标签页会话组织：每条记录带 `session_id`；库文件放用户数据目录的
//! 应用专属文件夹（与 ui-setup 用户数据目录决定一致），与安装目录分离。

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use crate::error::{CoreError, Result};

/// 命令来源标记（S8：AI 与手输同规则，来源仅作记录）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandSource {
    User,
    Ai,
}

impl CommandSource {
    pub fn as_str(self) -> &'static str {
        match self {
            CommandSource::User => "user",
            CommandSource::Ai => "ai",
        }
    }

    pub fn from_str(s: &str) -> Result<Self> {
        match s {
            "user" => Ok(CommandSource::User),
            "ai" => Ok(CommandSource::Ai),
            other => Err(CoreError::InvalidRequest(format!("未知命令来源：{other}"))),
        }
    }
}

/// 执行状态（S11：被中止的命令以「已中止」状态记录）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionStatus {
    Completed,
    Aborted,
}

impl ExecutionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ExecutionStatus::Completed => "completed",
            ExecutionStatus::Aborted => "aborted",
        }
    }

    pub fn from_str(s: &str) -> Result<Self> {
        match s {
            "completed" => Ok(ExecutionStatus::Completed),
            "aborted" => Ok(ExecutionStatus::Aborted),
            other => Err(CoreError::InvalidRequest(format!("未知执行状态：{other}"))),
        }
    }
}

/// 写入一条历史记录所需的字段。
#[derive(Debug, Clone)]
pub struct NewHistoryEntry {
    pub session_id: String,
    pub command: String,
    /// 进程退出码；被中止时为 `None`。
    pub exit_code: Option<i32>,
    pub source: CommandSource,
    pub status: ExecutionStatus,
}

/// 一条查询到的历史记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: i64,
    pub session_id: String,
    /// 写入时间（Unix 秒）。
    pub ts: i64,
    pub command: String,
    pub exit_code: Option<i32>,
    pub source: CommandSource,
    pub status: ExecutionStatus,
}

/// 历史存储：单连接串行访问（多会话并发执行共享）。
pub struct HistoryStore {
    conn: Mutex<Connection>,
}

impl HistoryStore {
    /// 打开（必要时创建）指定路径的历史库。
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS history (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id  TEXT    NOT NULL,
                ts          INTEGER NOT NULL,
                command     TEXT    NOT NULL,
                exit_code   INTEGER,
                source      TEXT    NOT NULL,
                status      TEXT    NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_history_session ON history(session_id, id);
            CREATE TABLE IF NOT EXISTS signature_cache (
                name       TEXT PRIMARY KEY,
                updated_at INTEGER NOT NULL,
                output     TEXT NOT NULL
            );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// 默认库文件位置：`%APPDATA%\WinShellPilot\history.db`（用户数据目录的
    /// 应用专属文件夹；生产入口；定位规则统一在 `crate::paths`）。
    pub fn default_db_path() -> Option<PathBuf> {
        crate::paths::app_data_file("history.db")
    }

    /// 生产入口：默认路径打开；路径不可得时返回错误。
    pub fn open_default() -> Result<Self> {
        let path = Self::default_db_path().ok_or_else(|| {
            CoreError::InvalidRequest("无法定位用户数据目录（APPDATA）".into())
        })?;
        Self::open(&path)
    }

    /// 写入一条历史记录，返回记录 id。
    pub fn record(&self, entry: &NewHistoryEntry) -> Result<i64> {
        if entry.command.trim().is_empty() {
            return Err(CoreError::InvalidRequest("历史记录命令文本为空".into()));
        }
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or_default();
        let conn = self.conn.lock().expect("history lock");
        conn.execute(
            "INSERT INTO history (session_id, ts, command, exit_code, source, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                entry.session_id,
                ts,
                entry.command,
                entry.exit_code,
                entry.source.as_str(),
                entry.status.as_str(),
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// 清空全部标签会话的命令历史（全库范围，S12）。
    ///
    /// 只清历史表，签名缓存不受影响；清空时仍在执行的命令完成后按
    /// 清空后的新历史写入（单连接串行化保证）。
    pub fn clear_all(&self) -> Result<()> {
        let conn = self.conn.lock().expect("history lock");
        conn.execute("DELETE FROM history", [])?;
        Ok(())
    }

    /// 更新（或插入）一条签名缓存（内部探测专用，spec：只写签名缓存）。
    pub fn signature_upsert(&self, name: &str, output: &str) -> Result<()> {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or_default();
        let conn = self.conn.lock().expect("history lock");
        conn.execute(
            "INSERT INTO signature_cache (name, updated_at, output) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET updated_at = excluded.updated_at, output = excluded.output",
            rusqlite::params![name, ts, output],
        )?;
        Ok(())
    }

    /// 查一条签名缓存的探测输出；未缓存返回 `None`。
    pub fn signature_lookup(&self, name: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().expect("history lock");
        let mut stmt = conn.prepare("SELECT output FROM signature_cache WHERE name = ?1")?;
        let mut rows = stmt.query_map(rusqlite::params![name], |row| row.get::<_, String>(0))?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// 按命令名前缀读签名缓存的探测输出（提示候选毫秒级查询用，不触发探测）。
    ///
    /// 前缀里的 LIKE 通配字符（`%`、`_`）与转义符（`\`）先转义再拼 `prefix%`
    /// （`ESCAPE '\'`），避免命令名前缀被当成通配模式；结果按命令名排序，
    /// 最多 `limit` 条。
    pub fn signature_outputs_with_prefix(&self, prefix: &str, limit: usize) -> Result<Vec<String>> {
        let escaped = prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("{escaped}%");
        let limit = i64::try_from(limit.max(1)).unwrap_or(i64::MAX);
        let conn = self.conn.lock().expect("history lock");
        let mut stmt = conn.prepare(
            "SELECT output FROM signature_cache WHERE name LIKE ?1 ESCAPE '\\' ORDER BY name LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![pattern, limit], |row| {
            row.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 查询最近记录（最新在前）。
    ///
    /// `session_id` 为 `Some` 时只查该标签页会话；`None` 查全库。
    pub fn recent(&self, session_id: Option<&str>, limit: u32) -> Result<Vec<HistoryEntry>> {
        let conn = self.conn.lock().expect("history lock");
        let limit = limit.max(1);
        let entries = match session_id {
            Some(sid) => {
                let mut stmt = conn.prepare(
                    "SELECT id, session_id, ts, command, exit_code, source, status
                     FROM history WHERE session_id = ?1
                     ORDER BY id DESC LIMIT ?2",
                )?;
                let rows = stmt.query_map(rusqlite::params![sid, limit], map_row)?;
                rows_to_vec(rows)?
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, session_id, ts, command, exit_code, source, status
                     FROM history
                     ORDER BY id DESC LIMIT ?1",
                )?;
                let rows = stmt.query_map(rusqlite::params![limit], map_row)?;
                rows_to_vec(rows)?
            }
        };
        Ok(entries)
    }
}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    Ok(HistoryEntry {
        id: row.get(0)?,
        session_id: row.get(1)?,
        ts: row.get(2)?,
        command: row.get(3)?,
        exit_code: row.get(4)?,
        source: CommandSource::from_str(&row.get::<_, String>(5)?)
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e)))?,
        status: ExecutionStatus::from_str(&row.get::<_, String>(6)?)
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e)))?,
    })
}

fn rows_to_vec(
    rows: rusqlite::MappedRows<'_, impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry>>,
) -> rusqlite::Result<Vec<HistoryEntry>> {
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}
