mod document;
mod editor;
mod icons;
mod language;
mod python;
mod settings;
mod snippets;
mod theme;
mod workspace;

use gpui::{App, AppContext, Bounds, QuitMode, TaskExt, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;
use gpui_platform::application;

use document::Document;
use workspace::{Workspace, bind_keys};

fn main() -> anyhow::Result<()> {
    let document = Document::from_args()?;
    application()
        .with_assets(icons::SearchAssets::new())
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            language::init_syntax();
            icons::init(cx);
            let settings = settings::Settings::load();
            cx.set_global(settings.clone());
            settings.theme.apply(settings.appearance, cx);
            bind_keys(cx);
            settings::init(cx);
            let bounds = Bounds::centered(None, size(px(960.0), px(620.0)), cx);
            #[cfg(target_os = "macos")]
            let options = gpui_component::TitleBar::window_options();
            #[cfg(not(target_os = "macos"))]
            let options = WindowOptions::default();
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_background: theme::backdrop(&settings),
                    ..options
                },
                move |window, cx| {
                    #[cfg(target_os = "macos")]
                    window.set_window_title("Pyde");
                    theme::follow_system(window, cx);
                    let workspace = cx.new(|cx| Workspace::new(document, window, cx));
                    cx.new(|cx| Root::new(workspace, window, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
    Ok(())
}
