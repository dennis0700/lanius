//! Models page: the gateway's model list with per-model enable switches.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, h_flex, separator::Separator, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, IntoElement, SharedString, Window, div};

use super::Lucide;
use super::app::LaniusApp;
use super::widgets::{empty_state, panel, section_title};
use crate::types::ModelRow;

pub fn render(app: &LaniusApp, _: &mut Window, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let total = s.models.len() + s.disabled_models.len();
    let title = if total > 0 {
        format!("{total} {}", s.t("supportedModels"))
    } else {
        s.t("supportedModels")
    };

    let body: AnyElement = if s.models_loading && total == 0 {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(Spinner::new())
            .into_any_element()
    } else if total == 0 {
        empty_state(Icon::new(Lucide::Sparkles), s.t("readyToInitialize"), cx).into_any_element()
    } else {
        let mut list = v_flex().gap_1().pr_3();
        for model in &s.models {
            list = list.child(model_row(app, model, cx));
        }
        if !s.disabled_models.is_empty() {
            let open = app.show_disabled_models;
            list = list.child(Separator::horizontal().my_2()).child(
                Button::new("toggle-disabled-models")
                    .ghost()
                    .small()
                    .icon(if open {
                        Lucide::ChevronDown
                    } else {
                        Lucide::ChevronRight
                    })
                    .label(format!(
                        "{} ({})",
                        s.t("modelsDisabled"),
                        s.disabled_models.len()
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_disabled_models = !this.show_disabled_models;
                        cx.notify();
                    })),
            );
            if open {
                for model in &s.disabled_models {
                    list = list.child(model_row(app, model, cx));
                }
            }
        }
        div()
            .id("models-scroll")
            .flex_1()
            .min_h_0()
            .child(list)
            .overflow_y_scrollbar()
            .into_any_element()
    };

    panel(cx)
        .size_full()
        .p_6()
        .gap_4()
        .child(section_title(Some(Icon::new(Lucide::Sparkles)), title, cx))
        .child(Separator::horizontal())
        .child(body)
}

fn model_row(app: &LaniusApp, model: &ModelRow, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let s = &app.state;
    let id = SharedString::from(model.id.clone());
    let enabled = !model.excluded;

    h_flex()
        .id(id.clone())
        .w_full()
        .gap_3()
        .px_3()
        .py_2()
        .rounded(cx.theme().radius)
        .hover(|this| this.bg(cx.theme().muted))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .when(!enabled, |this| this.opacity(0.5))
                .child(
                    div()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_sm()
                        .truncate()
                        .child(id.clone()),
                )
                .when(!model.description.is_empty(), |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(model.description.clone()),
                    )
                }),
        )
        .when(model.supports_thinking, |this| {
            this.child(
                div()
                    .id((SharedString::from(format!("{id}-thinking")), 0usize))
                    .child(
                        Icon::new(Lucide::Brain)
                            .small()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .tooltip({
                        let text = s.t("supportsThinking");
                        move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(text.clone())
                                .build(window, cx)
                        }
                    }),
            )
        })
        .when(!model.rate_text.is_empty(), |this| {
            this.child(Tag::secondary().small().child(model.rate_text.clone()))
        })
        .child({
            let id = model.id.clone();
            Switch::new((SharedString::from(format!("{}-enabled", model.id)), 0usize))
                .small()
                .checked(enabled)
                .accessibility_label(format!("{} {}", s.t("modelEnabled"), model.id))
                .on_change(cx.listener(move |this, checked: &bool, _, _| {
                    let id = id.clone();
                    let checked = *checked;
                    this.spawn(move |c| async move { c.set_model_enabled(id, checked).await });
                }))
        })
        .child({
            let id = model.id.clone();
            Button::new((SharedString::from(format!("{}-copy", model.id)), 0usize))
                .ghost()
                .xsmall()
                .icon(Lucide::Copy)
                .accessibility_label(s.t("copy"))
                .on_click(move |_, _, _| crate::controller::copy_to_clipboard(&id))
        })
}
