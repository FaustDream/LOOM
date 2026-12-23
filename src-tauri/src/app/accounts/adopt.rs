//! 把 CodeBuddy IDE 已登录的号收进账号库。
//!
//! 端不是独立账号体系：它登的就是 WorkBuddy 国内版账号，会话里存着 WorkBuddy 的
//! 票据（[`codebuddy::EndLogin`]）。所以「在 IDE 里登录一个号」在本工具看来就是
//! 「库里多了一个 WorkBuddy 账号」——收进来之后，列表里那一行端才有账号可挂，
//! 也才能对它签到、查积分、参与轮询。
//!
//! 反过来的方向（把库里的号写进端）在 `switch_codebuddy`，两边共用同一份票据。
//!
//! **不覆盖已有账号的凭据**：库里已经有这个 uid 时直接跳过。端上的票据可能比
//! 账号库里存的更旧（用户先在网页登录过、之后才在 IDE 登录），拿它盖回去等于
//! 把一条能用的凭据换成一条快要过期的。

use crate::app::accounts::credential::Credential;
use crate::app::accounts::login;
use crate::app::accounts::repo;
use crate::app::accounts::view::AccountIdentity;
use crate::app::accounts::ScanReport;
use crate::app::clients::Roots;
use crate::app::db::Db;
use crate::app::products::Product;
use crate::app::providers::codebuddy::{self, Target};
use serde_json::json;

/// 扫一遍 CodeBuddy IDE，把端上登录、库里还没有的号收进账号库。
///
/// 失败只记账不中断扫描：收编是扫描的**附加**收益，不能让一条读不出来的端
/// 把其它平台的扫描结果一起带掉。
pub fn adopt_codebuddy(db: &Db, roots: &Roots, report: &mut ScanReport) {
    // 收编也是「自动收录」：用户删掉的号不能因为端上还登着就被悄悄收回来
    let erased = repo::tombstones(db).unwrap_or_default();
    for target in [Target::Software] {
        let Some(end) = codebuddy::current_login(roots, target) else {
            continue;
        };
        // 国际版票据写不进 WorkBuddy 国内接口，收进来只是一条查不出数的号
        if end.edition != "cn" {
            continue;
        }
        let iid = format!("workbuddy:{}", end.uid);
        if erased.contains(&iid) {
            report.skipped += 1;
            continue;
        }
        match repo::identity(db, &iid) {
            Ok(Some(_)) => continue,
            Ok(None) => {}
            Err(e) => {
                report.errors.push(format!("读取账号库失败：{}", e.message));
                continue;
            }
        }

        let (source, label) = match target {
            Target::Software => ("codebuddy_software", Product::CodeBuddyIde.label()),
        };
        let identity = AccountIdentity {
            iid: iid.clone(),
            platform: "workbuddy".into(),
            platform_label: "WorkBuddy".into(),
            account_id: end.uid.clone(),
            name: end.name.clone(),
            expires_at: end.expires_at,
            source: source.into(),
            // 收进来的是完整 WorkBuddy 账号，签到规则与扫描进来的一样
            requires_checkin: true,
            has_secret: true,
        };
        let mut meta = serde_json::Map::new();
        meta.insert("uid".into(), json!(end.uid));
        meta.insert("domain".into(), json!(end.domain));
        meta.insert("edition".into(), json!("cn"));
        meta.insert("ua".into(), json!(login::WB_UA));
        meta.insert("refresh_token".into(), json!(end.refresh));
        // 留痕：凭据是从哪个端读来的，出问题时能一眼对上是哪一份
        meta.insert("adopted_from".into(), json!(source));
        let cred = Credential {
            token: end.token,
            refresh_token: end.refresh,
            expires_at: login::iso_of(end.expires_at),
            meta,
        };

        match login::save(db, identity, &cred, end.expires_at, &end.name) {
            Ok(_) => {
                report.scanned += 1;
                report.added += 1;
                *report.by_platform.entry("WorkBuddy".into()).or_insert(0) += 1;
                crate::app::log::log(
                    crate::app::log::Level::Info,
                    "accounts",
                    format!("从 {label} 收编账号：{}", end.name),
                );
            }
            Err(e) => report
                .errors
                .push(format!("{label} 上登录的账号收编失败：{}", e.message)),
        }
    }
}
