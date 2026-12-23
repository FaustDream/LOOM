//! LOOM：单二进制原生桌面工作台（Rust + GPUI Kit）。

use gpui_kit::*;
use loom_ui::LoomShell;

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

    application()
        .with_assets(assets::Assets)
        .run(|cx| {
            init(cx);
            let opts = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("LOOM".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            open_window(opts, cx, |window, cx| cx.new(|cx| LoomShell::new(window, cx)))
                .detach_and_log_err(cx);
        });
}
