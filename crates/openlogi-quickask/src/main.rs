//! The quick-ask window: a Spotlight-style prompt the Actions Ring opens
//! ([`Action::QuickAsk`] and [`Action::RepoAsk`]). It answers with Claude
//! Code in print mode, streaming the reply under the prompt.
//!
//! The process lives for one window: Escape, closing it, or clicking away
//! after it was focused ends it.
//!
//! [`Action::QuickAsk`]: openlogi_core::binding::Action::QuickAsk
//! [`Action::RepoAsk`]: openlogi_core::binding::Action::RepoAsk

#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod claude;
mod platform;
mod store;
mod view;

use view::Mode;

fn main() {
    let mode = if std::env::args().any(|argument| argument == "repo") {
        Mode::Repository
    } else {
        Mode::Question
    };
    let store = store::Store::load();

    let app = gpui_kit::application().with_assets(Assets);
    app.run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::Theme::sync_system_appearance(None, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if let Err(error) = view::open(store, mode, cx) {
            tracing::error!(%error, "could not open the quick-ask window");
            cx.quit();
        }
        cx.activate(true);
    });
}

// The bar's Lucide glyphs that the widget kit's default set leaves out.
gpui_kit::assets::icon_assets!(BarIcons, [ShieldCheck, SquareArrowOutUpRight, Zap]);

/// The bar's glyphs from OpenLogi's action icons, then its own, then the
/// widget kit's.
struct Assets;

impl gpui::AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = openlogi_ui::action_icons::ActionIcons.load(path)? {
            return Ok(Some(bytes));
        }
        match BarIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        let mut found = openlogi_ui::action_icons::ActionIcons.list(path)?;
        found.extend(BarIcons.list(path)?);
        found.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use gpui::AssetSource as _;

    #[test]
    fn every_icon_the_bar_names_is_embedded() {
        let paths: Vec<&str> = include_str!("view.rs")
            .split('"')
            .filter(|piece| {
                (piece.starts_with("icons/") || piece.starts_with("action-icons/"))
                    && std::path::Path::new(piece)
                        .extension()
                        .is_some_and(|extension| extension == "svg")
            })
            .collect();
        assert!(paths.len() > 10, "found only {paths:?}");
        for path in paths {
            assert!(
                super::Assets.load(path).ok().flatten().is_some(),
                "{path} is not embedded"
            );
        }
    }
}
