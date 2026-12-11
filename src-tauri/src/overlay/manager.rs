use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize};

pub struct OverlayManager;

impl OverlayManager {
    /// Shows the floating quick dictation overlay window.
    /// If `no_activate` is true (e.g. during Push-to-Talk recording), the window is displayed
    /// without stealing input focus from the active foreground application.
    pub fn show(app: &AppHandle, no_activate: bool) -> Result<(), String> {
        let window = app
            .get_webview_window("quick-dictation")
            .ok_or_else(|| "Quick dictation window not found".to_string())?;

        // Ensure window is always on top and visible

        if no_activate {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
                SWP_SHOWWINDOW, SW_SHOWNOACTIVATE,
            };
            let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as _;
            unsafe {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            }
        } else {
            window
                .show()
                .map_err(|e| format!("Failed to show overlay: {e}"))?;
            let _ = window.unminimize();
            let _ = window.set_focus();
        }

        log::info!("Overlay window shown and focused.");
        Ok(())
    }

    /// Hides the floating quick dictation overlay window.
    pub fn hide(app: &AppHandle) -> Result<(), String> {
        let window = app
            .get_webview_window("quick-dictation")
            .ok_or_else(|| "Quick dictation window not found".to_string())?;

        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
            let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as _;
            unsafe { ShowWindow(hwnd, SW_HIDE); }
        }
        #[cfg(not(windows))]
        window.hide().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn position(app: &AppHandle, width: f64, height: f64, at_cursor: bool) {
        let Some(window) = app.get_webview_window("quick-dictation") else { return };
        let monitor = if at_cursor {
            app.cursor_position().ok().and_then(|point| {
                app.monitor_from_point(point.x, point.y).ok().flatten()
            })
        } else {
            window.current_monitor().ok().flatten()
        };
        let Some(monitor) = monitor.or_else(|| app.primary_monitor().ok().flatten()) else { return };
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let width = (width * scale).round().clamp(1.0, f64::from(area.size.width) * 0.4) as u32;
        let height = (height * scale).round().clamp(1.0, f64::from(area.size.height) * 0.6) as u32;
        let _ = window.set_size(PhysicalSize::new(width, height));
        let _ = window.set_position(PhysicalPosition::new(
            area.position.x + (area.size.width as i32 - width as i32) / 2,
            area.position.y + (18.0 * scale).round() as i32,
        ));
    }
}
