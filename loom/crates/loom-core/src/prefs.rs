//! 本机界面显示偏好：坏值逐项回落默认，不覆盖业务配置 `config.toml`。

use crate::paths::preferences_json;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabKey {
    #[default]
    Logs,
    Orders,
    Catalog,
    Downloader,
    Settings,
}

impl TabKey {
    pub const ALL: [TabKey; 5] = [
        TabKey::Logs,
        TabKey::Orders,
        TabKey::Catalog,
        TabKey::Downloader,
        TabKey::Settings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            TabKey::Logs => "日志",
            TabKey::Orders => "订单归集",
            TabKey::Catalog => "媒体资料库",
            TabKey::Downloader => "媒体下载",
            TabKey::Settings => "设置",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|k| *k == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or(TabKey::Logs)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiPrefs {
    #[serde(default)]
    pub active_tab: TabKey,
    #[serde(default)]
    pub font_large: bool,
    #[serde(default)]
    pub notifications: bool,
    #[serde(default = "default_tab_order")]
    pub tab_order: Vec<TabKey>,
}

fn default_tab_order() -> Vec<TabKey> {
    TabKey::ALL.to_vec()
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            active_tab: TabKey::Logs,
            font_large: false,
            notifications: true,
            tab_order: default_tab_order(),
        }
    }
}

impl UiPrefs {
    pub fn load() -> Self {
        let Ok(raw) = std::fs::read_to_string(preferences_json()) else {
            return Self::default();
        };
        let Ok(mut prefs) = serde_json::from_str::<Self>(&raw) else {
            return Self::default();
        };
        // 去重、补齐缺失项、剔除未知项：坏数据不会让导航缺页
        let mut order: Vec<TabKey> = Vec::with_capacity(TabKey::ALL.len());
        for key in prefs.tab_order.drain(..) {
            if !order.contains(&key) {
                order.push(key);
            }
        }
        for key in TabKey::ALL {
            if !order.contains(&key) {
                order.push(key);
            }
        }
        prefs.tab_order = order;
        prefs
    }

    pub fn save(&self) {
        let path = preferences_json();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }
}
