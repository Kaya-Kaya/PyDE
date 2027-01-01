//! Fit form windows to their natural height, leaving oversized forms scrollable.
use gpui::{App, Context, Div, ParentElement, Styled, Window, div, px};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Default)]
pub(super) struct Height(Rc<Cell<Option<gpui::Pixels>>>);

/// Lay out changes before the display callback can present the new controls
/// at the previous size. Only resize when the measured height changes.
pub(super) fn watch<T: 'static>(window: &Window, cx: &mut Context<T>) -> Height {
    let height = Height::default();
    #[cfg(not(target_os = "macos"))]
    let _ = (window, cx);
    #[cfg(target_os = "macos")]
    if let Some(resize) = super::macos::dialog_resizer(window) {
        let handle = window.window_handle();
        let measured = height.clone();
        cx.observe_self(move |_, cx| {
            let measured = measured.clone();
            let resize = resize.clone();
            cx.spawn(async move |_, cx| {
                let Ok(Some(height)) = handle.update(cx, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    measured.0.take()
                }) else {
                    return;
                };
                // AppKit calls back into GPUI during resize. Release the window
                // borrow first, but stay in the same main-thread task.
                resize(height);
            })
            .detach();
        })
        .detach();
    }
    height
}

pub(super) fn fit(frame: Div, window: &Window, cx: &App, measured: &Height) -> Div {
    let measured = measured.clone();
    let limit = window
        .display(cx)
        .map_or(window.viewport_size().height, |display| {
            display.visible_bounds().size.height * 0.9
        });
    // Measure a non-shrinking child so the previous window height doesn't
    // constrain the next layout when controls are expanded or hidden.
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(frame.w_full().flex_shrink_0().max_h(limit))
        .on_children_prepainted(move |children, window, _| {
            let Some(content) = children.first() else {
                return;
            };
            let height = content.size.height.ceil();
            if height <= px(0.) || (window.viewport_size().height - height).abs() < px(1.) {
                measured.0.set(None);
                return;
            }
            // Initial layout, theme updates and platforms without a native resizer.
            if measured.0.replace(Some(height)).is_some() {
                return;
            }
            let pending = measured.clone();
            window.on_next_frame(move |window, _| {
                if let Some(height) = pending.0.take() {
                    window.resize(gpui::size(window.viewport_size().width, height));
                }
            });
        })
}
