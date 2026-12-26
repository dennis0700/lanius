//! Persistent navigation: brand header, page menu, update button and
//! version footer.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::sidebar::{Sidebar, SidebarFooter, SidebarMenu, SidebarMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, SharedString, Window, div, img};

use super::app::LaniusApp;
use super::{LOGO_PATH, Lucide};
use crate::app_state::Page;

pub fn render(app: &LaniusApp, _: &mut Window, cx: &mut Context<LaniusApp>) -> impl IntoElement {
    let state = &app.state;
    let item = |page: Page, label: String, icon: Lucide, cx: &mut Context<LaniusApp>| {
        SidebarMenuItem::new(label)
            .id(SharedString::new_static(page.id()))
            .icon(icon)
            .active(state.page == page)
            .on_click(cx.listener(move |this, _, _, cx| this.set_page(page, cx)))
    };

    let mut menu = SidebarMenu::new()
        .child(item(
            Page::Dashboard,
            state.t("dashboard"),
            Lucide::LayoutDashboard,
            cx,
        ))
        .child(item(
            Page::Models,
            state.t("supportedModels"),
            Lucide::Sparkles,
            cx,
        ));
    if state.mcp_enabled {
        menu = menu.child(item(Page::Mcp, state.t("tabMcp"), Lucide::Plug, cx));
    }
    menu = menu
        .child(item(Page::Logs, state.t("tabLogs"), Lucide::List, cx))
        .child(item(
            Page::Settings,
            state.t("tabSettings"),
            Lucide::Settings,
            cx,
        ));

    // Plain content rather than SidebarHeader, whose hover fill suggests a
    // clickable control.
    let header = h_flex()
        .gap_3()
        .p_2()
        .mt(super::TITLE_BAR_INSET)
        .child(img(LOGO_PATH).size_9().flex_shrink_0().rounded_full())
        .child(
            v_flex()
                .min_w_0()
                .child(div().text_base().font_semibold().child("Lanius"))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().sidebar_foreground.opacity(0.7))
                        .truncate()
                        .child("Kiro as a Model Provider"),
                ),
        );

    let footer = SidebarFooter::new().child(
        v_flex()
            .w_full()
            .gap_2()
            .when(state.update_available, |this| {
                this.child(
                    Button::new("sidebar-update")
                        .warning()
                        .small()
                        .w_full()
                        .icon(Lucide::CircleArrowUp)
                        .label(format!("v{}", state.update_latest_version))
                        .loading(state.update_installing)
                        .on_click(cx.listener(|this, _, _, _| {
                            this.spawn(|c| async move { c.install_update().await })
                        })),
                )
            })
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_xs()
                    .text_color(cx.theme().sidebar_foreground.opacity(0.7))
                    .child(format!("v{}", crate::api::app_version())),
            ),
    );

    Sidebar::new("lanius-sidebar")
        .collapsible(false)
        .w_56()
        .header(header)
        .footer(footer)
        .child(menu)
}
