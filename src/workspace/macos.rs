//! Native window input for the editor and floating tabs.
use super::Tabs;
use block2::RcBlock;
use gpui::{Context, Window};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags as Flags};
use std::ptr::{self, NonNull};

// GPUI caches the last in-window event. Ask AppKit for live window-relative
// coordinates while the pointer is just outside the left edge.
pub(super) fn pointer(window: &Window) -> Option<gpui::Point<gpui::Pixels>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI owns the live NSView and calls this on the main thread.
    let view = unsafe { appkit.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
    let pos = view.window()?.mouseLocationOutsideOfEventStream();
    Some(gpui::point(
        gpui::px(pos.x as f32),
        window.viewport_size().height - gpui::px(pos.y as f32),
    ))
}

pub(super) fn install_line_shortcuts(window: &Window, cx: &Context<Tabs>) {
    let context = window.to_async(cx);
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| {
        // SAFETY: AppKit supplies a live key-down event for the callback duration.
        let key = unsafe { event.as_ref() };
        let modifiers = Flags::Option | Flags::Shift | Flags::Control | Flags::Command;
        if key.modifierFlags() & modifiers != Flags::Option {
            return event.as_ptr();
        }
        let stroke = match key.keyCode() {
            126 => "alt-up",
            125 => "alt-down",
            _ => return event.as_ptr(),
        };
        let handled = context.clone().update(|window, cx| {
            if !window.is_window_active() {
                return false;
            }
            // Resolve through the current keymap so remaps also affect AppKit.
            window.dispatch_keystroke(gpui::Keystroke::parse(stroke).unwrap(), cx)
        });
        if matches!(handled, Ok(true)) {
            ptr::null_mut()
        } else {
            event.as_ptr()
        }
    });
    // SAFETY: This app-local handler returns the original event or null to
    // consume it. Each monitor token is removed once on window release.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &handler)
    };
    if let Some(monitor) = monitor {
        cx.on_release(move |_, _| unsafe { NSEvent::removeMonitor(&monitor) })
            .detach();
    }
}
