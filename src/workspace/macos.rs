//! Route Option+Arrow before AppKit's text input context consumes key-down.
use super::{MoveLinesDown, MoveLinesUp, Workspace};
use block2::RcBlock;
use gpui::{Context, Window};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags as Flags};
use std::ptr::{self, NonNull};

pub(super) fn install_line_shortcuts(window: &Window, cx: &Context<Workspace>) {
    let context = window.to_async(cx);
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| {
        // SAFETY: AppKit supplies a live key-down event for the callback duration.
        let key = unsafe { event.as_ref() };
        let modifiers = Flags::Option | Flags::Shift | Flags::Control | Flags::Command;
        if key.modifierFlags() & modifiers != Flags::Option {
            return event.as_ptr();
        }
        let action: Box<dyn gpui::Action> = match key.keyCode() {
            126 => Box::new(MoveLinesUp),
            125 => Box::new(MoveLinesDown),
            _ => return event.as_ptr(),
        };
        let handled = context.clone().update(|window, cx| {
            if !window.is_window_active() || !window.is_action_available(&*action, cx) {
                return false;
            }
            window.dispatch_action(action, cx);
            true
        });
        if matches!(handled, Ok(true)) {
            ptr::null_mut()
        } else {
            event.as_ptr()
        }
    });
    // SAFETY: This app-local handler returns the original event or null to
    // consume it. Each monitor token is removed once on workspace release.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &handler)
    };
    if let Some(monitor) = monitor {
        cx.on_release(move |_, _| unsafe { NSEvent::removeMonitor(&monitor) })
            .detach();
    }
}
