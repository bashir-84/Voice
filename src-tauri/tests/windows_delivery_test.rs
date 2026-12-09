#![cfg(windows)]
use voxlocal_lib::system::{
    foreground_window::set_saved_foreground_window,
    paste::{paste_text_to_active_app, set_clipboard_text},
};
use windows_sys::Win32::System::{
    DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
    Memory::{GlobalLock, GlobalUnlock},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};

#[test]
fn unicode_copy_survives_a_missing_paste_target() {
    unsafe {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let owner = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        assert!(!owner.is_null(), "Could not create clipboard owner");
        let expected = "سلام VoiceClip — می‌خواهم";
        set_clipboard_text(expected, owner as isize).unwrap();
        set_saved_foreground_window(0);
        assert!(paste_text_to_active_app(expected, owner as isize).is_err());
        assert_ne!(OpenClipboard(owner), 0);
        let handle = GetClipboardData(13);
        assert!(!handle.is_null());
        let ptr = GlobalLock(handle) as *const u16;
        assert!(!ptr.is_null());
        let length = expected.encode_utf16().count();
        assert_eq!(
            String::from_utf16_lossy(std::slice::from_raw_parts(ptr, length)),
            expected
        );
        GlobalUnlock(handle);
        CloseClipboard();
        DestroyWindow(owner);
    }
}
