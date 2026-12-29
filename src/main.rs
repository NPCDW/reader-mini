#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod config;
mod platform;
mod reading;
mod services;
#[cfg(test)]
mod tests;

fn main() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let _guard = runtime.enter();
    let app = gpui_platform::application();
    #[cfg(target_os = "linux")]
    let app = {
        // XWayland 可同时支持 X11 全局快捷键和窗口管理器的置顶请求。
        let mut display = gpui::GraphicalEnvironment::detect();
        if display.x11_display.is_some() {
            display.wayland_display = None;
        }
        app.with_windowing(gpui::WindowingRequest::Windowed(display))
    };
    app.with_assets(gpui_kit_assets::Assets)
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(platform::desktop::launch);
    Ok(())
}
