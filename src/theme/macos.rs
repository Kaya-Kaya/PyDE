//! GPUI exposes a fixed blur. Use the optional WindowServer radius API on
//! macOS when present; leave GPUI's native material as the fallback.
use gpui::Window;
use objc2::{msg_send, runtime::AnyObject};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::LazyLock;

type Connection = unsafe extern "C" fn() -> u32;
type SetRadius = unsafe extern "C" fn(u32, u32, i32) -> i32;

static API: LazyLock<Option<(Connection, SetRadius)>> = LazyLock::new(|| {
    // SAFETY: resolve both symbols from the loaded system frameworks and
    // check for null before casting to their C signatures.
    unsafe {
        let connection = libc::dlsym(libc::RTLD_DEFAULT, c"CGSMainConnectionID".as_ptr());
        let set = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"CGSSetWindowBackgroundBlurRadius".as_ptr(),
        );
        if connection.is_null() || set.is_null() {
            return None;
        }
        Some((
            std::mem::transmute::<*mut libc::c_void, Connection>(connection),
            std::mem::transmute::<*mut libc::c_void, SetRadius>(set),
        ))
    }
});

pub(super) fn available() -> bool {
    API.is_some()
}

pub(super) fn set_radius(window: &Window, radius: u8) -> bool {
    let Some((connection, set)) = *API else {
        return false;
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return false;
    };
    // SAFETY: GPUI holds the view alive on the AppKit thread for this call.
    unsafe {
        let view = appkit.ns_view.cast::<AnyObject>().as_ref();
        let native: *mut AnyObject = msg_send![view, window];
        if native.is_null() {
            return false;
        }
        let number: isize = msg_send![native, windowNumber];
        number > 0 && set(connection(), number as u32, i32::from(radius)) == 0
    }
}
