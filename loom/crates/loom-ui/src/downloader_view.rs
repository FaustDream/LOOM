//! 媒体下载视图：任务队列与下载器设置状态，来自 `app::downloader::service()`。

use gpui_kit::base::StyledExt;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use loom_core::app::downloader::{self, DownloaderTask, TaskStatus};
use loom_core::theme;
use std::sync::Arc;

pub struct DownloaderView {
    tasks: Arc<Vec<DownloaderTask>>,
    yt_dlp: String,
    output_dir: String,
    error: Option<String>,
}

impl DownloaderView {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            tasks: Arc::new(Vec::new()),
            yt_dlp: String::new(),
            output_dir: String::new(),
            error: None,
        };
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        match downloader::service() {
            Ok(svc) => {
                self.tasks = Arc::new(svc.tasks().unwrap_or_default());
                match svc.settings_get() {
                    Ok(s) => {
                        self.yt_dlp = s.yt_dlp_path;
                        self.output_dir = s.output_dir;
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }
}

fn status_text(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Pending => "排队",
        TaskStatus::Downloading => "下载中",
        TaskStatus::Paused => "已暂停",
        TaskStatus::Done => "已完成",
        TaskStatus::Error => "失败",
        TaskStatus::Canceled => "已取消",
    }
}

impl Render for DownloaderView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tasks = self.tasks.clone();
        let active = tasks
            .iter()
            .filter(|t| matches!(t.status, TaskStatus::Pending | TaskStatus::Downloading))
            .count();

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Label::new("媒体下载").text_xl().font_semibold())
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Label::new(format!("{} 个任务 · {} 进行中", tasks.len(), active))
                                    .text_sm()
                                    .text_color(rgb(theme::MUTED)),
                            )
                            .child(
                                Button::new("dl-refresh")
                                    .label("刷新")
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        Label::new(format!(
                            "yt-dlp：{}",
                            if self.yt_dlp.is_empty() {
                                "未配置"
                            } else {
                                &self.yt_dlp
                            }
                        ))
                        .text_xs()
                        .text_color(rgb(theme::MUTED)),
                    )
                    .child(
                        Label::new(format!("输出目录：{}", self.output_dir))
                            .text_xs()
                            .text_color(rgb(theme::MUTED)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_y_scrollbar()
                    .rounded_md()
                    .bg(rgb(theme::CARD))
                    .border_1()
                    .border_color(rgb(theme::LINE))
                    .p_3()
                    .children(tasks.iter().rev().take(200).map(|t| {
                        let color = match t.status {
                            TaskStatus::Done => rgb(theme::OK),
                            TaskStatus::Error => rgb(theme::BAD),
                            TaskStatus::Downloading | TaskStatus::Pending => rgb(theme::ACCENT),
                            TaskStatus::Paused | TaskStatus::Canceled => rgb(theme::MUTED),
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .py_2()
                            .border_b_1()
                            .border_color(rgb(theme::LINE))
                            .child(
                                Label::new(status_text(t.status))
                                    .text_xs()
                                    .text_color(color)
                                    .w(px(64.)),
                            )
                            .child(Label::new(t.title.clone()).text_sm().flex_1().truncate())
                            .child(
                                Label::new(format!(
                                    "{:.0}% {} {}",
                                    t.progress, t.speed_text, t.eta_text
                                ))
                                .text_xs()
                                .text_color(rgb(theme::FG2))
                                .w(px(140.)),
                            )
                    })),
            )
            .when(self.error.is_some(), |this| {
                let err = self.error.clone().unwrap_or_default();
                this.child(Label::new(err).text_xs().text_color(rgb(theme::BAD)))
            })
    }
}
