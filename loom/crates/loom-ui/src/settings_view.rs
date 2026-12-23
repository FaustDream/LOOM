//! 设置视图：本机偏好与定时任务规则。

use gpui_kit::base::StyledExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use loom_core::app::db::Db;
use loom_core::app::schedule::{self, Schedule};
use loom_core::prefs::UiPrefs;
use loom_core::theme;
use std::sync::Arc;

pub struct SettingsView {
    prefs: UiPrefs,
    schedules: Arc<Vec<Schedule>>,
    error: Option<String>,
}

impl SettingsView {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            prefs: UiPrefs::load(),
            schedules: Arc::new(Vec::new()),
            error: None,
        };
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        match Db::open() {
            Ok(db) => match schedule::list(&db) {
                Ok(list) => {
                    self.schedules = Arc::new(list);
                    self.error = None;
                }
                Err(e) => self.error = Some(e.to_string()),
            },
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    fn toggle_font(&mut self, cx: &mut Context<Self>) {
        self.prefs.font_large = !self.prefs.font_large;
        self.prefs.save();
        cx.notify();
    }

    fn toggle_notifications(&mut self, cx: &mut Context<Self>) {
        self.prefs.notifications = !self.prefs.notifications;
        self.prefs.save();
        cx.notify();
    }

    fn toggle_schedule(&mut self, id: String, cx: &mut Context<Self>) {
        if let Ok(db) = Db::open()
            && let Ok(list) = schedule::list(&db)
            && let Some(mut item) = list.into_iter().find(|s| s.id == id)
        {
            item.enabled = !item.enabled;
            if let Err(e) = schedule::save(&db, item) {
                self.error = Some(e.to_string());
            }
        }
        self.refresh(cx);
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let schedules = self.schedules.clone();
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .child(Label::new("设置").text_xl().font_semibold())
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("pref-font")
                            .label(if self.prefs.font_large {
                                "大字号：开"
                            } else {
                                "大字号：关"
                            })
                            .when(self.prefs.font_large, |b| b.primary())
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_font(cx))),
                    )
                    .child(
                        Button::new("pref-notify")
                            .label(if self.prefs.notifications {
                                "桌面通知：开"
                            } else {
                                "桌面通知：关"
                            })
                            .when(self.prefs.notifications, |b| b.primary())
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_notifications(cx))),
                    ),
            )
            .child(Label::new("定时任务").text_base().font_semibold())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded_md()
                    .bg(rgb(theme::CARD))
                    .border_1()
                    .border_color(rgb(theme::LINE))
                    .p_3()
                    .children(schedules.iter().map(|s| {
                        let id = s.id.clone();
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .py_2()
                            .border_b_1()
                            .border_color(rgb(theme::LINE))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(Label::new(s.name.clone()).text_sm().font_semibold())
                                    .child(
                                        Label::new(format!(
                                            "{} · {}",
                                            s.rule_text(),
                                            s.action.label()
                                        ))
                                        .text_xs()
                                        .text_color(rgb(theme::MUTED)),
                                    ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("sched:{}", s.id)))
                                    .label(if s.enabled { "已启用" } else { "已停用" })
                                    .when(s.enabled, |b| b.primary())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_schedule(id.clone(), cx)
                                    })),
                            )
                    })),
            )
            .when(self.error.is_some(), |this| {
                let err = self.error.clone().unwrap_or_default();
                this.child(Label::new(err).text_xs().text_color(rgb(theme::BAD)))
            })
    }
}
