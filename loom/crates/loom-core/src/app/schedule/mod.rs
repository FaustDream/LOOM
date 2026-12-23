//! 定时任务：LOOM 仅保留「媒体资料库采集」一种自动动作，按类型一条。
//!
//! 存 kv（`schedules`）而非新表：几十行配置不值得加一次数据库迁移。
//! 触发方式三种：每天固定时刻、每隔 N 分钟、启动时。
//! 读取旧配置时**按 action 白名单过滤**，不能因一条已下线动作导致整份 JSON
//! 反序列化失败而 seed 重置，否则用户原有的资料库采集规则会丢。

use crate::app::db::Db;
use crate::app::error::{AppError, ErrorKind, Result};
use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};

const KV_KEY: &str = "schedules";
static CONFIG_LOCK: Mutex<()> = Mutex::new(());
static CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();
static PROCESS_START: OnceLock<DateTime<Local>> = OnceLock::new();

fn process_start() -> &'static DateTime<Local> {
    PROCESS_START.get_or_init(Local::now)
}

pub async fn changed() {
    CHANGED.notified().await;
}

pub fn notify_changed() {
    CHANGED.notify_one();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleAction {
    /// 资料库采集：按来源分页拉公开元数据（不绑账号）
    CatalogSync,
}

impl ScheduleAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::CatalogSync => "资料库采集",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::CatalogSync => "catalog_sync",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::CatalogSync => "catalog",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    /// 每天 `at`（`HH:mm`）触发一次
    Daily,
    /// 每隔 `minutes`（分钟，整小时用 `hours`）触发一次
    Every,
    /// 每次进程启动时触发一次
    Startup,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    pub action: ScheduleAction,
    pub kind: RuleKind,
    /// `kind = daily` 时的触发时刻，`HH:mm`
    pub at: Option<String>,
    /// `kind = every` 时的间隔小时数
    pub hours: Option<u32>,
    /// `kind = every` 时的间隔分钟数（优先于 `hours`）
    #[serde(default)]
    pub minutes: Option<u32>,
    pub enabled: bool,
    /// 上次真正跑起来的时刻（RFC3339）
    pub last_run: Option<String>,
    /// 首次间隔锚点
    #[serde(default)]
    pub created_at: Option<String>,
}

impl Schedule {
    pub fn rule_text(&self) -> String {
        match self.kind {
            RuleKind::Daily => format!("每天 {}", self.at.as_deref().unwrap_or("--:--")),
            RuleKind::Every => match self.interval_minutes() {
                Some(m) if m >= 60 && m % 60 == 0 => format!("每 {} 小时", m / 60),
                Some(m) => format!("每 {m} 分钟"),
                None => "每隔 --".into(),
            },
            RuleKind::Startup => "启动时".into(),
        }
    }

    fn interval_minutes(&self) -> Option<i64> {
        match (self.minutes, self.hours) {
            (Some(m), _) if m > 0 => Some(m as i64),
            (_, Some(h)) if h > 0 => Some(h as i64 * 60),
            _ => None,
        }
    }

    pub fn next_run(&self, now: DateTime<Local>) -> Option<DateTime<Local>> {
        if !self.enabled {
            return None;
        }
        match self.kind {
            RuleKind::Daily => {
                let slot = self.daily_slot(now)?;
                if slot > now {
                    Some(slot)
                } else {
                    Local
                        .from_local_datetime(
                            &(now.date_naive() + Duration::days(1)).and_time(slot.time()),
                        )
                        .single()
                }
            }
            RuleKind::Every => Some(self.anchor(now) + Duration::minutes(self.interval_minutes()?)),
            RuleKind::Startup => None,
        }
    }

    /// 每天固定时刻带补跑：过了点但今天还没跑过就算 due。
    pub fn due(&self, now: DateTime<Local>) -> bool {
        if !self.enabled {
            return false;
        }
        match self.kind {
            RuleKind::Daily => match self.daily_slot(now) {
                Some(slot) => now >= slot && !self.ran_today(now),
                None => false,
            },
            RuleKind::Every => self.next_run(now).is_some_and(|at| at <= now),
            RuleKind::Startup => self
                .last_run
                .as_deref()
                .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
                .map(|at| at.with_timezone(&Local) < *process_start())
                .unwrap_or(true),
        }
    }

    fn daily_slot(&self, now: DateTime<Local>) -> Option<DateTime<Local>> {
        let at = NaiveTime::parse_from_str(self.at.as_deref()?, "%H:%M").ok()?;
        Local
            .from_local_datetime(&now.date_naive().and_time(at))
            .single()
    }

    fn anchor(&self, now: DateTime<Local>) -> DateTime<Local> {
        self.last_run
            .as_deref()
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .or_else(|| {
                self.created_at
                    .as_deref()
                    .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            })
            .map(|at| at.with_timezone(&Local))
            .unwrap_or(now)
    }

    fn ran_today(&self, now: DateTime<Local>) -> bool {
        self.last_run
            .as_deref()
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map(|at| at.with_timezone(&Local).date_naive() == now.date_naive())
            .unwrap_or(false)
    }

    fn normalize(mut self, now: DateTime<Local>) -> Result<Self> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            self.name = self.action.label().to_string();
        }
        match self.kind {
            RuleKind::Daily => {
                let at = self.at.as_deref().unwrap_or("").trim().to_string();
                NaiveTime::parse_from_str(&at, "%H:%M").map_err(|_| {
                    AppError::new(ErrorKind::Invalid, "时刻要写成 HH:mm，例如 08:30")
                })?;
                self.at = Some(at);
                self.hours = None;
                self.minutes = None;
            }
            RuleKind::Every => {
                let minutes = match (
                    self.minutes.filter(|m| *m > 0),
                    self.hours.filter(|h| *h > 0),
                ) {
                    (Some(m), _) => m,
                    (None, Some(h)) => h.saturating_mul(60),
                    (None, None) => 0,
                };
                if minutes == 0 || minutes > 24 * 60 * 7 {
                    return Err(AppError::new(
                        ErrorKind::Invalid,
                        "间隔要在 1 分钟到 10080 分钟（7 天）之间",
                    ));
                }
                self.minutes = Some(minutes);
                self.hours = if minutes % 60 == 0 {
                    Some(minutes / 60)
                } else {
                    None
                };
                self.at = None;
            }
            RuleKind::Startup => {
                self.at = None;
                self.hours = None;
                self.minutes = None;
            }
        }
        if self.id.trim().is_empty() {
            self.id = format!("{}-{}", self.action.key(), now.format("%Y%m%d%H%M%S"));
        }
        if self.created_at.is_none() {
            self.created_at = Some(now.to_rfc3339());
        }
        Ok(self)
    }
}

/// 解析旧配置：只保留仍在白名单里的动作，丢弃已下线动作并标记需要回写清理。
fn parse_schedules(text: &str) -> (Option<Vec<Schedule>>, bool) {
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(text) else {
        return (None, false);
    };
    let mut dropped = false;
    if let Some(items) = value.as_array_mut() {
        let before = items.len();
        items.retain(|item| {
            matches!(
                item.get("action").and_then(|a| a.as_str()),
                Some("catalog_sync")
            )
        });
        dropped = items.len() != before;
    }
    (serde_json::from_value::<Vec<Schedule>>(value).ok(), dropped)
}

fn default_task(action: ScheduleAction, now: DateTime<Local>) -> Schedule {
    let cfg = crate::app::config::get();
    let minutes = match action {
        ScheduleAction::CatalogSync => cfg.catalog.sync_interval_min.clamp(30, 10_080) as u32,
    };
    let created_at = if action == ScheduleAction::CatalogSync {
        now - Duration::minutes(i64::from(minutes))
    } else {
        now
    };
    Schedule {
        id: action.key().to_string(),
        name: action.label().to_string(),
        action,
        kind: RuleKind::Every,
        at: None,
        hours: minutes
            .checked_div(60)
            .filter(|_| minutes.is_multiple_of(60)),
        minutes: Some(minutes),
        enabled: true,
        last_run: None,
        created_at: Some(created_at.to_rfc3339()),
    }
}

fn seed(now: DateTime<Local>) -> Vec<Schedule> {
    vec![default_task(ScheduleAction::CatalogSync, now)]
}

fn load(db: &Db, now: DateTime<Local>) -> Result<Vec<Schedule>> {
    let mut dirty = false;
    let mut list = match db.kv_get(KV_KEY)? {
        Some(text) => {
            let (parsed, dropped) = parse_schedules(&text);
            dirty |= dropped;
            match parsed {
                Some(list) => list,
                None => {
                    crate::app::log::log(
                        crate::app::log::Level::Warn,
                        "schedule",
                        "定时任务配置解析失败，已重置为默认",
                    );
                    dirty = true;
                    seed(now)
                }
            }
        }
        None => {
            dirty = true;
            seed(now)
        }
    };
    if !list.iter().any(|s| s.action == ScheduleAction::CatalogSync) {
        list.push(default_task(ScheduleAction::CatalogSync, now));
        dirty = true;
    }
    for task in &mut list {
        if task.created_at.is_none() {
            task.created_at = Some(now.to_rfc3339());
            dirty = true;
        }
    }
    if dirty {
        save_all(db, &list)?;
        CHANGED.notify_one();
    }
    Ok(list)
}

fn save_all(db: &Db, list: &[Schedule]) -> Result<()> {
    let text = serde_json::to_string(list)
        .map_err(|e| AppError::new(ErrorKind::Invalid, format!("序列化定时任务失败：{e}")))?;
    crate::app::config_history::capture(db, KV_KEY, Some(&text))?;
    db.kv_set(KV_KEY, &text)
}

pub fn list(db: &Db) -> Result<Vec<Schedule>> {
    let _guard = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    load(db, Local::now())
}

pub fn save(db: &Db, input: Schedule) -> Result<Schedule> {
    let _guard = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let now = Local::now();
    let mut list = load(db, now)?;
    let mut input = input;
    if let Some(existing) = list.iter().find(|s| s.id == input.id) {
        input.last_run = existing.last_run.clone();
        input.created_at = existing.created_at.clone();
    } else {
        input.last_run = None;
        input.created_at = Some(now.to_rfc3339());
    }
    let schedule = input.normalize(now)?;
    match list.iter_mut().find(|item| item.id == schedule.id) {
        Some(existing) => *existing = schedule.clone(),
        None => list.push(schedule.clone()),
    }
    save_all(db, &list)?;
    CHANGED.notify_one();
    crate::app::log::log(
        crate::app::log::Level::Info,
        "schedule",
        format!(
            "定时任务已保存：{} · {}",
            schedule.name,
            schedule.rule_text()
        ),
    );
    Ok(schedule)
}

pub fn delete(db: &Db, id: &str) -> Result<()> {
    let _guard = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load(db, Local::now())?;
    let Some(index) = list.iter().position(|item| item.id == id) else {
        return Err(AppError::new(ErrorKind::Invalid, "这条定时任务不存在"));
    };
    let removed = list.remove(index);
    save_all(db, &list)?;
    CHANGED.notify_one();
    crate::app::log::log(
        crate::app::log::Level::Info,
        "schedule",
        format!("定时任务已删除：{}", removed.name),
    );
    Ok(())
}

/// 必须在真正执行前写入，避免执行期间重复触发。
pub fn mark_ran(db: &Db, id: &str) -> Result<Option<Schedule>> {
    let _guard = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let result = mark(db, id, Local::now(), false)?;
    CHANGED.notify_one();
    Ok(result)
}

pub fn take_due(db: &Db, id: &str, now: DateTime<Local>) -> Result<Option<Schedule>> {
    let _guard = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    mark(db, id, now, true)
}

fn mark(db: &Db, id: &str, now: DateTime<Local>, only_due: bool) -> Result<Option<Schedule>> {
    let mut list = load(db, now)?;
    let Some(item) = list.iter_mut().find(|item| item.id == id) else {
        return Ok(None);
    };
    if only_due && !item.due(now) {
        return Ok(None);
    }
    item.last_run = Some(now.to_rfc3339());
    let snapshot = item.clone();
    save_all(db, &list)?;
    Ok(Some(snapshot))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_actions_are_dropped_without_resetting() {
        let old = r#"[
            {"id":"checkin","name":"签到","action":"checkin_round","kind":"daily","at":"08:30","hours":null,"minutes":null,"enabled":true,"last_run":null},
            {"id":"catalog","name":"资料库采集","action":"catalog_sync","kind":"every","at":null,"hours":2,"minutes":120,"enabled":false,"last_run":null}
        ]"#;
        let (parsed, dropped) = parse_schedules(old);
        assert!(dropped);
        let list = parsed.expect("旧配置不能让整体解析失败");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].action, ScheduleAction::CatalogSync);
        assert!(!list[0].enabled);
        assert_eq!(list[0].rule_text(), "每 2 小时");
    }
}
