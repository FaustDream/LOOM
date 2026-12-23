//! 日志视图：只消费 core 产出的快照，输入变化与按钮触发刷新，render 不做 I/O。

use gpui_kit::base::StyledExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use loom_core::log::{self, LogFilter, LogLine, LogStats, SavedLogView};
use loom_core::theme;
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct LogSnapshot {
    pub lines: Arc<Vec<LogLine>>,
    pub stats: LogStats,
    pub error: Option<String>,
}

pub struct LogView {
    query_input: Entity<InputState>,
    filter: LogFilter,
    snapshot: LogSnapshot,
    saved_views: Vec<SavedLogView>,
}

impl LogView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("筛选关键词 / key=value"));
        cx.subscribe_in(&query_input, window, Self::on_query_input_event)
            .detach();
        let mut this = Self {
            query_input,
            filter: LogFilter {
                limit: 300,
                ..Default::default()
            },
            snapshot: LogSnapshot::default(),
            saved_views: log::read_saved_views(),
        };
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        match log::query_lines(&self.filter) {
            Ok(lines) => {
                let stats = log::stats_of(&lines);
                self.snapshot = LogSnapshot {
                    lines: Arc::new(lines),
                    stats,
                    error: None,
                };
            }
            Err(e) => {
                self.snapshot.error = Some(e.to_string());
            }
        }
        cx.notify();
    }

    fn on_query_input_event(
        &mut self,
        state: &Entity<InputState>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::Change) {
            let text = state.read(cx).value().trim().to_string();
            self.filter.query = if text.is_empty() { None } else { Some(text) };
            self.refresh(cx);
        }
    }

    fn set_level(&mut self, level: Option<&'static str>, cx: &mut Context<Self>) {
        self.filter.level = level.map(str::to_string);
        self.refresh(cx);
    }

    fn apply_view(&mut self, view: &SavedLogView, cx: &mut Context<Self>) {
        self.filter.level = view.level.clone();
        self.filter.module = view.module.clone();
        self.filter.query = view.query.clone();
        self.filter.label = view.label.clone();
        self.filter.outcome = view.outcome.clone();
        self.filter.limit = view.limit.max(1);
        self.filter.show_ok = view.show_ok;
        self.refresh(cx);
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.filter = LogFilter {
            limit: 300,
            ..Default::default()
        };
        self.refresh(cx);
    }
}

impl Render for LogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.snapshot.clone();
        let level = self.filter.level.clone();
        let views = self.saved_views.clone();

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
                    .child(Label::new("日志").text_xl().font_semibold())
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Label::new(format!(
                                    "共 {} 行 · 异常 {} · 警告 {}",
                                    snap.stats.total, snap.stats.errors, snap.stats.warns
                                ))
                                .text_sm()
                                .text_color(rgb(theme::MUTED)),
                            )
                            .child(
                                Button::new("log-refresh")
                                    .label("刷新")
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                            )
                            .child(
                                Button::new("log-reset")
                                    .label("重置")
                                    .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Input::new(&self.query_input).w(px(320.)))
                    .children(
                        [
                            (None, "全部"),
                            (Some("error"), "异常"),
                            (Some("warn"), "警告"),
                            (Some("info"), "信息"),
                        ]
                        .into_iter()
                        .map(|(lv, title)| {
                            let active = level.as_deref() == lv;
                            Button::new(SharedString::from(format!("log-level:{title}")))
                                .label(title)
                                .when(active, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| this.set_level(lv, cx)))
                        }),
                    ),
            )
            .when(!views.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Label::new("保存视图")
                                .text_xs()
                                .text_color(rgb(theme::MUTED)),
                        )
                        .children(views.iter().map(|v| {
                            let name = v.name.clone();
                            Button::new(SharedString::from(format!("saved-view:{}", v.name)))
                                .label(name.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(view) =
                                        this.saved_views.iter().find(|v| v.name == name)
                                    {
                                        let view = view.clone();
                                        this.apply_view(&view, cx);
                                    }
                                }))
                        })),
                )
            })
            .when(!snap.stats.top_labels.is_empty(), |this| {
                let labels = snap
                    .stats
                    .top_labels
                    .iter()
                    .take(8)
                    .map(|(k, n)| format!("{k} · {n}"))
                    .collect::<Vec<_>>()
                    .join("   ");
                this.child(Label::new(labels).text_xs().text_color(rgb(theme::MUTED)))
            })
            .child(
                div()
                    .flex_1()
                    .overflow_y_scrollbar()
                    .rounded_md()
                    .bg(rgb(theme::CARD))
                    .border_1()
                    .border_color(rgb(theme::LINE))
                    .p_3()
                    .children(snap.lines.iter().rev().take(200).map(|line| {
                        let color = if line.is_error() {
                            rgb(theme::BAD)
                        } else if line.is_warn() {
                            rgb(theme::WARN)
                        } else {
                            rgb(theme::FG2)
                        };
                        let ts = line.ts.get(11..19).unwrap_or(&line.ts);
                        div()
                            .flex()
                            .gap_2()
                            .py_1()
                            .border_b_1()
                            .border_color(rgb(theme::LINE))
                            .child(
                                Label::new(ts.to_string())
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED)),
                            )
                            .child(
                                Label::new(line.level.to_uppercase())
                                    .text_xs()
                                    .text_color(color),
                            )
                            .child(
                                Label::new(line.module.clone())
                                    .text_xs()
                                    .text_color(rgb(theme::ACCENT)),
                            )
                            .child(Label::new(line.message.clone()).text_sm())
                    })),
            )
            .child(
                Label::new("日志来自 data/logs/app.jsonl · v2 协议（trace_id / labels）")
                    .text_xs()
                    .text_color(rgb(theme::MUTED)),
            )
    }
}
