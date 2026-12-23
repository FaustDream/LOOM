//! 双落盘日志：`app.log` 给人读，`app.jsonl` 给机器分析（v2 协议：trace_id / labels）。
//! 单文件超 5MB 轮转，保留 3 份。连续重复行合并为一条带 `repeat` 的汇总。

use crate::app::error::{AppError, ErrorKind, Result};
use crate::app::paths;
use chrono::Local;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const KEEP: u32 = 3;
const ROTATE_CHECK_BYTES: u64 = 64 * 1024;
pub const LOG_SCHEMA_VERSION: u8 = 2;

static TRACE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        }
    }

    pub fn parse_lossy(s: &str) -> Self {
        match s {
            "debug" => Level::Debug,
            "warn" => Level::Warn,
            "error" => Level::Error,
            _ => Level::Info,
        }
    }
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Line {
    #[serde(default = "default_schema")]
    pub schema: u8,
    pub ts: String,
    pub level: Level,
    pub module: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
}

fn default_schema() -> u8 {
    LOG_SCHEMA_VERSION
}

struct Sink {
    level: Level,
    dir: PathBuf,
    text: File,
    json: File,
    text_bytes: u64,
    json_bytes: u64,
}

static SINK: OnceLock<Mutex<Option<Sink>>> = OnceLock::new();
static PENDING: OnceLock<Mutex<Option<(String, Line, u32)>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Sink>> {
    SINK.get_or_init(|| Mutex::new(None))
}

fn pending() -> &'static Mutex<Option<(String, Line, u32)>> {
    PENDING.get_or_init(|| Mutex::new(None))
}

pub fn init(level: Level) -> Result<()> {
    init_at(level, &paths::logs_dir())
}

pub fn init_at(level: Level, dir: &Path) -> Result<()> {
    *pending().lock().unwrap_or_else(|e| e.into_inner()) = None;
    std::fs::create_dir_all(dir).ok();
    let sink = Sink {
        level,
        dir: dir.to_path_buf(),
        text: open_rotating(dir.join("app.log"))?,
        json: open_rotating(dir.join("app.jsonl"))?,
        text_bytes: 0,
        json_bytes: 0,
    };
    *slot()
        .lock()
        .map_err(|_| AppError::new(ErrorKind::Io, "日志锁被污染"))? = Some(sink);
    Ok(())
}

fn next_trace_id() -> String {
    let seq = TRACE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!(
        "tr-{}-{:04x}",
        Local::now().timestamp_millis(),
        seq & 0xffff
    )
}

fn emit(mut line: Line) {
    if line.trace_id.is_none() {
        line.trace_id = Some(next_trace_id());
    }
    if line.labels.is_empty() {
        line.labels.insert("module".into(), line.module.clone());
        if let Some(outcome) = line.outcome.as_deref() {
            line.labels.insert("outcome".into(), outcome.into());
        }
    }
    let mut guard = slot().lock().unwrap_or_else(|e| e.into_inner());
    let Some(sink) = guard.as_mut() else { return };

    let json = serde_json::to_string(&line).unwrap_or_default();
    let json_bytes = (json.len() + 1) as u64;
    let _ = writeln!(sink.json, "{json}");
    sink.json_bytes += json_bytes;
    if sink.json_bytes >= ROTATE_CHECK_BYTES {
        sink.json_bytes = 0;
        if rotated(&sink.json, &sink.dir, "app.jsonl").unwrap_or(false) {
            sink.json = open_rotating(sink.dir.join("app.jsonl")).unwrap_or_else(|_| {
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(sink.dir.join("app-fallback.jsonl"))
                    .expect("兜底日志文件")
            });
        }
    }

    if line.level >= sink.level {
        let ts = Local::now().format("%m-%d %H:%M:%S%.3f");
        let text = format!(
            "{} {} [{}] {}",
            ts,
            line.level.as_str().to_uppercase(),
            line.module,
            line.message
        );
        let text_bytes = (text.len() + 1) as u64;
        let _ = writeln!(sink.text, "{text}");
        sink.text_bytes += text_bytes;
        if sink.text_bytes >= ROTATE_CHECK_BYTES {
            sink.text_bytes = 0;
            if rotated(&sink.text, &sink.dir, "app.log").unwrap_or(false) {
                sink.text = open_rotating(sink.dir.join("app.log")).unwrap_or_else(|_| {
                    OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(sink.dir.join("app-fallback.log"))
                        .expect("兜底日志文件")
                });
            }
        }
    }
}

pub fn log(level: Level, module: &str, message: impl Into<String>) {
    let line = Line {
        schema: LOG_SCHEMA_VERSION,
        ts: Local::now().to_rfc3339(),
        level,
        module: module.to_string(),
        message: message.into(),
        outcome: if level == Level::Error {
            Some("fail".into())
        } else {
            None
        },
        trace_id: None,
        labels: BTreeMap::new(),
        repeat: None,
    };
    let key = format!(
        "{}\u{1}{}\u{1}{}",
        line.level.as_str(),
        line.module,
        line.message
    );
    let mut guard = pending().lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_mut() {
        Some((k, _, count)) if *k == key => {
            *count += 1;
            return;
        }
        _ => {
            let prev = guard.take();
            drop(guard);
            if let Some((_, mut last, count)) = prev
                && count > 1
            {
                last.repeat = Some(count);
                emit(last);
            }
        }
    }
    emit(line.clone());
    *pending().lock().unwrap_or_else(|e| e.into_inner()) = Some((key, line, 1));
}

pub fn flush() {
    let prev = pending().lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some((_, mut last, count)) = prev
        && count > 1
    {
        last.repeat = Some(count);
        emit(last);
    }
}

/// 记一条失败动作，evidence 写入 message 与 outcome 标签。
pub fn fail(module: &str, action: &str, message: impl Into<String>, evidence: impl Into<String>) {
    let message = message.into();
    let evidence = evidence.into();
    let full = if evidence.is_empty() {
        message
    } else {
        format!("{message} · {evidence}")
    };
    let line = Line {
        schema: LOG_SCHEMA_VERSION,
        ts: Local::now().to_rfc3339(),
        level: Level::Error,
        module: module.to_string(),
        message: full,
        outcome: Some("fail".into()),
        trace_id: None,
        labels: BTreeMap::from([("action".into(), action.to_string())]),
        repeat: None,
    };
    *pending().lock().unwrap_or_else(|e| e.into_inner()) = None;
    emit(line);
}

fn open_rotating(path: PathBuf) -> Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| AppError::new(ErrorKind::Io, format!("打开日志失败：{e}")))
}

fn rotated(active: &File, dir: &Path, name: &str) -> Result<bool> {
    if active.metadata()?.len() < MAX_BYTES {
        return Ok(false);
    }
    for i in (1..KEEP).rev() {
        let from = dir.join(format!("{name}.{i}"));
        let to = dir.join(format!("{name}.{}", i + 1));
        if from.exists() {
            let _ = std::fs::rename(from, to);
        }
    }
    let _ = std::fs::rename(dir.join(name), dir.join(format!("{name}.1")));
    Ok(true)
}
