//! Stands in for gio-sys, so that Windows does not load GIO with beam. See vendor/gio-sys.md.

/// GLib's number for no type at all. Nothing can be of this type.
const NONE: usize = 0;

pub fn g_initable_get_type() -> usize {
    NONE
}

pub fn g_async_initable_get_type() -> usize {
    NONE
}
