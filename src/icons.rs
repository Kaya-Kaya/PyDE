//! Shared Symbols Nerd Font glyphs. Run `python3 assets/build_icons.py` after additions.
use gpui::{App, ParentElement, Styled, div, rems};
mod files;
mod search;
pub(crate) use search::SearchAssets;

pub(crate) const FAMILY: &str = "Pyde Icons";
const FONT: &[u8] = include_bytes!("../assets/pyde-icons.ttf");
#[cfg(any(target_os = "macos", target_os = "linux", test))]
const APP_ICON: &[u8] = include_bytes!("../assets/pyde.svg");

pub(crate) fn init(cx: &App) {
    #[cfg(target_os = "macos")]
    set_app_icon();
    cx.text_system()
        .add_fonts(vec![std::borrow::Cow::Borrowed(FONT)])
        .expect("invalid bundled icon font");
}

#[cfg(target_os = "macos")]
fn set_app_icon() {
    use objc2::{AnyThread, MainThreadMarker, class, msg_send, rc::Retained};
    use objc2_app_kit::{NSApplication, NSImage};

    let main = MainThreadMarker::new().expect("AppKit startup must run on the main thread");
    // SAFETY: NSData copies exactly the embedded SVG bytes from this valid slice.
    let data: Retained<_> = unsafe {
        msg_send![class!(NSData), dataWithBytes: APP_ICON.as_ptr().cast::<std::ffi::c_void>(), length: APP_ICON.len()]
    };
    if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &*data) {
        let app = NSApplication::sharedApplication(main);
        // SAFETY: The image is non-null and the application is on its main thread.
        unsafe { app.setApplicationIconImage(Some(&icon)) };
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn window_icon(cx: &App) -> Option<std::sync::Arc<image::RgbaImage>> {
    let frame = cx.svg_renderer().render_single_frame(APP_ICON, 0.25).ok()?;
    let size = frame.size(0);
    let mut bytes = frame.as_bytes(0)?.to_vec();
    // GPUI renders BGRA, while X11's WindowOptions expects RGBA.
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, bytes).map(Into::into)
}

#[gpui::test]
fn window_icon_has_transparent_corners_and_a_blue_mark(cx: &mut gpui::TestAppContext) {
    let icon = cx.update(|cx| window_icon(cx).unwrap());
    let (width, height) = icon.dimensions();
    assert_eq!(width, height);
    assert_eq!(icon.get_pixel(0, 0)[3], 0);
    let mark = icon.get_pixel(width / 4, height / 2);
    assert!(mark[2] > mark[0] && mark[3] == 255);
}

#[derive(Clone, Copy)]
pub(crate) enum Icon {
    Run,
    Stop,
    Debug,
    StepInto,
    StepOver,
    Continue,
    Watch,
    Close,
    Check,
    Lightbulb,
    Gear,
    Plus,
    NewTab,
    TabKey,
    BackspaceKey,
    Minus,
    DragHandle,
    Sidebar,
    Pin,
    Folder,
    FileExplorer,
    OpenFolder,
    Search,
    FileFind,
    Grep,
    File,
    Python,
    Notebook,
    Code,
    JavaScript,
    Java,
    Html,
    Css,
    Terminal,
    ShellScript,
    ActionPalette,
    ActionPrompt,
    Zsh,
    Bash,
    Fish,
    PowerShell,
    CommandPrompt,
    GitBash,
    LinuxTerminal,
    Json,
    Markdown,
    Text,
    Csv,
    Database,
    Image,
    Pdf,
    Archive,
    Binary,
    Audio,
    Video,
    Git,
    Up,
    Down,
    Right,
    Circle,
    CircularReference,
    Error,
    Warning,
    Info,
    MatchCase,
    WholeWord,
    Replace,
    PreviousMatch,
    NextMatch,
    System,
    Moon,
    Sun,
}

impl Icon {
    fn logo_svg(cx: &App) -> gpui::Svg {
        use gpui_component::ActiveTheme;
        let theme = cx.theme();
        gpui::svg()
            .data(include_bytes!("../assets/pyde-mono.svg"))
            .text_color(
                theme
                    .highlight_theme
                    .style
                    .editor_foreground
                    .unwrap_or(theme.foreground),
            )
    }

    pub fn logo(cx: &App) -> gpui::Svg {
        Self::logo_svg(cx).size(crate::workspace::typography::interface(cx) * 10.)
    }

    #[cfg(target_os = "macos")]
    pub fn title_logo(cx: &App) -> gpui::Svg {
        let size = crate::workspace::typography::interface(cx) * 1.25;
        Self::logo_svg(cx).size(size.min(gpui_component::TITLE_BAR_HEIGHT * 0.7))
    }

    pub fn disclosure(open: bool) -> Self {
        if open { Self::Down } else { Self::Right }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Run => "\u{f04b}",
            Self::Stop => "\u{f04d}",
            Self::Debug => "\u{f188}",
            Self::StepInto => "\u{ead4}",
            Self::StepOver => "\u{ead6}",
            Self::Continue => "\u{eacf}",
            Self::Watch => "\u{f06e}",
            Self::Close => "\u{f00d}",
            Self::Check => "\u{f00c}",
            Self::Lightbulb => "\u{f0eb}",
            Self::Gear => "\u{f013}",
            Self::Plus => "\u{f067}",
            Self::NewTab => "\u{f04e9}",
            Self::TabKey => "\u{f0312}",
            Self::BackspaceKey => "\u{f006e}",
            Self::Minus => "\u{f068}",
            Self::DragHandle => "\u{f0c9}",
            Self::Sidebar => "\u{ebf3}",
            Self::Pin => "\u{f08d}",
            Self::Folder => "\u{f07b}",
            Self::FileExplorer => "\u{f0645}",
            Self::OpenFolder => "\u{f07c}",
            Self::Search => "\u{f002}",
            Self::FileFind => "\u{f0969}",
            Self::Grep => "\u{f0fb9}",
            Self::File => "\u{f15b}",
            Self::Python => "\u{f0320}",
            Self::Notebook => "\u{e80f}",
            Self::Code => "\u{eae9}",
            Self::JavaScript => "\u{f2ee}",
            Self::Java => "\u{edaf}",
            Self::Html => "\u{f13b}",
            Self::Css => "\u{f13c}",
            Self::Terminal => "\u{ea85}",
            Self::ShellScript => "\u{e795}",
            Self::ActionPalette => "\u{f120}",
            Self::ActionPrompt => "\u{edfb}",
            Self::Zsh => "\u{e957}",
            Self::Bash => "\u{ebca}",
            Self::Fish => "\u{ee41}",
            Self::PowerShell => "\u{ebc7}",
            Self::CommandPrompt => "\u{ebc4}",
            Self::GitBash => "\u{ec71}",
            Self::LinuxTerminal => "\u{ebc6}",
            Self::Json => "\u{eb0f}",
            Self::Markdown => "\u{eb1d}",
            Self::Text => "\u{f15c}",
            Self::Csv => "\u{eefc}",
            Self::Database => "\u{eace}",
            Self::Image => "\u{f1c5}",
            Self::Pdf => "\u{f1c1}",
            Self::Archive => "\u{eaef}",
            Self::Binary => "\u{eae8}",
            Self::Audio => "\u{f1c7}",
            Self::Video => "\u{f1c8}",
            Self::Git => "\u{efa0}",
            Self::Up => "\u{f0d8}",
            Self::Down => "\u{f0d7}",
            Self::Right => "\u{f0da}",
            Self::Circle => "\u{f111}",
            Self::CircularReference => "\u{f0e2}",
            Self::Error => "\u{ea87}",
            Self::Warning => "\u{ea6c}",
            Self::Info => "\u{ea74}",
            Self::MatchCase => "\u{eab1}",
            Self::WholeWord => "\u{eb7e}",
            Self::Replace => "\u{eb3d}",
            Self::PreviousMatch => "\u{eab5}",
            Self::NextMatch => "\u{eab6}",
            Self::System => "\u{f108}",
            Self::Moon => "\u{f186}",
            Self::Sun => "\u{f185}",
        }
    }

    pub fn dot(self) -> gpui::Div {
        self.scaled(0.5)
    }
    pub fn small(self) -> gpui::Div {
        self.scaled(0.75)
    }
    pub fn compact(self) -> gpui::Div {
        self.scaled(0.875)
    }
    pub fn normal(self) -> gpui::Div {
        self.scaled(1.)
    }
    pub fn medium(self) -> gpui::Div {
        self.scaled(1.0625)
    }
    pub fn large(self) -> gpui::Div {
        self.scaled(1.25)
    }
    pub fn display(self) -> gpui::Div {
        self.scaled(1.625)
    }

    // The root rem follows typography::component_base. Scale the glyph and
    // its line box together so changes apply even in nested text styles.
    fn scaled(self, factor: f32) -> gpui::Div {
        let size = factor * 0.875;
        div()
            .flex_shrink_0()
            .font_family(FAMILY)
            .font_weight(gpui::FontWeight::NORMAL)
            .text_size(rems(size))
            .line_height(rems(size + 0.125))
            .w(rems(size + 0.125))
            .text_center()
            .child(self.glyph())
    }

    pub fn paint_marker(
        self,
        center: gpui::Point<gpui::Pixels>,
        color: gpui::Hsla,
        window: &mut gpui::Window,
        cx: &mut App,
    ) {
        let size = crate::workspace::typography::interface(cx) * 0.75;
        let glyph = self.glyph();
        let mut run = window.text_style().to_run(glyph.len());
        run.font = gpui::font(FAMILY);
        run.color = color;
        let line = window
            .text_system()
            .shape_line(glyph.into(), size, &[run], None);
        let origin = center - gpui::point(line.width() / 2., size / 2.);
        let _ = line.paint(origin, size, gpui::TextAlign::Left, None, window, cx);
    }
}
