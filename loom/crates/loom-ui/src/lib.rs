//! LOOM 界面层：GPUI Kit 组件与视图，只消费 Arc 快照、只绘制。

pub mod catalog_view;
pub mod downloader_view;
pub mod log_view;
pub mod orders_view;
pub mod settings_view;

use catalog_view::CatalogView;
use downloader_view::DownloaderView;
use gpui_kit::base::StyledExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use log_view::LogView;
use loom_core::prefs::{TabKey, UiPrefs};
use loom_core::theme;
use orders_view::OrdersView;
use settings_view::SettingsView;

pub struct LoomShell {
    prefs: UiPrefs,
    log_view: Entity<LogView>,
    orders_view: Entity<OrdersView>,
    catalog_view: Entity<CatalogView>,
    downloader_view: Entity<DownloaderView>,
    settings_view: Entity<SettingsView>,
    palette_open: bool,
}

impl LoomShell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            prefs: UiPrefs::load(),
            log_view: cx.new(|cx| LogView::new(window, cx)),
            orders_view: cx.new(|cx| OrdersView::new(window, cx)),
            catalog_view: cx.new(|cx| CatalogView::new(window, cx)),
            downloader_view: cx.new(|cx| DownloaderView::new(window, cx)),
            settings_view: cx.new(|cx| SettingsView::new(window, cx)),
            palette_open: false,
        }
    }

    fn select(&mut self, tab: TabKey, _: &mut Window, cx: &mut Context<Self>) {
        self.prefs.active_tab = tab;
        self.prefs.save();
        self.palette_open = false;
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if k.modifiers.control && k.key.eq_ignore_ascii_case("k") {
            self.palette_open = !self.palette_open;
            cx.notify();
            return;
        }
        if k.key == "escape" && self.palette_open {
            self.palette_open = false;
            cx.notify();
            return;
        }
        if k.modifiers == gpui_kit::Modifiers::default() {
            let tab = match k.key.as_str() {
                "1" => Some(TabKey::Logs),
                "2" => Some(TabKey::Orders),
                "3" => Some(TabKey::Catalog),
                "4" => Some(TabKey::Downloader),
                "5" => Some(TabKey::Settings),
                _ => None,
            };
            if let Some(tab) = tab {
                self.select(tab, window, cx);
            }
        }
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
            .key_context("LoomRoot")
            .on_key_down(cx.listener(Self::on_key))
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
                            .child(
                                Label::new("个人工作台")
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED)),
                            ),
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
                    .when(active == TabKey::Logs, |this| {
                        this.child(self.log_view.clone())
                    })
                    .when(active == TabKey::Orders, |this| {
                        this.child(self.orders_view.clone())
                    })
                    .when(active == TabKey::Catalog, |this| {
                        this.child(self.catalog_view.clone())
                    })
                    .when(active == TabKey::Downloader, |this| {
                        this.child(self.downloader_view.clone())
                    })
                    .when(active == TabKey::Settings, |this| {
                        this.child(self.settings_view.clone())
                    }),
            )
            .when(self.palette_open, |this| {
                this.child(
                    div()
                        .absolute()
                        .top(px(72.))
                        .left(px(224.))
                        .w(px(320.))
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(theme::CARD))
                        .border_1()
                        .border_color(rgb(theme::LINE_STRONG))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            Label::new("命令面板 · 跳转到能力（或按数字键 1-5）")
                                .text_xs()
                                .text_color(rgb(theme::MUTED)),
                        )
                        .children(TabKey::ALL.into_iter().enumerate().map(|(i, tab)| {
                            Button::new(SharedString::from(format!("palette:{:?}", tab)))
                                .label(format!("{}  {}", i + 1, tab.title()))
                                .w_full()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select(tab, window, cx)
                                }))
                        })),
                )
            })
    }
}
