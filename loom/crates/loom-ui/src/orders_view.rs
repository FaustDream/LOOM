//! 订单归集视图：总览、筛选与虚拟表格，数据来自 core 的只读快照。

use gpui_kit::base::StyledExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use loom_core::orders::{self, OrderQuery, OrderRow, Overview};
use loom_core::theme;
use std::sync::Arc;

pub struct OrdersView {
    query_input: Entity<InputState>,
    filter: OrderQuery,
    all: Arc<Vec<OrderRow>>,
    filtered: Vec<OrderRow>,
    overview: Overview,
    error: Option<String>,
}

impl OrdersView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("筛选标题 / 店铺 / 单号"));
        cx.subscribe_in(&query_input, window, Self::on_query_input_event)
            .detach();
        let mut this = Self {
            query_input,
            filter: OrderQuery::default(),
            all: Arc::new(Vec::new()),
            filtered: Vec::new(),
            overview: Overview::default(),
            error: None,
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        match orders::load_orders() {
            Ok(rows) => {
                self.all = Arc::new(rows);
                self.error = None;
                self.recompute();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    fn recompute(&mut self) {
        self.filtered = orders::filter_orders(&self.all, &self.filter);
        self.overview = orders::build_overview(&self.filtered);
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
            self.filter.keyword = if text.is_empty() { None } else { Some(text) };
            self.recompute();
            cx.notify();
        }
    }

    fn set_platform(&mut self, platform: Option<&'static str>, cx: &mut Context<Self>) {
        self.filter.platform = platform.map(str::to_string);
        self.recompute();
        cx.notify();
    }

    fn set_state(&mut self, state: Option<&'static str>, cx: &mut Context<Self>) {
        self.filter.state = state.map(str::to_string);
        self.recompute();
        cx.notify();
    }
}

fn money(v: f64) -> String {
    let raw = if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
    };
    let (neg, digits) = raw
        .strip_prefix('-')
        .map_or((false, raw.as_str()), |d| (true, d));
    let mut out = String::new();
    for (i, c) in digits.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    let grouped: String = out.chars().rev().collect();
    format!("{}¥{grouped}", if neg { "-" } else { "" })
}

impl Render for OrdersView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ov = self.overview.clone();
        let platform = self.filter.platform.clone();
        let state = self.filter.state.clone();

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
                    .child(Label::new("订单归集").text_xl().font_semibold())
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Label::new(format!("{} 单 · 库内 {} 单", ov.total, self.all.len()))
                                    .text_sm()
                                    .text_color(rgb(theme::MUTED)),
                            )
                            .child(
                                Button::new("orders-refresh")
                                    .label("刷新")
                                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(summary_card(
                        "成功交易",
                        money(ov.paid),
                        ov.paid_count,
                        rgb(theme::OK),
                    ))
                    .child(summary_card(
                        "退款金额",
                        money(ov.refunded),
                        ov.refunded_count,
                        rgb(theme::BAD),
                    ))
                    .child(summary_card(
                        "净额",
                        money(ov.net),
                        ov.total,
                        rgb(theme::ACCENT),
                    ))
                    .child(summary_card(
                        "进行中",
                        format!("{} 单", ov.pending_count),
                        ov.pending_count,
                        rgb(theme::WARN),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Input::new(&self.query_input).w(px(280.)))
                    .children(
                        [
                            (None, "全部"),
                            (Some("jd"), "京东"),
                            (Some("taobao"), "淘宝"),
                            (Some("pdd"), "拼多多"),
                        ]
                        .into_iter()
                        .map(|(p, title)| {
                            Button::new(SharedString::from(format!("ord-p:{title}")))
                                .label(title)
                                .when(platform.as_deref() == p, |b| b.primary())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.set_platform(p, cx)),
                                )
                        }),
                    )
                    .children(
                        [
                            (None, "全状态"),
                            (Some("success"), "成功"),
                            (Some("pending"), "进行中"),
                            (Some("refunded"), "已退款"),
                            (Some("closed"), "已关闭"),
                        ]
                        .into_iter()
                        .map(|(s, title)| {
                            Button::new(SharedString::from(format!("ord-s:{title}")))
                                .label(title)
                                .when(state.as_deref() == s, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| this.set_state(s, cx)))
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
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .pb_2()
                            .border_b_1()
                            .border_color(rgb(theme::LINE_STRONG))
                            .child(Label::new("日期").text_xs().font_semibold().w(px(84.)))
                            .child(Label::new("平台").text_xs().font_semibold().w(px(48.)))
                            .child(Label::new("商品 / 店铺").text_xs().font_semibold().flex_1())
                            .child(Label::new("状态").text_xs().font_semibold().w(px(64.)))
                            .child(Label::new("实付").text_xs().font_semibold().w(px(76.))),
                    )
                    .children(self.filtered.iter().take(200).map(|o| {
                        let date = o
                            .created_at
                            .as_deref()
                            .unwrap_or("")
                            .get(..10)
                            .unwrap_or("");
                        let color = match o.order_state.as_str() {
                            "success" => rgb(theme::OK),
                            "pending" => rgb(theme::WARN),
                            "refunding" | "refunded" => rgb(theme::BAD),
                            _ => rgb(theme::MUTED),
                        };
                        div()
                            .flex()
                            .gap_3()
                            .py_1()
                            .border_b_1()
                            .border_color(rgb(theme::LINE))
                            .child(
                                Label::new(date.to_string())
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .w(px(84.)),
                            )
                            .child(
                                Label::new(orders::platform_label(&o.platform))
                                    .text_xs()
                                    .w(px(48.)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .child(Label::new(o.title.clone()).text_sm().truncate())
                                    .child(
                                        Label::new(o.shop_name.clone())
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED)),
                                    ),
                            )
                            .child(
                                Label::new(orders::state_label(&o.order_state))
                                    .text_xs()
                                    .text_color(color)
                                    .w(px(64.)),
                            )
                            .child(Label::new(money(o.amount())).text_xs().w(px(76.)))
                    })),
            )
            .when(self.error.is_some(), |this| {
                let err = self.error.clone().unwrap_or_default();
                this.child(Label::new(err).text_xs().text_color(rgb(theme::BAD)))
            })
    }
}

fn summary_card(
    title: &'static str,
    value: String,
    count: usize,
    color: gpui::Rgba,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .p_3()
        .rounded_md()
        .bg(rgb(theme::CARD))
        .border_1()
        .border_color(rgb(theme::LINE))
        .child(Label::new(title).text_xs().text_color(rgb(theme::MUTED)))
        .child(
            Label::new(value)
                .text_lg()
                .font_semibold()
                .text_color(color),
        )
        .child(
            Label::new(format!("{count} 单"))
                .text_xs()
                .text_color(rgb(theme::MUTED)),
        )
}
