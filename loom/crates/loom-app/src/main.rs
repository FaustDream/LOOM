//! LOOM 入口：单实例 + 配置/日志初始化 + 后台调度 + GPUI Kit 原生窗口。

use gpui_kit::{
    AppContext, TaskExt, TitlebarOptions, WindowOptions, application, assets, init, open_window,
};
use loom_core::app::catalog::{self, CatalogSyncRequest};
use loom_core::app::config;
use loom_core::app::db::Db;
use loom_core::app::log::{self, Level};
use loom_core::app::net::RealHttp;
use loom_core::app::schedule::{self, ScheduleAction};
use loom_ui::LoomShell;
use std::sync::Arc;
use std::time::Duration;

fn main() {
    // 单实例锁活到进程结束；双开直接退出，避免并发写同一个 data/。
    let _instance = match loom_core::single_instance::acquire("LOOM.SingleInstance") {
        Ok(Some(handle)) => handle,
        Ok(None) => {
            eprintln!("LOOM 已经在运行。");
            return;
        }
        Err(e) => {
            eprintln!("无法取得单实例锁：{e}");
            return;
        }
    };

    config::init();
    if let Err(e) = log::init(Level::Info) {
        eprintln!("日志初始化失败：{e}");
    }
    std::thread::spawn(scheduler_loop);

    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        let opts = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("LOOM".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        open_window(opts, cx, |window, cx| {
            cx.new(|cx| LoomShell::new(window, cx))
        })
        .detach_and_log_err(cx);
    });
    log::flush();
}

/// 唯一的定时执行入口：只消费 `schedule::list` 的 due 任务。
fn scheduler_loop() {
    loop {
        std::thread::sleep(Duration::from_secs(60));
        let Ok(db) = Db::open() else { continue };
        let Ok(tasks) = schedule::list(&db) else {
            continue;
        };
        for task in tasks {
            if task.action != ScheduleAction::CatalogSync || !task.due(chrono::Local::now()) {
                continue;
            }
            if schedule::mark_ran(&db, &task.id).is_err() {
                continue;
            }
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let Ok(rt) = rt else { continue };
            rt.block_on(async {
                let svc = catalog::Service::new(Arc::new(Db::open()?), Arc::new(RealHttp::new()));
                match svc.refresh(CatalogSyncRequest::default()).await {
                    Ok(report) => log::log(
                        Level::Info,
                        "schedule",
                        format!(
                            "资料库采集完成：新增 {} · 更新 {}",
                            report.added, report.updated
                        ),
                    ),
                    Err(e) => log::log(
                        Level::Warn,
                        "schedule",
                        format!("资料库采集失败：{}", e.message),
                    ),
                }
                Ok::<_, loom_core::app::error::AppError>(())
            })
            .ok();
        }
    }
}
