//! 数据目录约定：沿用既有 `data/`，不迁移、不删除任何运行期数据与备份。

use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("LOOM_DATA_DIR") {
        return PathBuf::from(dir);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.join("data")))
        .unwrap_or_else(|| PathBuf::from("data"))
}

pub fn app_db() -> PathBuf {
    data_dir().join("app.db")
}

pub fn orders_db() -> PathBuf {
    data_dir().join("orders.db")
}

pub fn config_toml() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn preferences_json() -> PathBuf {
    data_dir().join("preferences.json")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}
