//! 极简签到服务：只做每日签到、查积分，带一个浏览器控制台。
//!
//! 凭据由本机 `export` 导出成明文 JSON，服务器直接读取，不做加解密。
//! 平台差异（签名、cookie、活动接口）复用 app::providers。
//!
//! 用法：
//!   checkin-server export <out.json>  本机导出明文凭据
//!   checkin-server run                常驻：HTTP 控制台 + 定时签到/查积分
//!   checkin-server checkin            立刻签到一轮
//!   checkin-server credits            立刻查一轮积分
//!
//! 环境变量：
//!   AIMANAGER_DATA_DIR      数据目录
//!   AIMANAGER_CHECKIN_AT    每日签到时刻，默认 09:00
//!   AIMANAGER_CREDITS_MIN   积分间隔分钟，默认 120
//!   AIMANAGER_WEB_BIND      监听地址，默认 0.0.0.0:5275
//!   AIMANAGER_WEB_TOKEN     访问令牌；留空则随机生成并打印到控制台

use ai_manager::app::{
    accounts,
    db::Db,
    log::{self, Level},
    net::{Http, RealHttp},
    paths,
    providers,
    runtime,
};
use ai_manager::AppError;
use axum::{
    extract::State,
    http::StatusCode,
    middleware::{self, Next},
    response::{Html, IntoResponse, Json, Sse},
    routing::{get, post},
    Router,
};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio_stream::wrappers::BroadcastStream;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    at: String,
    level: String,
    text: String,
}

/// 全局日志缓冲 + 广播（给网页 SSE 用）。保留最近 500 条。
static LOG: OnceLock<(Mutex<VecDeque<Record>>, tokio::sync::broadcast::Sender<Record>)> = OnceLock::new();

fn bus() -> &'static (Mutex<VecDeque<Record>>, tokio::sync::broadcast::Sender<Record>) {
    LOG.get_or_init(|| (Mutex::new(VecDeque::with_capacity(512)), tokio::sync::broadcast::channel(512).0))
}

fn note(level: &str, text: impl Into<String>) {
    let text = text.into();
    let (buf, tx) = bus();
    let rec = Record {
        at: Local::now().format("%H:%M:%S").to_string(),
        level: level.to_string(),
        text: text.clone(),
    };
    if let Ok(mut b) = buf.lock() {
        b.push_back(rec.clone());
        while b.len() > 500 { b.pop_front(); }
    }
    let _ = tx.send(rec);
    println!("[{level}] {text}");
    let lvl = match level {
        "ok" | "info" => Level::Info,
        "warn" => Level::Warn,
        _ => Level::Error,
    };
    log::log(lvl, "checkin-server", text);
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct AccountFile { accounts: Vec<AccountEntry> }

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AccountEntry {
    iid: String,
    platform: String,
    name: String,
    credential: accounts::credential::Credential,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CreditView {
    #[serde(default)] summary: String,
    #[serde(default)] balance: Option<f64>,
    #[serde(default)] error: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ServerState {
    #[serde(default)] last_checkin_date: String,
    #[serde(default)] signed: BTreeMap<String, String>,
    #[serde(default)] last_credits_ms: i64,
    #[serde(default)] balances: BTreeMap<String, CreditView>,
}

/// Web 与调度共享的应用状态。
struct App {
    accounts: Vec<AccountEntry>,
    http: Arc<dyn Http>,
    busy: AtomicBool,
}

fn checkin_at() -> String {
    std::env::var("AIMANAGER_CHECKIN_AT").ok()
        .map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        .unwrap_or_else(|| "09:00".into())
}

fn credits_interval_ms() -> i64 {
    let min = std::env::var("AIMANAGER_CREDITS_MIN").ok()
        .and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(120).clamp(1, 24 * 60);
    min * 60_000
}

fn accounts_path() -> PathBuf { paths::data_dir().join("accounts.json") }
fn state_path() -> PathBuf { paths::data_dir().join("state.json") }

fn load_accounts() -> Result<Vec<AccountEntry>, AppError> {
    let path = accounts_path();
    let raw = std::fs::read_to_string(&path).map_err(|e| AppError::new(
        ai_manager::app::error::ErrorKind::Io,
        format!("读取账号文件 {} 失败：{e}（先在本机 export 并传上来）", path.display()),
    ))?;
    let file: AccountFile = serde_json::from_str(&raw).map_err(|e| AppError::new(
        ai_manager::app::error::ErrorKind::Invalid, format!("账号文件格式错误：{e}"),
    ))?;
    Ok(file.accounts)
}

fn load_state() -> ServerState {
    std::fs::read_to_string(state_path()).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_state(state: &ServerState) {
    if let Err(e) = std::fs::write(state_path(), serde_json::to_string_pretty(state).unwrap_or_default()) {
        note("warn", format!("保存状态失败：{e}"));
    }
}

fn token() -> String {
    if let Ok(t) = std::env::var("AIMANAGER_WEB_TOKEN") {
        let t = t.trim().to_string();
        if !t.is_empty() { return t; }
    }
    // 持久化：重启后 URL 不变；文件仅本用户可读。
    let path = paths::data_dir().join("web.token");
    if let Ok(t) = std::fs::read_to_string(&path) {
        let t = t.trim().to_string();
        if !t.is_empty() { return t; }
    }
    let mut bytes = [0u8; 8];
    getrandom::getrandom(&mut bytes).unwrap_or_default();
    let t: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::create_dir_all(paths::data_dir()).ok();
    if let Err(e) = std::fs::write(&path, &t) {
        note("warn", format!("保存访问令牌失败：{e}"));
    }
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    t
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("export") => {
            if args.len() != 2 { eprintln!("用法：checkin-server export <输出.json>"); std::process::exit(2); }
            export(Path::new(&args[1]))
        }
        Some("run") | None => run(),
        Some("checkin") => once(false),
        Some("credits") => once(true),
        Some(other) => { eprintln!("未知参数：{other}（可用：export / run / checkin / credits）"); std::process::exit(2); }
    };
    if let Err(e) = result {
        eprintln!("失败：{}", e.message);
        std::process::exit(1);
    }
}

/// 本机导出明文凭据 JSON。只在 Windows 本机运行（那里能解 DPAPI）。
fn export(out: &Path) -> Result<(), AppError> {
    let db = Arc::new(Db::open_at(&paths::app_db())?);
    let rows = accounts::repo::list(&db)?;
    let entries: Vec<AccountEntry> = rows.into_iter()
        .filter(|v| v.has_secret)
        .filter_map(|v| {
            let iid = v.iid.clone();
            match runtime::runtime().block_on(accounts::load_credential(db.clone(), &iid)) {
                Ok((view, cred)) => Some(AccountEntry {
                    iid: view.iid, platform: view.platform, name: view.name, credential: cred,
                }),
                Err(e) => { eprintln!("跳过 {iid}：{}", e.message); None }
            }
        }).collect();
    let text = serde_json::to_string_pretty(&AccountFile { accounts: entries })
        .map_err(|e| AppError::new(ai_manager::app::error::ErrorKind::Invalid, e.to_string()))?;
    std::fs::write(out, text).map_err(|e| AppError::new(
        ai_manager::app::error::ErrorKind::Io, format!("写文件失败：{e}")))?;
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o600));
    }
    println!("导出完成：{}", out.display());
    Ok(())
}

/// 常驻：启动 HTTP 控制台 + 后台调度。
fn run() -> Result<(), AppError> {
    std::fs::create_dir_all(paths::data_dir().join("logs")).ok();
    log::init_at(Level::Info, &paths::data_dir().join("logs"))?;
    let accounts = load_accounts()?;
    let tok = token();
    let bind = std::env::var("AIMANAGER_WEB_BIND").ok()
        .map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        .unwrap_or_else(|| "0.0.0.0:5275".into());

    let app = Arc::new(App {
        accounts,
        http: Arc::new(RealHttp::new()),
        busy: AtomicBool::new(false),
    });

    note("info", format!("签到服务启动：{} 个账号 · 签到 {} · 积分每 {} 分钟",
        app.accounts.len(), checkin_at(), credits_interval_ms() / 60_000));

    runtime::runtime().block_on(async move {
        let sched = app.clone();
        tokio::spawn(async move { scheduler(sched).await });

        let auth_state = Arc::new(tok.clone());
        let router = Router::new()
            .route("/", get(index))
            .route("/api/snapshot", get(snapshot))
            .route("/api/events", get(events))
            .route("/api/checkin", post(api_checkin))
            .route("/api/credits", post(api_credits))
            .layer(middleware::from_fn_with_state(auth_state, auth))
            .with_state(app);

        let listener = match tokio::net::TcpListener::bind(&bind).await {
            Ok(l) => l,
            Err(e) => { eprintln!("绑定 {bind} 失败：{e}"); std::process::exit(1); }
        };
        println!("网页控制台：http://{bind}/?token={tok}");
        note("info", format!("网页控制台 http://{bind}/?token={tok}"));
        if let Err(e) = axum::serve(listener, router).await {
            eprintln!("HTTP 服务退出：{e}");
        }
    });
    Ok(())
}

/// 后台调度：每 60 秒检查一次是否到点。
async fn scheduler(app: Arc<App>) {
    loop {
        let now = Local::now();
        let today = now.format("%Y-%m-%d").to_string();
        let mut state = load_state();
        let time_now = now.format("%H:%M").to_string();

        if state.last_checkin_date != today && time_now.as_str() >= checkin_at().as_str() {
            if app.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                note("info", "开始每日签到");
                signin_round(&app, &mut state).await;
                state.last_checkin_date = today;
                save_state(&state);
                app.busy.store(false, Ordering::SeqCst);
            }
        }
        let now_ms = Local::now().timestamp_millis();
        if state.last_credits_ms == 0 || now_ms - state.last_credits_ms >= credits_interval_ms() {
            if app.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                note("info", "开始查询积分");
                credits_round(&app, &mut state).await;
                state.last_credits_ms = Local::now().timestamp_millis();
                save_state(&state);
                app.busy.store(false, Ordering::SeqCst);
            }
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// 立即跑一轮（命令行验证用）。
fn once(credits_only: bool) -> Result<(), AppError> {
    std::fs::create_dir_all(paths::data_dir().join("logs")).ok();
    log::init_at(Level::Info, &paths::data_dir().join("logs"))?;
    let app = App {
        accounts: load_accounts()?, http: Arc::new(RealHttp::new()), busy: AtomicBool::new(false),
    };
    let mut state = load_state();
    runtime::runtime().block_on(async {
        if credits_only { credits_round(&app, &mut state).await; }
        else { signin_round(&app, &mut state).await; }
    });
    save_state(&state);
    Ok(())
}

/// 签到一轮：先看平台状态，已签跳过；没签才提交。结果记入 state，重启不重复。
async fn signin_round(app: &App, state: &mut ServerState) {
    let today = Local::now().format("%Y-%m-%d").to_string();
    let (mut success, mut already, mut failed) = (0usize, 0usize, 0usize);
    for entry in &app.accounts {
        let short = entry.iid.split(':').next().unwrap_or(&entry.iid);
        if state.signed.get(&entry.iid).map(String::as_str) == Some(today.as_str()) {
            already += 1; continue;
        }
        let provider = match providers::for_iid(&entry.iid) {
            Some(p) => p,
            None => { failed += 1; note("warn", format!("{short} 无对应平台适配器")); continue; }
        };
        if !provider.requires_checkin() { continue; }
        let checked = provider.status(&entry.credential, app.http.as_ref()).await
            .ok().and_then(|s| s.checked_in).unwrap_or(false);
        if checked {
            state.signed.insert(entry.iid.clone(), today.clone());
            already += 1;
            note("ok", format!("{short} 今日已签（平台确认）"));
            continue;
        }
        match provider.checkin(&entry.credential, app.http.as_ref()).await {
            Ok(r) if r.ok => {
                state.signed.insert(entry.iid.clone(), today.clone());
                success += 1;
                note("ok", format!("{short} 签到成功：{}", r.message));
            }
            Ok(r) => { failed += 1; note("err", format!("{short} 签到失败：{}", r.message)); }
            Err(e) => { failed += 1; note("err", format!("{short} 签到失败：{}", e.message)); }
        }
    }
    save_state(state);
    note("info", format!("签到完成：成功 {success} · 已签 {already} · 失败 {failed}"));
}

/// 查询积分一轮：结果落到 state.balances，网页直接读。
async fn credits_round(app: &App, state: &mut ServerState) {
    for entry in &app.accounts {
        let short = entry.iid.split(':').next().unwrap_or(&entry.iid);
        let provider = match providers::for_iid(&entry.iid) { Some(p) => p, None => continue };
        match provider.credits(&entry.credential, app.http.as_ref()).await {
            Ok(snap) => {
                note("info", format!("{short} 积分：{} · 余额 {:?}", snap.summary, snap.balance));
                state.balances.insert(entry.iid.clone(), CreditView {
                    summary: snap.summary, balance: snap.balance, error: snap.error,
                });
            }
            Err(e) => {
                note("err", format!("{short} 积分查询失败：{}", e.message));
                state.balances.insert(entry.iid.clone(), CreditView {
                    summary: String::new(), balance: None, error: Some(e.message),
                });
            }
        }
    }
}

// ---------------------------------------------------------------- HTTP

async fn auth(
    axum::extract::State(token): axum::extract::State<Arc<String>>,
    req: axum::extract::Request,
    next: Next,
) -> axum::response::Response {
    if token.is_empty() { return next.run(req).await; }
    let ok = req.uri().query().unwrap_or("").split('&')
        .any(|p| p.strip_prefix("token=") == Some(token.as_str()));
    if ok { next.run(req).await }
    else { (StatusCode::UNAUTHORIZED, "缺少或错误的 token").into_response() }
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../../web/checkin.html"))
}

#[derive(Serialize)]
struct AccountView {
    iid: String,
    platform: String,
    name: String,
    signed: bool,
    checkin_supported: bool,
    balance: Option<f64>,
    summary: String,
    error: Option<String>,
}

#[derive(Serialize)]
struct Stats { total: usize, signed: usize, pending: usize, failed: usize }

#[derive(Serialize)]
struct Snapshot {
    now: String,
    accounts: Vec<AccountView>,
    stats: Stats,
    records: Vec<Record>,
    next_checkin: String,
    checkin_at: String,
    credits_min: i64,
}

async fn snapshot(State(app): State<Arc<App>>) -> Json<Snapshot> {
    let state = load_state();
    let today = Local::now().format("%Y-%m-%d").to_string();
    let mut views = Vec::new();
    let (mut signed_n, mut pending, mut failed) = (0usize, 0usize, 0usize);
    for entry in &app.accounts {
        let supported = providers::for_iid(&entry.iid)
            .map(|p| p.requires_checkin()).unwrap_or(false);
        let signed = state.signed.get(&entry.iid).map(String::as_str) == Some(today.as_str());
        if supported { if signed { signed_n += 1 } else { pending += 1 } }
        let b = state.balances.get(&entry.iid).cloned().unwrap_or_default();
        if b.error.is_some() { failed += 1; }
        views.push(AccountView {
            iid: entry.iid.clone(), platform: entry.platform.clone(), name: entry.name.clone(),
            signed, checkin_supported: supported, balance: b.balance,
            summary: b.summary, error: b.error,
        });
    }
    let at = checkin_at();
    let next = if state.last_checkin_date != today && Local::now().format("%H:%M").to_string().as_str() < at.as_str() {
        format!("今天 {at}")
    } else {
        format!("明天 {at}")
    };
    let records: Vec<Record> = bus().0.lock().map(|b| b.iter().cloned().collect()).unwrap_or_default();
    Json(Snapshot {
        now: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        accounts: views,
        stats: Stats { total: app.accounts.len(), signed: signed_n, pending, failed },
        records,
        next_checkin: next,
        checkin_at: at,
        credits_min: credits_interval_ms() / 60_000,
    })
}

async fn events() -> Sse<impl tokio_stream::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>> {
    use axum::response::sse::{Event as SseEvent, KeepAlive};
    use tokio_stream::StreamExt as _;
    let rx = bus().1.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(r) => Some(Ok(SseEvent::default().json_data(r).unwrap())),
        Err(_) => None,
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn api_checkin(State(app): State<Arc<App>>) -> Json<Value> {
    if app.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return Json(json!({ "error": "正在执行中，请稍候" }));
    }
    let mut state = load_state();
    signin_round(&app, &mut state).await;
    state.last_checkin_date = Local::now().format("%Y-%m-%d").to_string();
    save_state(&state);
    app.busy.store(false, Ordering::SeqCst);
    Json(json!({ "ok": true }))
}

async fn api_credits(State(app): State<Arc<App>>) -> Json<Value> {
    if app.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return Json(json!({ "error": "正在执行中，请稍候" }));
    }
    let mut state = load_state();
    credits_round(&app, &mut state).await;
    state.last_credits_ms = Local::now().timestamp_millis();
    save_state(&state);
    app.busy.store(false, Ordering::SeqCst);
    Json(json!({ "ok": true }))
}
