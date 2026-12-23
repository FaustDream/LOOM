//! LOOM 业务核心：纯 Rust，不依赖 GPUI，可独立测试。
//! 所有数据访问、采集、格式化与统计逻辑都在这里。

pub mod app;
pub mod log;
pub mod orders;
pub mod paths;
pub mod prefs;
pub mod single_instance;
pub mod theme;
