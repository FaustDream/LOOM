//! 应用配置：`data/config.toml` 是全局配置的唯一真源。
//! 只保留 LOOM 实际使用的四段；旧配置里其它段由 serde 忽略，读存量文件不会报错。

use crate::app::error::{AppError, ErrorKind, Result};
use crate::app::{fsx, paths};
use serde::{Deserialize, Serialize};
use std::sync::RwLock;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogConfig {
    pub enabled: bool,
    pub sync_interval_min: u64,
    pub detail_interval_hours: u64,
    pub full_check_days: u64,
    pub hot_interval_min: u64,
    pub hot_max_pages: u32,
    pub history_days: u32,
    pub future_days: u32,
    pub max_pages_per_job: u32,
    pub retry_count: u32,
    pub retry_delay_ms: u64,
    pub request_gap_ms: u64,
    pub countries: Vec<String>,
    pub source_timeout_secs: u64,
}

impl Default for CatalogConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            sync_interval_min: 180,
            detail_interval_hours: 24,
            full_check_days: 7,
            hot_interval_min: 15,
            hot_max_pages: 6,
            history_days: 7,
            future_days: 7,
            max_pages_per_job: 128,
            retry_count: 2,
            retry_delay_ms: 1500,
            request_gap_ms: 700,
            source_timeout_secs: 600,
            countries: [
                "CN", "JP", "KR", "US", "GB", "TH", "HK", "TW", "FR", "DE", "ES", "IT", "AU", "CA",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    #[default]
    System,
    Direct,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkConfig {
    pub timeout_secs: u64,
    pub get_retry: u32,
    pub proxy_mode: ProxyMode,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            timeout_secs: 15,
            get_retry: 1,
            proxy_mode: ProxyMode::System,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrdersConfig {
    pub years: u32,
    pub page_delay_ms: u64,
    pub request_timeout_secs: u64,
    pub page_timeout_secs: u64,
    pub max_pages: u32,
    pub session_ready_timeout_secs: u64,
    pub qr_ttl_secs: u64,
    pub poll_interval_ms: u64,
    pub page_size: u32,
}

impl Default for OrdersConfig {
    fn default() -> Self {
        Self {
            years: 5,
            page_delay_ms: 600,
            request_timeout_secs: 20,
            page_timeout_secs: 30,
            max_pages: 200,
            session_ready_timeout_secs: 30,
            qr_ttl_secs: 150,
            poll_interval_ms: 2000,
            page_size: 30,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseAction {
    #[default]
    Tray,
    Exit,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    pub close_action: CloseAction,
    pub start_minimized: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub network: NetworkConfig,
    pub catalog: CatalogConfig,
    pub orders: OrdersConfig,
    pub window: WindowConfig,
}

const HEADER: &str = "\
# LOOM 应用配置（data/config.toml）
# 改这个文件后重启生效；缺字段一律使用内置默认。
\n";

const TEMPLATE: &str = "\
[network]
timeout_secs = 15
get_retry = 1
proxy_mode = \"system\"

[catalog]
enabled = true
sync_interval_min = 180
detail_interval_hours = 24
full_check_days = 7
hot_interval_min = 15
hot_max_pages = 6
history_days = 7
future_days = 7
max_pages_per_job = 128
retry_count = 2
retry_delay_ms = 1500
request_gap_ms = 700
source_timeout_secs = 600
countries = [\"CN\", \"JP\", \"KR\", \"US\", \"GB\", \"TH\", \"HK\", \"TW\", \"FR\", \"DE\", \"ES\", \"IT\", \"AU\", \"CA\"]

[orders]
years = 5
page_delay_ms = 600
request_timeout_secs = 20
page_timeout_secs = 30
max_pages = 200
session_ready_timeout_secs = 30
qr_ttl_secs = 150
poll_interval_ms = 2000
page_size = 30

[window]
close_action = \"tray\"
start_minimized = false
";

static CONFIG: RwLock<Option<AppConfig>> = RwLock::new(None);

pub fn get() -> AppConfig {
    CONFIG
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_default()
}

pub fn store(config: AppConfig) -> Result<()> {
    *CONFIG
        .write()
        .map_err(|e| AppError::new(ErrorKind::Io, format!("配置锁损坏：{e}")))? =
        Some(config.clone());
    write_file(&config)
}

/// 启动时加载；解析失败记日志、用默认值，不阻断启动。
pub fn init() -> AppConfig {
    let path = paths::data_dir().join("config.toml");
    let config = match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<AppConfig>(&text) {
            Ok(config) => config,
            Err(e) => {
                crate::app::log::log(
                    crate::app::log::Level::Warn,
                    "config",
                    format!("config.toml 解析失败（{e}），已用默认值；修好文件后重启即可"),
                );
                AppConfig::default()
            }
        },
        Err(_) => {
            let _ = fsx::write_atomic(&path, TEMPLATE.as_bytes());
            AppConfig::default()
        }
    };
    if let Ok(mut guard) = CONFIG.write() {
        *guard = Some(config.clone());
    }
    config
}

fn write_file(config: &AppConfig) -> Result<()> {
    let path = paths::data_dir().join("config.toml");
    let body = toml::to_string_pretty(config)
        .map_err(|e| AppError::new(ErrorKind::Invalid, format!("配置序列化失败：{e}")))?;
    std::fs::create_dir_all(paths::data_dir())
        .map_err(|e| AppError::new(ErrorKind::Io, format!("创建数据目录失败：{e}")))?;
    fsx::write_atomic(&path, format!("{HEADER}{body}").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let config: AppConfig = toml::from_str("[network]\ntimeout_secs = 42").unwrap();
        assert_eq!(config.network.timeout_secs, 42);
        assert_eq!(config.network.get_retry, 1);
        assert_eq!(config.catalog.sync_interval_min, 180);
    }

    #[test]
    fn legacy_sections_are_ignored() {
        let config: AppConfig =
            toml::from_str("[checkin]\nmax_concurrent = 9\n[accounts]\nscan_on_startup = true")
                .unwrap();
        assert_eq!(config.network.timeout_secs, 15);
    }

    #[test]
    fn proxy_mode_defaults_to_system_and_direct_overrides() {
        let missing: AppConfig = toml::from_str("").unwrap();
        assert_eq!(missing.network.proxy_mode, ProxyMode::System);
        let direct: AppConfig = toml::from_str("[network]\nproxy_mode = \"direct\"").unwrap();
        assert_eq!(direct.network.proxy_mode, ProxyMode::Direct);
    }

    #[test]
    fn template_parses_and_matches_defaults() {
        let parsed: AppConfig = toml::from_str(TEMPLATE).unwrap();
        assert_eq!(parsed, AppConfig::default(), "模板值必须与内置默认一致");
    }
}
