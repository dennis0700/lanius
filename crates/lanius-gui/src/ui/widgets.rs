//! Small compositions shared by several pages. Everything here reads its
//! colors, radii and spacing from the active GPUI Kit theme.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, IntoElement, SharedString, Stateful, div};

/// The rounded surface every page section sits on.
pub fn panel(cx: &App) -> Div {
    v_flex()
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius_lg)
}

/// Section heading with an optional leading icon.
pub fn section_title(icon: Option<Icon>, title: impl Into<SharedString>, cx: &App) -> Div {
    gpui_kit::component::h_flex()
        .gap_2()
        .text_base()
        .font_semibold()
        .text_color(cx.theme().foreground)
        .when_some(icon, |this, icon| {
            this.child(icon.small().text_color(cx.theme().muted_foreground))
        })
        .child(title.into())
}

/// Muted supporting text.
pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// A read-only block of monospace text, such as a code example or a client
/// config snippet. Scrolls on both axes when the text is larger than the box.
pub fn code_block(
    id: impl Into<gpui_kit::ElementId>,
    code: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    use gpui_kit::component::scroll::ScrollableElement as _;
    div()
        .id(id)
        .size_full()
        .p_4()
        .rounded(cx.theme().radius)
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(cx.theme().mono_font_size)
        .text_color(cx.theme().foreground)
        .child(div().whitespace_nowrap().child(code.into()))
        .overflow_scrollbar()
        .into_any_element()
}

/// Centered placeholder for an empty or not-yet-loaded region.
pub fn empty_state(icon: Icon, message: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size_12()
                .rounded_full()
                .bg(cx.theme().muted)
                .child(icon.text_color(cx.theme().muted_foreground)),
        )
        .child(muted(message, cx))
}

/// An info icon that shows `text` on hover, placed after a label in place
/// of a description line.
pub fn hint(id: impl Into<SharedString>, text: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let id: SharedString = id.into();
    let text: SharedString = text.into();
    div()
        .id(SharedString::from(format!("{id}-hint")))
        .flex()
        .items_center()
        .aria_label(text.clone())
        .child(
            Icon::new(super::Lucide::Info)
                .xsmall()
                .text_color(cx.theme().muted_foreground),
        )
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}

/// A label, an optional hint icon, and their row of text.
fn label_with_hint(
    id: &SharedString,
    label: SharedString,
    description: Option<SharedString>,
    cx: &App,
) -> Div {
    gpui_kit::component::h_flex()
        .gap_1p5()
        .child(
            div()
                .text_sm()
                .font_medium()
                .text_color(cx.theme().foreground)
                .child(label),
        )
        .when_some(description, |this, text| {
            this.child(hint(id.clone(), text, cx))
        })
}

/// A label on the left, with its description in a hover hint, and a
/// control on the right.
pub fn setting_row(
    icon: Option<Icon>,
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let label: SharedString = label.into();
    gpui_kit::component::h_flex()
        .w_full()
        .gap_4()
        .justify_between()
        .child(
            gpui_kit::component::h_flex()
                .flex_1()
                .min_w_0()
                .gap_3()
                .when_some(icon, |this, icon| {
                    this.child(icon.text_color(cx.theme().muted_foreground))
                })
                .child(label_with_hint(&label, label.clone(), description, cx)),
        )
        .child(div().flex_shrink_0().child(control))
}

/// Label above a form control.
pub fn field(label: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    field_with_hint(label, None, control, cx)
}

/// Label above a form control, with an optional hover hint after the label.
pub fn field_with_hint(
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let label: SharedString = label.into();
    v_flex()
        .gap_1p5()
        .child(label_with_hint(&label, label.clone(), hint, cx))
        .child(control)
}

/// Inline error text.
pub fn error_text(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().danger)
        .child(text.into())
}
