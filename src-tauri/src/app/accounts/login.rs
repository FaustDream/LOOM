//! 浏览器登录：申请登录地址 → 打开浏览器 → 轮询换 token → 直接入库。
//!
//! 不是 OAuth 回调模式，所以 **不需要本地 HTTP 服务器**：
//!   - WorkBuddy：`auth/state` 拿 state，`auth/token?state=` 长轮询。
//!
//! 这条路的价值：**客户端完全不受影响**。借客户端登录要关掉客户端、挪走登录态、
//! 再重新打开，用户看到的是「我的软件被关了」，所以除 Trae（登录态设备绑定、
//! 只读）外全部走浏览器。

use crate::app::accounts::credential::Credential;
use crate::app::accounts::{repo, AccountIdentity};
use crate::app::db::Db;
use crate::app::error::{AppError, ErrorKind, Result};
use crate::app::net::{Http, HttpRequest, RealHttp};
use crate::app::timeutil::now_ms;
use chrono::{Local, TimeZone};
use serde::Serialize;
use serde_json::{json, Map, Value};

/// 登录有效期：够用户扫码/输密码，超时就当放弃
const LOGIN_TIMEOUT_SECS: u64 = 5 * 60;

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(export, export_to = "../../src/lib/types/"))]
#[derive(Debug, Clone, Serialize)]
pub struct LoginStart {
    /// 要在浏览器里打开的地址
    pub url: String,
    pub platform: String,
    pub label: String,
}

/// 内部用：`ticket` 是换 token 需要的凭据（state / nonce+verifier / flow_id），
/// **不出现在返回给界面的结构里**。
pub struct Pending {
    pub start: LoginStart,
    pub ticket: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(export, export_to = "../../src/lib/types/"))]
#[derive(Debug, Clone, Serialize)]
pub struct LoginOutcome {
    pub ok: bool,
    /// 成功时是昵称，失败时是原因
    pub message: String,
    pub iid: String,
}

// ------------------------------------------------------------------ 入口

/// 这个平台支持浏览器登录吗（Trae 的登录态设备绑定，只读）。
pub fn supported(platform: &str) -> bool {
    matches!(platform, "workbuddy" | "workbuddy_intl")
}

/// 「重新授权」用：由 iid 反推**客户端平台键**，并确认这个平台能走浏览器登录。
///
/// 平台键必须由后端算：WorkBuddy 两版共用 `workbuddy` 前缀、靠 `@intl` 后缀区分，
/// 让界面自己拼一次就会多出第二套口径（关客户端已经踩过这个坑）。
///
/// 登录成功后凭据由 `save()` 自动落库：iid 相同 = 覆盖这个账号的凭据与到期时间；
/// 登进了别的账号 = 作为新账号入库，界面要据此提示用户，不能假装切好了。
pub fn reauth_platform(db: &Db, iid: &str) -> Result<String> {
    if repo::identity(db, iid)?.is_none() {
        return Err(AppError::new(
            ErrorKind::Invalid,
            "账号不存在，可能已被删除",
        ));
    }
    let key = crate::app::providers::client_key_of(iid).to_string();
    if !supported(&key) {
        return Err(AppError::new(
            ErrorKind::Unsupported,
            "这个平台不支持浏览器重新授权，请在客户端里登录后点「扫描客户端」",
        ));
    }
    Ok(key)
}

pub async fn start(platform: &str) -> Result<Pending> {
    match platform {
        "workbuddy" | "workbuddy_intl" => start_workbuddy(platform).await,
        other => Err(AppError::new(
            ErrorKind::Unsupported,
            format!("{other} 不支持浏览器登录"),
        )),
    }
}

/// 阻塞等登录完成并入库。命令层用 `runtime::blocking` 包起来。
pub fn wait_for_login(db: &Db, platform: &str, ticket: &str) -> Result<LoginOutcome> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| AppError::new(ErrorKind::Io, format!("建轮询运行时失败：{e}")))?;
    let mut outcome = runtime.block_on(async {
        match platform {
            "workbuddy" | "workbuddy_intl" => wait_workbuddy(db, platform, ticket).await,
            other => Err(AppError::new(
                ErrorKind::Unsupported,
                format!("{other} 不支持浏览器登录"),
            )),
        }
    })?;
    // 授权即生效：凭据落库后立刻尝试写回客户端，别让客户端停在授权前的登录态
    outcome.message.push_str(&sync_client(db, &outcome.iid));
    Ok(outcome)
}

// -------------------------------------------------------------- WorkBuddy

pub(crate) const WB_UA: &str = "WorkBuddy/5.5.6";
const WB_APP_VERSION: &str = "2.0.0";
const CODE_PENDING: i64 = 11217;
const CODE_ACCOUNT_PENDING: i64 = 12151;

fn wb_endpoint(intl: bool) -> &'static str {
    if intl {
        "https://www.workbuddy.ai"
    } else {
        "https://copilot.tencent.com"
    }
}

async fn start_workbuddy(platform: &str) -> Result<Pending> {
    let intl = platform.ends_with("_intl");
    let http = RealHttp::new();
    let mut req = HttpRequest::post(format!(
        "{}/v2/plugin/auth/state?platform=workbuddy",
        wb_endpoint(intl)
    ));
    req.headers = vec![
        ("User-Agent".into(), WB_UA.into()),
        // 三个 X-No-* 是实测必须的：带上它们才不会被要求先有登录态
        ("X-No-Authorization".into(), "true".into()),
        ("X-No-User-Id".into(), "true".into()),
        ("X-No-Enterprise-Id".into(), "true".into()),
        ("X-No-Department-Info".into(), "true".into()),
        ("Content-Type".into(), "application/json".into()),
    ];
    req.body = Some("{}".into());

    let resp = http.send(req).await?;
    if !resp.is_ok() {
        return Err(AppError::new(
            ErrorKind::Io,
            format!("申请登录地址失败：HTTP {}", resp.status),
        ));
    }
    let body = resp.json()?;
    let code = body.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code != 0 {
        return Err(AppError::new(
            ErrorKind::Io,
            format!(
                "申请登录地址失败：{}",
                body.get("msg")
                    .and_then(Value::as_str)
                    .unwrap_or("未知错误")
            ),
        ));
    }
    let data = body.get("data").cloned().unwrap_or(Value::Null);
    let state = data
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let auth_url = data
        .get("authUrl")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if state.is_empty() || auth_url.is_empty() {
        return Err(AppError::new(ErrorKind::Io, "服务端没有返回登录地址"));
    }
    let sep = if auth_url.contains('?') { "&" } else { "?" };
    let url = format!(
        "{auth_url}{sep}version={WB_APP_VERSION}&loginSessionId={}",
        random_hex(16)
    );
    Ok(Pending {
        start: LoginStart {
            url,
            platform: platform.to_string(),
            label: wb_label(intl).to_string(),
        },
        ticket: json!({ "state": state }).to_string(),
    })
}

async fn wait_workbuddy(db: &Db, platform: &str, ticket: &str) -> Result<LoginOutcome> {
    let intl = platform.ends_with("_intl");
    let state = serde_json::from_str::<Value>(ticket)
        .ok()
        .and_then(|v| v.get("state").and_then(Value::as_str).map(str::to_string))
        .ok_or_else(|| AppError::new(ErrorKind::Invalid, "登录会话已失效，请重新发起"))?;
    let http = RealHttp::new();
    let token_url = format!(
        "{}/v2/plugin/auth/token?state={}",
        wb_endpoint(intl),
        urlencode(&state)
    );
    let deadline = now_ms() + (LOGIN_TIMEOUT_SECS as i64) * 1000;
    let mut token: Option<Value> = None;

    while now_ms() < deadline {
        if let Ok(resp) = http.get(&token_url).await {
            if resp.is_ok() {
                if let Ok(body) = resp.json() {
                    let code = body.get("code").and_then(Value::as_i64).unwrap_or(-1);
                    if code == 0 {
                        let data = body.get("data").cloned().unwrap_or(Value::Null);
                        if data
                            .get("accessToken")
                            .and_then(Value::as_str)
                            .map(|t| !t.is_empty())
                            .unwrap_or(false)
                        {
                            token = Some(data);
                            break;
                        }
                    } else if code != CODE_PENDING {
                        return Err(AppError::new(
                            ErrorKind::Io,
                            format!(
                                "登录失败：{}",
                                body.get("msg")
                                    .and_then(Value::as_str)
                                    .unwrap_or("未知错误")
                            ),
                        ));
                    }
                }
            }
        }
        sleep(1000).await;
    }

    let Some(data) = token else {
        return Err(AppError::new(ErrorKind::Io, "登录超时（5 分钟）"));
    };
    let access = str_of(&data, "accessToken");
    let refresh = str_of(&data, "refreshToken");
    let domain = str_of(&data, "domain");
    let expires_at = expiry_ms(&data);

    // 账号信息要再等一拍：token 刚下发时 account 接口还会说「没准备好」
    let mut who = Value::Null;
    while now_ms() < deadline {
        let mut req = HttpRequest::get(format!(
            "{}/v2/plugin/login/account?state={}",
            wb_endpoint(intl),
            urlencode(&state)
        ));
        req.headers = vec![
            ("User-Agent".into(), WB_UA.into()),
            ("Authorization".into(), format!("Bearer {access}")),
            ("X-Domain".into(), domain.clone()),
            ("X-No-User-Id".into(), "true".into()),
            ("X-No-Enterprise-Id".into(), "true".into()),
        ];
        if let Ok(resp) = http.send(req).await {
            if let Ok(body) = resp.json() {
                let code = body.get("code").and_then(Value::as_i64).unwrap_or(-1);
                if code == 0 {
                    who = body.get("data").cloned().unwrap_or(Value::Null);
                    break;
                }
                if code != CODE_ACCOUNT_PENDING {
                    break;
                }
            }
        }
        sleep(1000).await;
    }

    let uid = str_of(&who, "uid");
    let nickname = {
        let name = str_of(&who, "nickname");
        if name.is_empty() {
            let phone = str_of(&who, "phoneNumber");
            if phone.is_empty() {
                "WorkBuddy 账号".to_string()
            } else {
                phone
            }
        } else {
            name
        }
    };
    // 与客户端扫描同一套主键规则：国际版加 @intl，避免同 uid 两版冲突。
    let account_id = wb_account_id(&uid, intl);

    let mut meta = Map::new();
    meta.insert("uid".into(), json!(uid));
    meta.insert("domain".into(), json!(domain));
    meta.insert("edition".into(), json!(if intl { "intl" } else { "cn" }));
    meta.insert("ua".into(), json!(WB_UA));
    meta.insert("refresh_token".into(), json!(refresh.clone()));
    meta.insert("account_info".into(), who);
    meta.insert("credential_updated_at".into(), json!(now_ms()));
    let credential = Credential {
        token: access,
        refresh_token: refresh,
        expires_at: iso_of(expires_at),
        meta,
    };

    save(
        db,
        AccountIdentity {
            iid: format!("workbuddy:{account_id}"),
            platform: "workbuddy".into(),
            platform_label: wb_label(intl).into(),
            account_id,
            name: nickname.clone(),
            expires_at,
            source: "浏览器登录".into(),
            requires_checkin: !intl,
            has_secret: true,
        },
        &credential,
        expires_at,
        &nickname,
    )
}

fn wb_label(intl: bool) -> &'static str {
    // 显示名只从产品表取，别在登录流程里再抄一份
    if intl {
        crate::app::products::Product::WorkBuddyIntl.label()
    } else {
        crate::app::products::Product::WorkBuddyCn.label()
    }
}

/// WorkBuddy 账号主键：国内版 = uid，国际版 = `uid@intl`。
///
/// 接口没回 uid 时的兜底也要带版本后缀——曾在这里丢过 `@intl`，导致国际版登录
/// 落成 `workbuddy:acct-xxxx`（国内版形态），后续「切换登录」关/开的就是国内版客户端。
fn wb_account_id(uid: &str, intl: bool) -> String {
    if uid.is_empty() {
        if intl {
            format!("acct-{}@intl", random_hex(6))
        } else {
            format!("acct-{}", random_hex(6))
        }
    } else if intl {
        format!("{uid}@intl")
    } else {
        uid.to_string()
    }
}

// ------------------------------------------------------------------ 公共

/// 登录/授权成功后统一入库：upsert 身份 + 写凭据 + 清失败标记。
/// 豆包浏览器登录也走这里（`browser_login`），「已添加 / 已重新授权」的口径不再各写一份。
pub(crate) fn save(
    db: &Db,
    identity: AccountIdentity,
    credential: &Credential,
    expires_at: Option<i64>,
    nickname: &str,
) -> Result<LoginOutcome> {
    let mut identity = identity;
    identity.expires_at = expires_at.or(identity.expires_at);
    let iid = identity.iid.clone();
    let existed = repo::identity(db, &iid)?.is_some();
    repo::save_scanned(db, &identity, &credential.to_bytes()?, now_ms(), |_, _| {
        false
    })?;
    // 重新授权 = 换了一套新凭据，旧的失败标记没有意义了；留着会让详情页
    // 一直显示「最近一次查询失败」，用户以为重新授权没生效
    if let Err(e) = repo::clear_health_fail(db, &iid) {
        crate::app::log::log(
            crate::app::log::Level::Warn,
            "accounts",
            format!("清理失败标记失败：{}", e.message),
        );
    }
    // 用户显式登录 = 明确要把这个号加回来，删过的墓碑到此为止。
    // 自动扫描不会走这条路，所以「删了又回来」不会再发生。
    if let Err(e) = repo::clear_tombstone(db, &iid) {
        crate::app::log::log(
            crate::app::log::Level::Warn,
            "accounts",
            format!("清理已删除账号标记失败：{}", e.message),
        );
    }
    Ok(LoginOutcome {
        ok: true,
        // 「重新授权」不该说成「已添加」：同一个 iid 是覆盖凭据，不是新增账号
        message: if existed {
            format!("已重新授权：{nickname}")
        } else {
            format!("已添加 {nickname}")
        },
        iid,
    })
}

/// 授权即写回本机：入库后立刻把新凭据推到客户端。
///
/// 不做这一步的后果是「授权白做」：客户端仍停在授权前的登录态，下一次扫描
/// （启动扫描 / 刷新账号状态 / 刷新凭据都会重扫）就把刚授权的凭据盖回旧值。
///
/// 只对**凭据能直接重建客户端登录态**的平台做。
/// WorkBuddy 的客户端登录态是整份档案（Chromium 会话 + 服务端签发的票据），网页授权
/// 造不出来；拿旧档案写回去等于把客户端退回授权前，所以这里只能如实说明。
fn sync_client(db: &Db, iid: &str) -> String {
    let platform = crate::app::features::platform_of_iid(iid);
    if platform.starts_with("workbuddy") {
        return "；客户端登录态仍是旧的，要客户端也用这个账号，请在客户端里登录一次".into();
    }
    if !crate::app::features::available(platform, crate::app::features::SWITCH) {
        return String::new();
    }
    let Ok(Some(identity)) = repo::identity(db, iid) else {
        return String::new();
    };
    let Some(provider) = crate::app::providers::for_iid(iid) else {
        return String::new();
    };
    // 客户端登的已经是这个账号：switch_to 会以「不需要切换」拒绝，不当成失败
    if provider.current_id().as_deref() == Some(identity.account_id.as_str()) {
        return String::new();
    }
    let Ok(Some(bytes)) = repo::secret_of(db, iid) else {
        return String::new();
    };
    let Ok(cred) = Credential::parse(&bytes) else {
        return String::new();
    };
    match crate::app::providers::switch(iid, &identity.account_id, &identity.name, &cred) {
        Ok(outcome) => {
            crate::app::log::log(
                crate::app::log::Level::Info,
                "accounts",
                format!("授权后已写回客户端登录态：{}", identity.name),
            );
            format!("；{}", outcome.message)
        }
        Err(e) => {
            crate::app::log::log(
                crate::app::log::Level::Warn,
                "accounts",
                format!("授权后写回客户端失败：{}（{}）", identity.name, e.message),
            );
            format!("；客户端登录态未更新（{}）", e.message)
        }
    }
}

fn str_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn expiry_ms(data: &Value) -> Option<i64> {
    if let Some(ms) = data.get("expiresAt").and_then(Value::as_i64) {
        if ms > 0 {
            return Some(ms);
        }
    }
    if let Some(sec) = data.get("expiresIn").and_then(Value::as_i64) {
        if sec > 0 {
            return Some(now_ms() + sec * 1000);
        }
    }
    None
}

pub(crate) fn iso_of(ms: Option<i64>) -> String {
    ms.and_then(|v| Local.timestamp_millis_opt(v).single())
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_default()
}

fn random_bytes(len: usize) -> Vec<u8> {
    let mut buf = vec![0u8; len];
    if getrandom::getrandom(&mut buf).is_err() {
        // 极端情况下退回时间戳，至少不 panic
        let seed = now_ms().to_le_bytes();
        for (i, byte) in buf.iter_mut().enumerate() {
            *byte = seed[i % seed.len()];
        }
    }
    buf
}

fn random_hex(len: usize) -> String {
    random_bytes(len)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// query 里的值只可能是 UUID / base64url，做一次最小转义即可
fn urlencode(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' => c.to_string(),
            other => format!("%{:02X}", other as u32 & 0xff),
        })
        .collect()
}

async fn sleep(ms: u64) {
    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
}

#[cfg(test)]
mod tests {
    use super::*;








    fn seed(db: &Db, iid: &str) {
        let (platform, account_id) = iid.split_once(':').unwrap();
        repo::upsert_identity(
            db,
            &AccountIdentity {
                iid: iid.into(),
                platform: platform.into(),
                platform_label: "Test".into(),
                account_id: account_id.into(),
                name: "测试账号".into(),
                requires_checkin: true,
                ..Default::default()
            },
            1,
        )
        .unwrap();
    }

    #[test]
    fn reauth_platform_follows_the_iid_edition() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Db::open_at(&dir.path().join("app.db")).unwrap();

        for iid in ["workbuddy:u1", "workbuddy:u2@intl"] {
            seed(&db, iid);
            let expected = if iid.ends_with("@intl") {
                "workbuddy_intl"
            } else {
                iid.split_once(':').unwrap().0
            };
            assert_eq!(reauth_platform(&db, iid).unwrap(), expected, "{iid}");
        }
    }

    /// 回归：接口没回 uid 时，兜底主键也不能丢 `@intl`——否则国际版登录落成
    /// 国内版 iid，切换登录就会去动国内版客户端。
    #[test]
    fn wb_account_id_keeps_the_edition_in_the_fallback() {
        assert!(wb_account_id("", true).ends_with("@intl"));
        assert!(!wb_account_id("", false).ends_with("@intl"));
        assert_eq!(wb_account_id("u1", true), "u1@intl");
        assert_eq!(wb_account_id("u1", false), "u1");
    }

    fn identity(iid: &str) -> AccountIdentity {
        let (platform, account_id) = iid.split_once(':').unwrap();
        AccountIdentity {
            iid: iid.into(),
            platform: platform.into(),
            platform_label: "Test".into(),
            account_id: account_id.into(),
            name: "测试账号".into(),
            requires_checkin: true,
            ..Default::default()
        }
    }

    #[test]
    fn reauth_clears_failure_mark_and_says_reauth() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Db::open_at(&dir.path().join("app.db")).unwrap();
        seed(&db, "workbuddy:u1");
        repo::note_health_fail(&db, "workbuddy:u1", "provider", 1).unwrap();

        let outcome = save(
            &db,
            identity("workbuddy:u1"),
            &Credential::default(),
            None,
            "测试账号",
        )
        .unwrap();

        assert_eq!(outcome.message, "已重新授权：测试账号");
        let row = repo::list(&db).unwrap().remove(0);
        assert!(
            row.last_fail_at.is_none() && row.last_fail_kind.is_none(),
            "重新授权后旧的失败标记必须清掉，否则界面一直说查询失败"
        );
    }

    #[test]
    fn first_login_still_reports_added() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Db::open_at(&dir.path().join("app.db")).unwrap();

        let outcome = save(
            &db,
            identity("workbuddy:u9"),
            &Credential::default(),
            None,
            "新账号",
        )
        .unwrap();

        assert_eq!(outcome.message, "已添加 新账号");
    }

    #[test]
    fn reauth_refuses_unknown_account_and_read_only_platform() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Db::open_at(&dir.path().join("app.db")).unwrap();

        let err = reauth_platform(&db, "workbuddy:none").unwrap_err();
        assert!(matches!(err.kind, ErrorKind::Invalid));

        // Trae 的登录态设备绑定，浏览器登录这条路走不通
        seed(&db, "trae:u1");
        let err = reauth_platform(&db, "trae:u1").unwrap_err();
        assert!(matches!(err.kind, ErrorKind::Unsupported));
    }
}
