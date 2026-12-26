//! UI integration tests: render the real [`LaniusApp`] in a headless GPUI
//! window, drive it with pointer and keyboard events, and check what the
//! view shows and what it hands to the shared state.
//!
//! The controller is constructed but never bootstrapped, so no gateway is
//! started and no config file is read or written.

use std::sync::Arc;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions,
    px, size,
};

use crate::app_state::{Page, UiHandle};
use crate::controller::Controller;
use crate::i18n::Translations;
use crate::log_capture::LogBuffer;
use crate::types::{LogRow, McpServerRow};
use crate::ui::app::LaniusApp;

struct Harness {
    ui: UiHandle,
    window: AnyWindowHandle,
    view: Entity<LaniusApp>,
    _runtime: tokio::runtime::Runtime,
}

async fn open(cx: &mut TestAppContext, setup: impl FnOnce(&UiHandle)) -> Harness {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (ui, _changes) = UiHandle::new();
    let mut translations = Translations::load();
    translations.set_language("en");
    let table = Arc::new(translations.snapshot());
    ui.update(|s| {
        s.tr = table;
        s.config_loading = false;
        s.languages = vec!["English".into(), "中文".into()];
    });
    setup(&ui);

    let controller = Controller::new(ui.clone(), translations, LogBuffer::new());
    let handle = runtime.handle().clone();
    cx.update(gpui_kit::init);
    let (window, view) = cx
        .update(|cx| {
            let ui = ui.clone();
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1180.), px(820.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| cx.new(|cx| LaniusApp::new(ui, controller, handle, window, cx)),
            )
        })
        .await
        .expect("open test window");
    Harness {
        ui,
        window,
        view,
        _runtime: runtime,
    }
}

/// Copies the shared state into the view, as the shell does on a change.
fn refresh(h: &Harness, cx: &mut TestAppContext) {
    let view = h.view.clone();
    cx.update_window(h.window, |_, window, cx| {
        view.update(cx, |view, cx| view.refresh(window, cx));
        window.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
async fn power_button_reflects_the_server_state(cx: &mut TestAppContext) {
    let h = open(cx, |ui| ui.update(|s| s.can_start = false)).await;
    cx.update_window(h.window, |_, window, cx| {
        window.render_frame(cx);
        let button = window.find(("power-button", 0usize));
        assert_eq!(button.label(), Some("STOPPED"));
        assert_eq!(
            button.disabled(),
            Some(true),
            "without an API key the server cannot start"
        );
    })
    .unwrap();

    h.ui.update(|s| {
        s.is_running = true;
        s.can_start = true;
    });
    refresh(&h, cx);
    cx.update_window(h.window, |_, window, cx| {
        window.render_frame(cx);
        let button = window.find(("power-button", 1usize));
        assert_eq!(button.label(), Some("ONLINE"));
        assert_ne!(button.disabled(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
async fn settings_switch_updates_the_form(cx: &mut TestAppContext) {
    let h = open(cx, |ui| ui.update(|s| s.page = Page::Settings)).await;
    cx.update_window(h.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("auto-launch").checked(), Some(false));
        window.click("auto-launch", cx);
        assert_eq!(window.find("auto-launch").checked(), Some(true));
    })
    .unwrap();
    assert!(
        h.ui.read(|s| s.form.auto_launch),
        "the edit reaches the shared form"
    );
}

#[gpui_kit::test]
async fn mcp_editor_opens_and_cancels(cx: &mut TestAppContext) {
    let h = open(cx, |ui| {
        ui.update(|s| {
            s.page = Page::Mcp;
            s.mcp_enabled = true;
            s.mcp_servers = vec![McpServerRow {
                name: "fetch".into(),
                transport: "STDIO".into(),
                scope: "shared".into(),
                target: "uvx mcp-server-fetch".into(),
                enabled: true,
                ..Default::default()
            }];
            s.mcp_editing = true;
            s.mcp_form = crate::mcp::blank_form();
        })
    })
    .await;
    cx.update_window(h.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("mcp-save").is_some());
        assert!(
            window.try_find("mcp-delete").is_none(),
            "a new server cannot be deleted"
        );
        window.click("mcp-cancel", cx);
        assert!(window.try_find("mcp-save").is_none());
        assert!(window.find_by_label("Edit server fetch").visible());
    })
    .unwrap();
    assert!(!h.ui.read(|s| s.mcp_editing));
}

#[gpui_kit::test]
async fn full_log_buffer_still_shows_new_lines(cx: &mut TestAppContext) {
    let rows = |first: usize| {
        (first..first + 3)
            .map(|i| LogRow {
                time: String::new(),
                text: format!("line {i}"),
            })
            .collect::<Vec<_>>()
    };
    let h = open(cx, |ui| {
        ui.update(|s| {
            s.page = Page::Logs;
            s.logs = rows(0);
            s.logs_revision = 1;
        })
    })
    .await;
    cx.update_window(h.window, |_, window, cx| window.render_frame(cx))
        .unwrap();

    // Same length, new content: what a full, capped buffer looks like.
    h.ui.update(|s| {
        s.logs = rows(10);
        s.logs_revision = 2;
    });
    refresh(&h, cx);
    cx.update(|cx| {
        let view = h.view.read(cx);
        assert_eq!(view.log_rows_shown(), 3);
        assert_eq!(
            view.log_revision_shown(),
            2,
            "the list was reset for new content"
        );
    });
}

#[gpui_kit::test]
async fn log_lines_can_be_selected_and_copied(cx: &mut TestAppContext) {
    let h = open(cx, |ui| {
        ui.update(|s| {
            s.page = Page::Logs;
            s.logs = vec![
                LogRow {
                    time: "10:00:00".into(),
                    text: "first line".into(),
                },
                LogRow {
                    time: "10:00:01".into(),
                    text: "second line".into(),
                },
            ];
            s.logs_revision = 1;
        })
    })
    .await;
    cx.update_window(h.window, |_, window, cx| {
        window.render_frame(cx);
        let first = window.find(("log-row", 0usize)).bounds();
        let second = window.find(("log-row", 1usize)).bounds();
        // From the first entry's time to the end of the second message.
        window.drag(
            gpui_kit::point(first.left() + px(26.), first.center().y),
            gpui_kit::point(first.left() + px(400.), second.center().y),
            cx,
        );
        window.render_frame(cx);
        // Root binds Cmd/Ctrl-C to copy exactly this window selection.
        let selected = gpui_kit::base::TextSelection::selected_text(window, cx);
        assert!(selected.contains("first line"), "selected {selected:?}");
        assert!(selected.contains("second line"), "selected {selected:?}");
    })
    .unwrap();
}
