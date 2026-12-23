//! 订单归集核心：只读 `data/orders.db`，金额口径与业务线判定与原前端 `stats.ts` 一致。
//! 不在此处写库、不创建表，避免重写期间触碰运行期数据。

use crate::paths::orders_db;
use anyhow::Result;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OrderRow {
    pub platform: String,
    pub account: String,
    pub order_id: String,
    pub created_at: Option<String>,
    pub title: String,
    pub unit_price: String,
    pub paid_amount: String,
    pub quantity: Option<i64>,
    pub status: String,
    pub order_state: String,
    pub shop_name: String,
    pub paid_at: Option<String>,
    pub completed_at: Option<String>,
}

impl OrderRow {
    pub fn amount(&self) -> f64 {
        parse_amount(&self.paid_amount)
    }

    pub fn month(&self) -> Option<String> {
        parse_ymd(self.created_at.as_deref()).map(|(y, m, _)| format!("{y:04}-{m:02}"))
    }

    pub fn year(&self) -> Option<i32> {
        parse_ymd(self.created_at.as_deref()).map(|(y, _, _)| y)
    }

    /// 业务线：local（外卖/到店）或 shopping，沿用原 stats.ts 的标题/店铺判定。
    pub fn biz_line(&self) -> &'static str {
        if self.platform == "jd" && is_jd_local(&self.title, &self.shop_name) {
            return "local";
        }
        if self.platform == "taobao" && is_taobao_local(&self.title, &self.shop_name) {
            return "local";
        }
        "shopping"
    }
}

pub fn parse_ymd(value: Option<&str>) -> Option<(i32, u32, u32)> {
    let s = value?;
    let bytes = s.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' && bytes[4] != b'/' {
        return None;
    }
    let y = s.get(0..4)?.parse().ok()?;
    let m = s.get(5..7)?.trim_start_matches('0').parse().ok()?;
    let d = s.get(8..10)?.trim_start_matches('0').parse().ok()?;
    if y == 0 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, m, d))
}

/// `¥1,234.50` → 1234.5；解析失败按 0（0 元订单真实存在）。
pub fn parse_amount(text: &str) -> f64 {
    let cleaned: String = text
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    cleaned.parse::<f64>().unwrap_or(0.0)
}

pub fn outcome_of_state(state: &str) -> &'static str {
    match state {
        "success" => "paid",
        "pending" => "pending",
        "refunding" | "refunded" => "refunded",
        _ => "closed",
    }
}

fn is_jd_local(title: &str, shop: &str) -> bool {
    let hay = format!("{title} {shop}");
    ["外卖", "秒送", "到店", "即时零售"]
        .iter()
        .any(|k| hay.contains(k))
}

fn is_taobao_local(title: &str, shop: &str) -> bool {
    let hay = format!("{title} {shop}");
    ["饿了么", "外卖", "到店", "淘鲜达"]
        .iter()
        .any(|k| hay.contains(k))
}

#[derive(Debug, Clone, Default)]
pub struct OrderQuery {
    pub keyword: Option<String>,
    pub platform: Option<String>,
    pub state: Option<String>,
    pub year: Option<i32>,
    pub month: Option<String>,
    pub biz_line: Option<String>,
    pub limit: usize,
}

impl OrderQuery {
    pub fn matches(&self, o: &OrderRow) -> bool {
        if let Some(p) = &self.platform {
            if &o.platform != p {
                return false;
            }
        }
        if let Some(s) = &self.state {
            if &o.order_state != s {
                return false;
            }
        }
        if let Some(y) = self.year {
            if o.year() != Some(y) {
                return false;
            }
        }
        if let Some(m) = &self.month {
            if o.month().as_deref() != Some(m.as_str()) {
                return false;
            }
        }
        if let Some(b) = &self.biz_line {
            if o.biz_line() != b {
                return false;
            }
        }
        if let Some(q) = &self.keyword {
            let q = q.trim().to_lowercase();
            if !q.is_empty() {
                let hay = format!(
                    "{} {} {} {} {}",
                    o.title, o.shop_name, o.order_id, o.status, o.platform
                )
                .to_lowercase();
                if !q.split_whitespace().all(|w| hay.contains(w)) {
                    return false;
                }
            }
        }
        true
    }

    pub fn effective_limit(&self) -> usize {
        if self.limit == 0 { 500 } else { self.limit.clamp(1, 5000) }
    }
}

/// 只读打开既有 `orders.db`；缺库时返回空列表，不新建文件。
pub fn load_orders() -> Result<Vec<OrderRow>> {
    load_from(&orders_db())
}

pub fn load_from(path: &std::path::Path) -> Result<Vec<OrderRow>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt = conn.prepare(
        "SELECT platform, account, order_id, created_at, title, unit_price, paid_amount,
                quantity, status, order_state, shop_name, paid_at, completed_at
         FROM orders ORDER BY created_at DESC",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(OrderRow {
                platform: row.get(0)?,
                account: row.get(1)?,
                order_id: row.get(2)?,
                created_at: row.get(3)?,
                title: row.get(4)?,
                unit_price: row.get(5)?,
                paid_amount: row.get(6)?,
                quantity: row.get(7)?,
                status: row.get(8)?,
                order_state: row.get(9)?,
                shop_name: row.get(10)?,
                paid_at: row.get(11)?,
                completed_at: row.get(12)?,
            })
        })?
        .filter_map(std::result::Result::ok)
        .collect();
    Ok(rows)
}

pub fn filter_orders(orders: &[OrderRow], query: &OrderQuery) -> Vec<OrderRow> {
    let mut out: Vec<_> = orders
        .iter()
        .filter(|o| query.matches(o))
        .cloned()
        .collect();
    let limit = query.effective_limit();
    if out.len() > limit {
        out.truncate(limit);
    }
    out
}

fn round2(n: f64) -> f64 {
    (n * 100.0).round() / 100.0
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Overview {
    pub total: usize,
    pub paid: f64,
    pub refunded: f64,
    pub net: f64,
    pub paid_count: usize,
    pub pending_count: usize,
    pub refunded_count: usize,
    pub closed_count: usize,
    pub by_month: Vec<(String, f64)>,
    pub by_platform: Vec<(String, usize, f64)>,
    pub years: Vec<i32>,
}

/// 总计只算交易成功；进行中/退款/关闭不计入总计（与原 stats.ts 收紧后的口径一致）。
pub fn build_overview(orders: &[OrderRow]) -> Overview {
    let mut ov = Overview::default();
    let mut months: BTreeMap<String, f64> = BTreeMap::new();
    let mut platforms: BTreeMap<String, (usize, f64)> = BTreeMap::new();
    let mut years: std::collections::BTreeSet<i32> = std::collections::BTreeSet::new();

    for o in orders {
        ov.total += 1;
        let amount = o.amount();
        match o.order_state.as_str() {
            "success" => {
                ov.paid += amount;
                ov.paid_count += 1;
            }
            "pending" => ov.pending_count += 1,
            "refunding" | "refunded" => {
                ov.refunded += amount;
                ov.refunded_count += 1;
            }
            _ => ov.closed_count += 1,
        }
        if let Some(m) = o.month() {
            if o.order_state == "success" {
                *months.entry(m).or_insert(0.0) += amount;
            }
        }
        if let Some(y) = o.year() {
            years.insert(y);
        }
        let entry = platforms.entry(o.platform.clone()).or_insert((0, 0.0));
        entry.0 += 1;
        if o.order_state == "success" {
            entry.1 += amount;
        }
    }
    ov.paid = round2(ov.paid);
    ov.refunded = round2(ov.refunded);
    ov.net = round2(ov.paid - ov.refunded);
    ov.by_month = months
        .into_iter()
        .map(|(m, v)| (m, round2(v)))
        .collect();
    ov.by_platform = platforms
        .into_iter()
        .map(|(p, (c, v))| (p, c, round2(v)))
        .collect();
    ov.years = years.into_iter().collect();
    ov
}

pub fn platform_label(platform: &str) -> &'static str {
    match platform {
        "jd" => "京东",
        "taobao" => "淘宝",
        "pdd" => "拼多多",
        _ => "其他",
    }
}

pub fn state_label(state: &str) -> &'static str {
    match state {
        "success" => "交易成功",
        "pending" => "进行中",
        "refunding" => "退款中",
        "refunded" => "已退款",
        "closed" => "已关闭",
        _ => "未知",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(platform: &str, state: &str, amount: &str, created: &str, title: &str) -> OrderRow {
        OrderRow {
            platform: platform.into(),
            order_id: "1".into(),
            created_at: Some(created.into()),
            title: title.into(),
            paid_amount: amount.into(),
            order_state: state.into(),
            ..Default::default()
        }
    }

    #[test]
    fn amount_and_ymd() {
        assert_eq!(parse_amount("¥1,234.50"), 1234.5);
        assert_eq!(parse_amount("abc"), 0.0);
        assert_eq!(parse_ymd(Some("2026-12-23 10:00:00")), Some((2026, 12, 23)));
        assert_eq!(parse_ymd(Some("bad")), None);
    }

    #[test]
    fn overview_only_counts_success() {
        let rows = vec![
            order("jd", "success", "100", "2026-12-01 10:00", "商品"),
            order("jd", "pending", "200", "2026-12-02 10:00", "商品"),
            order("pdd", "refunded", "50", "2026-12-03 10:00", "商品"),
            order("taobao", "success", "30", "2026-11-03 10:00", "外卖"),
        ];
        let ov = build_overview(&rows);
        assert_eq!(ov.total, 4);
        assert_eq!(ov.paid, 130.0);
        assert_eq!(ov.refunded, 50.0);
        assert_eq!(ov.net, 80.0);
        assert_eq!(ov.paid_count, 2);
        assert_eq!(ov.pending_count, 1);
        assert_eq!(ov.refunded_count, 1);
        assert_eq!(ov.by_month.len(), 2);
        assert_eq!(rows[3].biz_line(), "local");
    }

    #[test]
    fn read_only_sqlite() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("orders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("orders.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE orders (platform TEXT, account TEXT, order_id TEXT, created_at TEXT,
                 title TEXT, unit_price TEXT, paid_amount TEXT, quantity INTEGER, status TEXT,
                 order_state TEXT, shop_name TEXT, paid_at TEXT, completed_at TEXT);
                 INSERT INTO orders VALUES ('jd','a','1','2026-12-01','测试','10','10.5',1,'完成','success','店',NULL,NULL);",
            )
            .unwrap();
        }
        let rows = load_from(&path).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].amount(), 10.5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
