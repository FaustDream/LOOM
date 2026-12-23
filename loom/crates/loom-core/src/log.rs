//! 日志读取、筛选、统计与保存视图：对应原 `app/log.rs` 的 v2 协议
//! 与前端 `capabilities/logs` 的纯计算，UI 线程只消费这里产出的快照。

use crate::paths::logs_dir;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA_V2: u32 = 2;
/// 单次查询最多回读的字节数，避免一次把整个长跑日志读进内存。
const MAX_READ_BYTES: u64 = 24 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogLine {
    pub ts: String,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub module: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub evidence: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

impl LogLine {
    pub fn is_error(&self) -> bool {
        self.level == "error" || self.outcome.as_deref() == Some("fail")
    }

    pub fn is_warn(&self) -> bool {
        self.level == "warn"
    }

    pub fn is_alert(&self) -> bool {
        self.is_error() || self.is_warn()
    }
}

#[derive(Debug, Clone, Default)]
pub struct LogFilter {
    pub query: Option<String>,
    pub level: Option<String>,
    pub module: Option<String>,
    pub outcome: Option<String>,
    pub label: Option<String>,
    pub trace: Option<String>,
    pub limit: usize,
    /// 是否展示成功行；默认折叠连续成功行，异常始终保留。
    pub show_ok: bool,
}

impl LogFilter {
    pub const DEFAULT_LIMIT: usize = 300;

    pub fn matches(&self, line: &LogLine) -> bool {
        if let Some(level) = &self.level
            && !line.level.eq_ignore_ascii_case(level)
        {
            return false;
        }
        if let Some(module) = &self.module
            && line.module != *module
        {
            return false;
        }
        if let Some(outcome) = &self.outcome
            && line.outcome.as_deref() != Some(outcome.as_str())
        {
            return false;
        }
        if let Some(trace) = &self.trace
            && line.trace_id.as_deref() != Some(trace.as_str())
        {
            return false;
        }
        if let Some(label) = &self.label
            && !matches_label(line, label)
        {
            return false;
        }
        if let Some(q) = &self.query {
            let q = q.trim().to_lowercase();
            if !q.is_empty() {
                let hay = [
                    line.message.as_str(),
                    line.subject_or_evidence(),
                    line.action.as_deref().unwrap_or(""),
                    line.module.as_str(),
                    line.trace_id.as_deref().unwrap_or(""),
                ]
                .join(" ")
                .to_lowercase();
                // 多词 AND，与原 logs/page.tsx 关键词口径一致
                if !q.split_whitespace().all(|word| hay.contains(word)) {
                    return false;
                }
            }
        }
        true
    }

    pub fn effective_limit(&self) -> usize {
        if self.limit == 0 {
            Self::DEFAULT_LIMIT
        } else {
            self.limit.clamp(1, 5000)
        }
    }
}

impl LogLine {
    fn subject_or_evidence(&self) -> &str {
        self.evidence.as_deref().unwrap_or("")
    }
}

/// 解析 `key=value` 标签；值带引号或空白时也能吃下。
pub fn parse_label(text: &str) -> Option<(&str, &str)> {
    let (k, v) = text.trim().split_once('=')?;
    let k = k.trim();
    let v = v.trim().trim_matches('"');
    if k.is_empty() || v.is_empty() {
        return None;
    }
    Some((k, v))
}

pub fn labels_of(line: &LogLine) -> Vec<String> {
    if !line.labels.is_empty() {
        return line
            .labels
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
    }
    // 旧行缺 labels 时按同口径推导，与 logs/observability.ts 一致
    let mut out = Vec::new();
    if !line.module.is_empty() {
        out.push(format!("module={}", line.module));
    }
    if let Some(action) = &line.action {
        out.push(format!("action={action}"));
    }
    if let Some(outcome) = &line.outcome {
        out.push(format!("outcome={outcome}"));
    }
    out
}

pub fn matches_label(line: &LogLine, expr: &str) -> bool {
    let Some((key, value)) = parse_label(expr) else {
        return false;
    };
    if let Some(v) = line.labels.get(key) {
        return v == value;
    }
    labels_of(line).iter().any(|item| item == expr)
}

pub fn trace_of(line: &LogLine) -> Option<&str> {
    line.trace_id.as_deref().filter(|s| !s.is_empty())
}

/// 读 `data/logs/app.jsonl` 并按条件过滤；容错跳过半行/坏行。
pub fn query_lines(filter: &LogFilter) -> Result<Vec<LogLine>> {
    query_path(&logs_dir().join("app.jsonl"), filter)
}

pub fn query_path(path: &std::path::Path, filter: &LogFilter) -> Result<Vec<LogLine>> {
    use std::io::{BufRead, BufReader, Seek, SeekFrom};
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return Ok(Vec::new()),
    };
    let len = file.metadata()?.len();
    let start = len.saturating_sub(MAX_READ_BYTES);
    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut out = Vec::new();
    for raw in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(line) = serde_json::from_str::<LogLine>(&raw) else {
            continue;
        };
        if filter.matches(&line) {
            out.push(line);
        }
    }
    if !filter.show_ok {
        out = fold_success_runs(out);
    }
    let limit = filter.effective_limit();
    if out.len() > limit {
        out.drain(..out.len() - limit);
    }
    Ok(out)
}

/// 折叠连续成功行，但异常行与不同动作的行始终保留。
pub fn fold_success_runs(lines: Vec<LogLine>) -> Vec<LogLine> {
    let mut out: Vec<LogLine> = Vec::with_capacity(lines.len());
    for line in lines {
        if line.is_alert() {
            out.push(line);
            continue;
        }
        let same_as_last = out.last().is_some_and(|prev: &LogLine| {
            !prev.is_alert()
                && prev.module == line.module
                && prev.action == line.action
                && prev.message == line.message
        });
        if same_as_last {
            // 与前端一致：连续同类成功行只留最新一条，避免刷屏
            out.pop();
        }
        out.push(line);
    }
    out
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LogStats {
    pub total: usize,
    pub errors: usize,
    pub warns: usize,
    pub top_labels: Vec<(String, usize)>,
    pub top_traces: Vec<(String, usize)>,
}

pub fn stats_of(lines: &[LogLine]) -> LogStats {
    let mut labels: BTreeMap<String, usize> = BTreeMap::new();
    let mut traces: BTreeMap<String, usize> = BTreeMap::new();
    let mut stats = LogStats {
        total: lines.len(),
        ..Default::default()
    };
    for line in lines {
        if line.is_error() {
            stats.errors += 1;
        } else if line.is_warn() {
            stats.warns += 1;
        }
        for label in labels_of(line) {
            *labels.entry(label).or_insert(0) += 1;
        }
        if let Some(trace) = trace_of(line) {
            *traces.entry(trace.to_string()).or_insert(0) += 1;
        }
    }
    stats.top_labels = top_n(labels, 10);
    stats.top_traces = top_n(traces, 12);
    stats
}

fn top_n(map: BTreeMap<String, usize>, n: usize) -> Vec<(String, usize)> {
    let mut rows: Vec<_> = map.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(n);
    rows
}

#[derive(Debug, Clone, Serialize)]
pub struct TrendBucket {
    pub label: String,
    pub errors: usize,
    pub warns: usize,
}

/// 12 桶异常趋势，按时间顺序均分。
pub fn build_trend(lines: &[LogLine], buckets: usize) -> Vec<TrendBucket> {
    let n = buckets.clamp(2, 64);
    let mut out: Vec<TrendBucket> = (0..n)
        .map(|i| TrendBucket {
            label: format!("#{}", i + 1),
            errors: 0,
            warns: 0,
        })
        .collect();
    if lines.is_empty() {
        return out;
    }
    // 按行序均分：日志按时间追加，位置即时间序，避免逐行解析时区字符串。
    for (i, line) in lines.iter().enumerate() {
        let b = ((i * n) / lines.len()).min(n - 1);
        if line.is_error() {
            out[b].errors += 1;
        } else if line.is_warn() {
            out[b].warns += 1;
        }
    }
    out
}

/// 异常水位：仅当出现比水位更新的异常时才提醒。
pub fn should_alert(lines: &[LogLine], seen_at: Option<&str>) -> bool {
    let Some(seen) = seen_at else {
        return false;
    };
    lines.iter().any(|l| l.is_alert() && l.ts.as_str() > seen)
}

pub fn newest_alert_at(lines: &[LogLine]) -> Option<String> {
    lines
        .iter()
        .rev()
        .find(|l| l.is_alert())
        .map(|l| l.ts.clone())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedLogView {
    pub name: String,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub module: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub show_ok: bool,
}

pub fn saved_views_path() -> std::path::PathBuf {
    crate::paths::data_dir().join("saved_log_views.json")
}

pub fn read_saved_views() -> Vec<SavedLogView> {
    let Ok(raw) = std::fs::read_to_string(saved_views_path()) else {
        return Vec::new();
    };
    let Ok(views) = serde_json::from_str::<Vec<SavedLogView>>(&raw) else {
        return Vec::new();
    };
    views
        .into_iter()
        .filter(|v| !v.name.trim().is_empty())
        .collect()
}

pub fn upsert_saved_view(view: SavedLogView) -> Vec<SavedLogView> {
    let mut views = read_saved_views();
    views.retain(|v| v.name != view.name);
    views.push(view);
    let _ = std::fs::write(
        saved_views_path(),
        serde_json::to_string_pretty(&views).unwrap_or_default(),
    );
    views
}

pub fn remove_saved_view(name: &str) -> Vec<SavedLogView> {
    let mut views = read_saved_views();
    views.retain(|v| v.name != name);
    let _ = std::fs::write(
        saved_views_path(),
        serde_json::to_string_pretty(&views).unwrap_or_default(),
    );
    views
}

pub fn export_jsonl(lines: &[LogLine]) -> String {
    lines
        .iter()
        .filter_map(|l| serde_json::to_string(l).ok())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(ts: &str, level: &str, msg: &str, label: &str) -> LogLine {
        let mut labels = BTreeMap::new();
        labels.insert("module".into(), label.into());
        LogLine {
            ts: ts.into(),
            level: level.into(),
            module: label.into(),
            message: msg.into(),
            labels,
            ..Default::default()
        }
    }

    #[test]
    fn parse_and_match_label() {
        assert_eq!(parse_label(" outcome=fail "), Some(("outcome", "fail")));
        assert_eq!(parse_label("no-value"), None);
        let l = line("2026-12-23T10:00:00", "error", "boom", "catalog");
        assert!(matches_label(&l, "module=catalog"));
        assert!(!matches_label(&l, "module=orders"));
    }

    #[test]
    fn query_filter_and_limit() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "log-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.jsonl");
        let rows = [
            line("2026-12-23T10:00:00", "info", "采集完成", "catalog"),
            line("2026-12-23T10:00:01", "error", "采集失败", "catalog"),
            line("2026-12-23T10:00:02", "info", "订单导出", "orders"),
        ];
        std::fs::write(
            &path,
            rows.iter()
                .map(|r| serde_json::to_string(r).unwrap())
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();

        let got = query_path(
            &path,
            &LogFilter {
                query: Some("catalog 失败".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(got.len(), 1);
        assert!(got[0].is_error());

        let all = query_path(&path, &LogFilter::default()).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(stats_of(&all).total, 3);
        assert_eq!(stats_of(&all).errors, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fold_success_and_alert_watermark() {
        let rows = vec![
            line("2026-12-23T10:00:00", "info", "ok", "catalog"),
            line("2026-12-23T10:00:01", "info", "ok", "catalog"),
            line("2026-12-23T10:00:02", "error", "bad", "catalog"),
        ];
        let folded = fold_success_runs(rows.clone());
        assert_eq!(folded.len(), 2);
        assert!(!should_alert(&rows, Some("2026-12-23T10:00:03")));
        assert!(should_alert(&rows, Some("2026-12-23T10:00:01")));
    }
}
