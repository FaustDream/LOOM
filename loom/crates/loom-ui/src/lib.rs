//! LOOM 界面层：GPUI Kit 组件与视图，只消费 Arc 快照、只绘制。

pub mod log_view;
pub mod orders_view;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::base::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use loom_core::prefs::{TabKey, UiPrefs};
use loom_core::theme;
use log_view::LogView;
use orders_view::OrdersView;

pub struct LoomShell {
    prefs: UiPrefs,
    log_view: Entity<LogView>,
    orders_view: Entity<OrdersView>,
}

impl LoomShell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            prefs: UiPrefs::load(),
            log_view: cx.new(|cx| LogView::new(window, cx)),
            orders_view: cx.new(|cx| OrdersView::new(window, cx)),
        }
    }

    fn select(&mut self, tab: TabKey, _: &mut Window, cx: &mut Context<Self>) {
        self.prefs.active_tab = tab;
        self.prefs.save();
        cx.notify();
    }
}

impl Render for LoomShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.prefs.active_tab;
        let nav = self.prefs.tab_order.clone();

        div()
            .flex()
            .size_full()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::FG))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(208.0))
                    .gap_4()
                    .p_4()
                    .bg(rgb(theme::SUNKEN))
                    .border_r_1()
                    .border_color(rgb(theme::LINE))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(Label::new("LOOM").text_lg().font_semibold())
                            .child(Label::new("个人工作台").text_xs().text_color(rgb(theme::MUTED))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(nav.into_iter().map(|tab| {
                                let is_active = tab == active;
                                Button::new(SharedString::from(format!("nav:{:?}", tab)))
                                    .w_full()
                                    .label(tab.title())
                                    .when(is_active, |b| b.primary())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select(tab, window, cx)
                                    }))
                            })),
                    ),
            )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap_3()
                            .p_6()
                            .child(Label::new(active.title()).text_xl().font_semibold())
                            .when(active == TabKey::Logs, |this| {
                                this.child(self.log_view.clone())
                            })
                            .when(active == TabKey::Orders, |this| {
                                this.child(self.orders_view.clone())
                            })
                            .when(active != TabKey::Logs && active != TabKey::Orders, |this| {
                                this.child(
                                    Label::new("正在迁入 LOOM · 原生 Rust + GPUI Kit")
                                        .text_sm()
                                        .text_color(rgb(theme::MUTED)),
                                )
                            }),
                    )
    }
}
