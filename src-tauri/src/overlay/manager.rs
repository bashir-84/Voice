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
                SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, GetWindowLongW, SetWindowLongW,
                GWL_EXSTYLE, WS_EX_NOACTIVATE,
            };
            let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as _;
            unsafe {
                let style = GetWindowLongW(hwnd, GWL_EXSTYLE);
                SetWindowLongW(hwnd, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as i32);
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
        let saved = app.try_state::<std::sync::Arc<crate::storage::SettingsRepository>>()
            .and_then(|repo| repo.get("capsule.position").ok().flatten())
            .and_then(|raw| serde_json::from_str::<(String, f64, f64)>(&raw).ok())
            .filter(|(_, x, y)| x.is_finite() && y.is_finite());
        let saved_monitor = saved.as_ref().and_then(|(name, _, _)| {
            app.available_monitors().ok()?.into_iter()
                .find(|monitor| monitor.name().is_some_and(|candidate| candidate.to_string() == *name))
        });
        let saved_offset = saved_monitor.as_ref().and(saved.as_ref());
        let monitor = if at_cursor {
            app.cursor_position().ok().and_then(|point| {
                app.monitor_from_point(point.x, point.y).ok().flatten()
            })
        } else {
            window.current_monitor().ok().flatten()
        };
        let Some(monitor) = saved_monitor.or(monitor).or_else(|| app.primary_monitor().ok().flatten()) else { return };
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let (width, height) = if at_cursor {
            window.outer_size().ok().zip(window.scale_factor().ok()).map_or((width, height), |(size, dpi)| {
                (f64::from(size.width) / dpi, f64::from(size.height) / dpi)
            })
        } else { (width, height) };
        let width = (width * scale).round().clamp(1.0, f64::from(area.size.width)) as u32;
        let height = (height * scale).round().clamp(1.0, f64::from(area.size.height) * 0.6) as u32;
        let (x, y) = saved_offset.map_or(
            ((area.size.width.saturating_sub(width) / 2) as i32, (18.0 * scale).round() as i32),
            |(_, x, y)| ((x * scale).round() as i32, (y * scale).round() as i32),
        );
        let size = PhysicalSize::new(width, height);
        let point = PhysicalPosition::new(
            area.position.x + x.clamp(0, area.size.width.saturating_sub(width) as i32),
            area.position.y + y.clamp(0, area.size.height.saturating_sub(height) as i32),
        );
        if window.outer_size().ok() != Some(size) { let _ = window.set_size(size); }
        if window.outer_position().ok() != Some(point) { let _ = window.set_position(point); }
    }
}
