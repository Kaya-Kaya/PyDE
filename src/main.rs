mod document;
mod editor;
mod icons;
mod language;
mod notebook;
mod project;
mod python;
mod settings;
mod snippets;
mod theme;
mod workspace;

use gpui::{App, AppContext, Bounds, QuitMode, TaskExt, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;
use gpui_platform::application;

use document::Document;
use workspace::{Projects, bind_keys};

pub(crate) const APP_TITLE: &str = "PyDE";

fn main() -> anyhow::Result<()> {
    let (folder, documents) = Document::from_args()?;
    application()
        .with_assets(icons::SearchAssets::new())
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            language::init_syntax();
            icons::init(cx);
            bind_keys(cx);
            settings::init(cx);
            settings::folder(folder.as_deref(), cx);
            let settings = cx.global::<settings::Settings>().clone();
            let bounds = Bounds::centered(None, size(px(960.0), px(620.0)), cx);
            #[cfg(target_os = "macos")]
            let options = gpui_component::TitleBar::window_options();
            #[cfg(not(target_os = "macos"))]
            let options = WindowOptions::default();
            cx.open_window(
                WindowOptions {
                    #[cfg(target_os = "linux")]
                    icon: icons::window_icon(cx),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_background: theme::backdrop(&settings),
                    ..options
                },
                move |window, cx| {
                    #[cfg(target_os = "macos")]
                    window.set_window_title(APP_TITLE);
                    theme::follow_system(window, cx);
                    let tabs = cx.new(|cx| Projects::new(folder, documents, window, cx));
                    cx.new(|cx| Root::new(tabs, window, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}
