//! 媒体资料库视图：来源状态与条目概览，采集在后台执行器运行。

use gpui_kit::base::StyledExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use loom_core::app::catalog::{self, CatalogSourceStatus};
use loom_core::app::db::Db;
use loom_core::app::net::RealHttp;
use loom_core::theme;
use std::sync::Arc;

pub struct CatalogView {
    statuses: Arc<Vec<CatalogSourceStatus>>,
    error: Option<String>,
    loading: bool,
    scope: &'static str,
}

impl CatalogView {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            statuses: Arc::new(Vec::new()),
            error: None,
            loading: false,
            scope: "all",
        };
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        cx.notify();
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = async {
                let db = Arc::new(Db::open()?);
                let svc = catalog::Service::new(db, Arc::new(RealHttp::new()));
                svc.status().await
            }
            .await;
            weak.update(cx, |this: &mut Self, cx| {
                this.loading = false;
                match result {
                    Ok(statuses) => {
                        this.statuses = Arc::new(statuses);
                        this.error = None;
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_scope(&mut self, scope: &'static str, cx: &mut Context<Self>) {
        self.scope = scope;
        cx.notify();
    }
}

impl Render for CatalogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let total: i64 = self.statuses.iter().map(|s| s.item_count).sum();
        let enabled = self.statuses.iter().filter(|s| s.enabled).count();
        let scope = self.scope;
        let rows: Vec<_> = self
            .statuses
            .iter()
            .filter(|s| {
                scope == "all"
                    || (scope == "domestic" && s.scope == "domestic")
                    || (scope == "global" && s.scope == "global")
            })
            .cloned()
            .collect();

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
                    .child(Label::new("媒体资料库").text_xl().font_semibold())
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Label::new(format!(
                                    "{} 个来源 · {} 已启用 · {} 条目",
                                    self.statuses.len(),
                                    enabled,
                                    total
                                ))
                                .text_sm()
                                .text_color(rgb(theme::MUTED)),
                            )
                            .child(
                                Button::new("catalog-refresh")
                                    .label(if self.loading { "加载中" } else { "刷新" })
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                            ),
                    ),
            )
            .child(
                div().flex().gap_2().children(
                    [("all", "全部"), ("domestic", "国内"), ("global", "国外")]
                        .into_iter()
                        .map(|(scope, title)| {
                            Button::new(SharedString::from(format!("cat-scope:{title}")))
                                .label(title)
                                .when(self.scope == scope, |b| b.primary())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.set_scope(scope, cx)),
                                )
                        }),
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
                    .children(rows.iter().map(|s| {
                        let color = match s.status.as_str() {
                            "ok" | "success" => rgb(theme::OK),
                            "error" | "failed" => rgb(theme::BAD),
                            "unconfigured" | "unavailable" => rgb(theme::MUTED),
                            _ => rgb(theme::WARN),
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .py_2()
                            .border_b_1()
                            .border_color(rgb(theme::LINE))
                            .child(
                                Label::new(s.label.clone())
                                    .text_sm()
                                    .font_semibold()
                                    .w(px(140.)),
                            )
                            .child(
                                Label::new(s.status.clone())
                                    .text_xs()
                                    .text_color(color)
                                    .w(px(96.)),
                            )
                            .child(
                                Label::new(format!(
                                    "{} 条 · 新增 {} · 更新 {} · 失败 {}",
                                    s.item_count, s.added, s.updated, s.failed
                                ))
                                .text_xs()
                                .text_color(rgb(theme::FG2))
                                .flex_1(),
                            )
                            .child(
                                Label::new(if s.enabled { "启用" } else { "停用" })
                                    .text_xs()
                                    .text_color(if s.enabled {
                                        rgb(theme::ACCENT)
                                    } else {
                                        rgb(theme::MUTED)
                                    }),
                            )
                    })),
            )
            .when(self.error.is_some(), |this| {
                let err = self.error.clone().unwrap_or_default();
                this.child(Label::new(err).text_xs().text_color(rgb(theme::BAD)))
            })
    }
}
