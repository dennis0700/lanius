//! The GPUI Kit user interface.
//!
//! `app.rs` holds the root view ([`app::LaniusApp`]) that owns per-window
//! state (input entities, selection, transient "copied" flags) and routes
//! every user action to the [`crate::controller::Controller`]. Each page has
//! its own module rendering a region of that view; `widgets.rs` holds the
//! small compositions they share. All colors, radii and spacing come from the
//! active GPUI Kit theme.

pub mod app;
mod dashboard;
mod logs;
mod mcp;
mod models;
mod settings;
mod sidebar;
mod widgets;

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

// Lucide icons used by the app beyond GPUI Kit's default component set.
gpui_kit::assets::icon_assets!(
    AppIcons,
    [
        Brain,
        CircleArrowUp,
        Download,
        EthernetPort,
        List,
        Plug,
        Power,
        Shuffle,
        Sparkles,
        Terminal,
        Trash,
        Wifi,
    ]
);

/// Asset source for the window: the app's extra icons and logo, falling back
/// to GPUI Kit's bundled component icons.
pub struct Assets;

pub const LOGO_PATH: &str = "lanius/logo.png";

/// Height of the transparent macOS title bar the content extends under,
/// kept free so the traffic lights and the window drag area stay clear.
pub const TITLE_BAR_INSET: gpui_kit::Pixels = if cfg!(target_os = "macos") {
    gpui_kit::px(28.)
} else {
    gpui_kit::px(0.)
};

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == LOGO_PATH {
            return Ok(Some(Cow::Borrowed(include_bytes!("../../assets/logo.png"))));
        }
        if let Some(bytes) = AppIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(AppIcons.list(path)?);
        if LOGO_PATH.starts_with(path) {
            paths.push(LOGO_PATH.into());
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Icons from the full Lucide catalog. Each must also be listed in
/// [`AppIcons`] (or be one of GPUI Kit's default component icons) to render.
pub use gpui_kit::assets::IconName as Lucide;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_icon_resolves() {
        for icon in [
            Lucide::Brain,
            Lucide::CircleArrowUp,
            Lucide::Download,
            Lucide::EthernetPort,
            Lucide::List,
            Lucide::Plug,
            Lucide::Power,
            Lucide::Shuffle,
            Lucide::Sparkles,
            Lucide::Terminal,
            Lucide::Trash,
            Lucide::Wifi,
            // Default component icons.
            Lucide::LayoutDashboard,
            Lucide::Settings,
            Lucide::Copy,
            Lucide::Check,
            Lucide::Eye,
            Lucide::EyeOff,
            Lucide::Globe,
            Lucide::Play,
            Lucide::Plus,
            Lucide::RefreshCw,
            Lucide::ChevronRight,
            Lucide::ChevronDown,
            Lucide::Info,
        ] {
            let path = icon.path();
            assert!(
                Assets.load(&path).unwrap().is_some(),
                "icon {path} is not bundled"
            );
        }
        assert!(Assets.load(LOGO_PATH).unwrap().is_some());
    }
}
