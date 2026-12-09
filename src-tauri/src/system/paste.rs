use crate::system::foreground_window::{
    get_saved_foreground_window, restore_saved_foreground_window,
};
use std::{
    thread,
    time::{Duration, Instant},
};

/// Leaves the final transcript in the clipboard even when focus restoration fails.
pub fn paste_text_to_active_app(text: &str, owner: isize) -> Result<(), String> {
    if text.trim().is_empty() {
        return Ok(());
    }
    set_clipboard_text(text, owner)?;
    let target = get_saved_foreground_window().ok_or(
        "No external application was captured. Use the global shortcut from the target app.",
    )?;
    unsafe {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        while [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
            .iter()
            .any(|key| GetAsyncKeyState(*key as i32) < 0)
        {
            if Instant::now() >= deadline {
                return Err("Release modifier keys, then paste again.".into());
            }
            thread::sleep(Duration::from_millis(15));
        }
    }
    if !restore_saved_foreground_window() {
        return Err("Windows prevented restoring the target app. Text remains copied.".into());
    }
    thread::sleep(Duration::from_millis(80));
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow};
        if IsWindow(target as _) == 0 || GetForegroundWindow() as isize != target {
            return Err("The target application is no longer active. Text remains copied.".into());
        }
    }
    send_paste_shortcut()
}

pub fn set_clipboard_text(text: &str, owner: isize) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let deadline = Instant::now() + Duration::from_millis(500);
        while OpenClipboard(owner as _) == 0 {
            if Instant::now() >= deadline {
                return Err("Clipboard is busy. Try Copy again.".into());
            }
            thread::sleep(Duration::from_millis(15));
        }
        let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        if memory.is_null() {
            CloseClipboard();
            return Err("Clipboard allocation failed.".into());
        }
        let ptr = GlobalLock(memory);
        if ptr.is_null() {
            GlobalFree(memory);
            CloseClipboard();
            return Err("Clipboard lock failed.".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
        GlobalUnlock(memory);
        if EmptyClipboard() == 0 || SetClipboardData(13, memory).is_null() {
            GlobalFree(memory);
            CloseClipboard();
            return Err("Could not write clipboard.".into());
        }
        CloseClipboard();
    }
    Ok(())
}

fn send_paste_shortcut() -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL,
    };
    unsafe {
        let mut inputs: [INPUT; 4] = std::mem::zeroed();
        for (index, (key, flags)) in [
            (VK_CONTROL, 0),
            (0x56, 0),
            (0x56, KEYEVENTF_KEYUP),
            (VK_CONTROL, KEYEVENTF_KEYUP),
        ]
        .into_iter()
        .enumerate()
        {
            inputs[index].r#type = INPUT_KEYBOARD;
            inputs[index].Anonymous.ki = KEYBDINPUT {
                wVk: key,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            };
        }
        let sent = SendInput(4, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
        if sent != 4 {
            return Err("Windows blocked Paste. Text remains in the clipboard.".into());
        }
    }
    Ok(())
}
