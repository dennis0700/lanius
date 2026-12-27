//! Application entry point: runtime bootstrap, the GPUI application, the
//! main window, and the tray event pump.
//!
//! This is the top of the GUI's dependency graph. It owns the Tokio runtime
//! (where [`Controller`] does its async work), the shared [`UiHandle`], and
//! the GPUI application. The window renders [`ui::app::LaniusApp`]; closing
//! it keeps Lanius running in the tray, and the tray (or a second launch)
//! opens it again. `main()` itself contains almost no business logic; it
//! delegates to `controller.rs` (start/stop/restart the embedded gateway,
//! save config, etc.), `tray.rs` (native tray icon/menu), `log_capture.rs`
//! (installs the `tracing` layer that feeds the log view), and, on macOS,
//! `macos.rs` (Dock visibility toggling to match window visibility).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod app_state;
mod autostart;
mod config;
mod controller;
mod examples;
mod i18n;
mod log_capture;
mod logs;
mod mcp;
mod process;
mod server;
mod tray;
mod types;
mod ui;
mod ui_state;
mod updater;

#[cfg(test)]
mod ui_tests;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::component::Theme;
use gpui_kit::{
    App, AppContext as _, AsyncApp, Bounds, KeyBinding, Menu, MenuItem, QuitMode, TitlebarOptions,
    WindowBounds, WindowHandle, WindowOptions, actions, size,
};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use app_state::UiHandle;
use controller::Controller;
use i18n::Translations;
use log_capture::{CaptureLayer, LogBuffer};
use tray::Tray;
use ui::app::LaniusApp;

actions!(lanius, [Quit, CloseWindow]);

/// Default and minimum logical window size.
const WINDOW_SIZE: (f32, f32) = (1180.0, 820.0);
const WINDOW_MIN_SIZE: (f32, f32) = (980.0, 680.0);

/// Application entry point.
///
/// Sets up logging (both the normal terminal formatter and the in-memory
/// [`CaptureLayer`] the log view reads from), builds a multi-threaded Tokio
/// runtime for the controller's async work, starts the controller's
/// bootstrap, then runs the GPUI application until the user quits. Blocks
/// (via `runtime.block_on`) on [`Controller::shutdown`] after the
/// application exits, so the embedded gateway shuts down cleanly.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Must run before anything else touches the gateway port: a second
    // instance would otherwise kill the first while reclaiming it.
    #[cfg(target_os = "windows")]
    let Some(_instance_guard) = windows::acquire_single_instance() else {
        return Ok(());
    };

    let log_buffer = LogBuffer::new();
    tracing_subscriber::registry()
        .with(log_capture::reloadable_filter())
        .with(tracing_subscriber::fmt::layer())
        .with(CaptureLayer::new(log_buffer.clone()))
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();

    let (ui_handle, changes) = UiHandle::new();
    let controller = Controller::new(ui_handle.clone(), Translations::load(), log_buffer);

    {
        let controller = Arc::clone(&controller);
        // Bootstrap (loading config, auto-starting the server, scheduling
        // periodic usage checks) runs in the background so the window can
        // render immediately rather than blocking startup on config I/O.
        handle.spawn(async move {
            controller.bootstrap().await;
        });
    }

    let app = gpui_kit::application()
        .with_assets(ui::Assets)
        // Closing the window keeps Lanius in the tray; it quits only from
        // the tray/app menu.
        .with_quit_mode(QuitMode::Explicit);

    #[cfg(target_os = "windows")]
    let (activate_tx, activate_rx) = futures::channel::mpsc::unbounded::<()>();
    #[cfg(target_os = "windows")]
    windows::listen_for_activation(move || {
        let _ = activate_tx.unbounded_send(());
    });

    {
        let controller = Arc::clone(&controller);
        app.on_reopen(move |cx| {
            let _ = &controller;
            Shell::show(cx);
        });
    }

    app.run({
        let controller = Arc::clone(&controller);
        let handle = handle.clone();
        move |cx: &mut App| {
            gpui_kit::init(cx);
            Theme::sync_system_appearance(None, cx);

            cx.bind_keys([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("cmd-w", CloseWindow, None),
            ]);
            cx.on_action(|_: &Quit, cx| Shell::quit(cx));
            cx.on_action(|_: &CloseWindow, cx| Shell::hide(cx));
            cx.set_menus([Menu::new("Lanius").items([MenuItem::action("Quit Lanius", Quit)])]);

            cx.set_global(Shell {
                ui: ui_handle,
                controller,
                handle,
                window: None,
            });
            Shell::show(cx);

            cx.spawn(async move |cx| forward_changes(changes, cx).await)
                .detach();
            cx.spawn(async move |cx| pump_tray(cx).await).detach();
            #[cfg(target_os = "windows")]
            cx.spawn(async move |cx| {
                let mut activate_rx = activate_rx;
                while activate_rx.next().await.is_some() {
                    cx.update(Shell::show);
                }
            })
            .detach();
        }
    });

    runtime.block_on(async {
        controller.shutdown().await;
    });

    Ok(())
}

/// Application-wide owner of the window and the handles views need.
struct Shell {
    ui: UiHandle,
    controller: Arc<Controller>,
    handle: tokio::runtime::Handle,
    window: Option<WindowHandle<gpui_kit::base::Root>>,
}

impl gpui_kit::Global for Shell {}

impl Shell {
    /// Opens the main window, or brings the existing one to the front.
    fn show(cx: &mut App) {
        #[cfg(target_os = "macos")]
        macos::set_dock_visible(true);

        if let Some(window) = cx.global::<Shell>().window
            && window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }

        let shell = cx.global::<Shell>();
        let (ui, controller, handle) = (
            shell.ui.clone(),
            Arc::clone(&shell.controller),
            shell.handle.clone(),
        );
        let (width, height) = WINDOW_SIZE;
        let (min_width, min_height) = WINDOW_MIN_SIZE;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(width.into(), height.into()),
                cx,
            ))),
            window_min_size: Some(size(min_width.into(), min_height.into())),
            app_id: Some("lanius".into()),
            titlebar: Some(TitlebarOptions {
                // Still names the window in the Window menu and Mission Control.
                title: Some("Lanius".into()),
                // On macOS the title bar is transparent with its text hidden; the
                // content reaches the top edge and AppKit keeps the band
                // draggable (see `ui::TITLE_BAR_INSET`).
                appears_transparent: cfg!(target_os = "macos"),
                ..Default::default()
            }),
            ..Default::default()
        };
        let task = gpui_kit::open_window(options, cx, move |window, cx| {
            // Closing the window removes it; Lanius keeps running in the tray.
            // Follow the system light/dark appearance while the window is open.
            window
                .observe_window_appearance(|window, cx| {
                    Theme::sync_system_appearance(Some(window), cx)
                })
                .detach();
            // Veto the native close and remove the window the way `Shell::hide`
            // does. If AppKit closes it, the resign-key callback it queues
            // runs after GPUI has already dropped the window and logs
            // "handling active status change ...: window not found".
            window.on_window_should_close(cx, |_, cx| {
                cx.defer(Shell::hide);
                false
            });
            cx.new(|cx| LaniusApp::new(ui, controller, handle, window, cx))
        });
        cx.spawn(async move |cx: &mut AsyncApp| {
            if let Ok((window, _)) = task.await
                && let Some(window) = window.downcast::<gpui_kit::base::Root>()
            {
                cx.update(|cx| {
                    cx.global_mut::<Shell>().window = Some(window);
                    cx.activate(true);
                });
            }
        })
        .detach();
    }

    /// Closes the main window; the app keeps running in the tray.
    fn hide(cx: &mut App) {
        if let Some(window) = cx.global_mut::<Shell>().window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        #[cfg(target_os = "macos")]
        macos::set_dock_visible(false);
    }

    fn is_visible(cx: &App) -> bool {
        cx.global::<Shell>().window.is_some()
    }

    /// Stops the gateway and exits.
    fn quit(cx: &mut App) {
        let shell = cx.global::<Shell>();
        let controller = Arc::clone(&shell.controller);
        let handle = shell.handle.clone();
        cx.spawn(async move |cx: &mut AsyncApp| {
            let _ = handle
                .spawn(async move { controller.shutdown().await })
                .await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// Re-renders the window from the latest shared state.
    fn refresh(cx: &mut App) {
        let Some(window) = cx.global::<Shell>().window else {
            return;
        };
        let _ = window.update(cx, |root, window, cx| {
            if let Ok(view) = root.view().clone().downcast::<LaniusApp>() {
                view.update(cx, |view, cx| view.refresh(window, cx));
            }
        });
    }
}

/// Coalesces controller change notifications into at most one refresh per
/// batch of queued messages.
async fn forward_changes(
    mut changes: futures::channel::mpsc::UnboundedReceiver<()>,
    cx: &mut AsyncApp,
) {
    while changes.next().await.is_some() {
        while changes.try_recv().is_ok() {}
        cx.update(Shell::refresh);
    }
}

/// Creates the tray icon and applies staged tray updates on the main thread.
///
/// `tray_icon`'s platform backends are not thread-safe, so the tray is
/// created and polled here rather than from an async task on the Tokio
/// runtime. Creation is retried every tick until it succeeds (some platforms
/// need the event loop running first) unless it has already failed once, in
/// which case the app continues without a tray icon.
async fn pump_tray(cx: &mut AsyncApp) {
    let mut tray: Option<Tray> = None;
    let mut tray_failed = false;
    loop {
        cx.background_executor()
            .timer(Duration::from_millis(200))
            .await;
        cx.update(|cx| {
            let controller = Arc::clone(&cx.global::<Shell>().controller);
            let handle = cx.global::<Shell>().handle.clone();

            if tray.is_none() && !tray_failed {
                let labels = controller.tray_labels();
                match Tray::new(&Controller::tray_labels_ref(&labels)) {
                    Ok(created) => tray = Some(created),
                    Err(e) => {
                        tracing::warn!("tray unavailable: {e}");
                        tray_failed = true;
                    }
                }
            }

            // Drain any updates the controller staged for the tray. The
            // controller cannot touch the tray directly since it lives on
            // this thread.
            let (show, hide, quit) = match controller.tray.lock() {
                Ok(mut shared) => {
                    if let Some(tray) = tray.as_ref() {
                        if let Some(labels) = shared.labels.take() {
                            tray.set_labels(&Controller::tray_labels_ref(&labels));
                        }
                        if let Some(running) = shared.running.take() {
                            tray.set_running(running);
                        }
                        if let Some(text) = shared.usage_text.take() {
                            tray.set_usage(&text);
                        }
                    }
                    (
                        std::mem::take(&mut shared.show_window),
                        std::mem::take(&mut shared.hide_window),
                        std::mem::take(&mut shared.quit),
                    )
                }
                Err(_) => (false, false, false),
            };
            if show {
                Shell::show(cx);
            }
            if hide {
                Shell::hide(cx);
            }
            if quit {
                cx.quit();
                return;
            }

            let Some(tray_icon) = tray.as_ref() else {
                return;
            };
            // Tray menu clicks do real async work (e.g. starting the
            // server), so each is dispatched to the controller on Tokio.
            while let Ok(event) = tray_icon::menu::MenuEvent::receiver().try_recv() {
                if let Some(command) = tray_icon.command_for(&event.id) {
                    let controller = Arc::clone(&controller);
                    handle.spawn(async move {
                        controller.handle_tray_command(command).await;
                    });
                }
            }
            // A double-click on the tray icon toggles the window.
            while let Ok(event) = tray_icon::TrayIconEvent::receiver().try_recv() {
                if matches!(event, tray_icon::TrayIconEvent::DoubleClick { .. }) {
                    if Shell::is_visible(cx) {
                        Shell::hide(cx);
                    } else {
                        Shell::show(cx);
                    }
                }
            }
        });
    }
}
