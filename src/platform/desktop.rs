//! GPUI 线程统一处理托盘、快捷键与系统窗口事件。
use crate::app::{Command, Library, views::reader::Reader};
use async_channel::Sender;
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use gpui::{prelude::*, *};
use gpui_component::{Root, Theme, ThemeMode};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn intercept_close(window: &Window, cx: &App, tx: Sender<Command>, action: Command) {
    window.on_window_should_close(cx, move |_, _| {
        let _ = tx.try_send(action);
        false
    });
}

fn open_main(
    cx: &mut App,
    tx: Sender<Command>,
    existing: Option<Entity<Library>>,
) -> Task<anyhow::Result<WindowHandle<Root>>> {
    let bounds = Bounds::centered(None, size(px(1000.), px(680.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("reader-mini".into()),
                ..Default::default()
            }),
            window_min_size: Some(size(px(640.), px(440.))),
            app_id: Some("io.readermini.reader-mini".into()),
            icon: Some(Arc::new(icon())),
            ..Default::default()
        },
        move |window, cx| {
            intercept_close(window, cx, tx.clone(), Command::CloseShelf);
            let view = existing.unwrap_or_else(|| cx.new(|cx| Library::new(tx, window, cx)));
            cx.new(|cx| Root::new(view, window, cx))
        },
    )
}

fn open_reader(
    cx: &mut App,
    library: Entity<Library>,
) -> Task<anyhow::Result<WindowHandle<Reader>>> {
    let (reader_width, reader_height) = library.read(cx).reader_size();
    let commands = library.read(cx).command_sender();
    let bounds = Bounds::centered(
        None,
        size(px(reader_width.max(260.)), px(reader_height.max(200.))),
        cx,
    );
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            #[cfg(windows)]
            kind: WindowKind::PopUp,
            is_minimizable: false,
            window_min_size: Some(size(px(260.), px(200.))),
            ..Default::default()
        },
        move |window, cx| {
            window.set_window_title("reader");
            #[cfg(windows)]
            if let Err(error) = native::remove_shadow(window) {
                eprintln!("禁用阅读窗口阴影：{error:#}");
            }
            intercept_close(window, cx, commands, Command::Close);
            cx.new(|cx| Reader::new(library, window, cx))
        },
    )
}

pub(crate) fn launch(cx: &mut App) {
    gpui_component::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    let (tx, rx) = async_channel::unbounded();
    let hotkey = tx.clone();
    let mut last = None::<Instant>;
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state == HotKeyState::Pressed {
            let _ = hotkey.try_send(Command::Toggle);
        }
    }));
    let first = open_main(cx, tx.clone(), None);
    cx.spawn(async move |cx| {
        let mut main = match first.await {
            Ok(main) => main,
            Err(e) => {
                eprintln!("打开主窗口失败：{e:#}");
                cx.update(|cx| cx.quit());
                return;
            }
        };
        let library = cx.update(|cx| {
            main.read(cx)
                .unwrap()
                .view()
                .clone()
                .downcast::<Library>()
                .ok()
                .unwrap()
        });
        let tray = native::tray(tx.clone())
            .await
            .map_err(|e| eprintln!("托盘不可用：{e}"))
            .ok();
        let mut reader: Option<WindowHandle<Reader>> = None;
        let mut visible = false;
        while let Ok(mut command) = rx.recv().await {
            if matches!(command, Command::Toggle) {
                if last.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
                    continue;
                }
                last = Some(Instant::now());
                if visible {
                    command = Command::Hide;
                } else if library.read_with(cx, |l, _| l.is_idle()) {
                    library.update(cx, |l, cx| l.resume_current_or_first(cx));
                    continue;
                } else {
                    command = Command::ShowReader;
                }
            }
            match command {
                Command::Shelf => {
                    if main.update(cx, |_, w, _| show(w, false)).is_err() {
                        match cx
                            .update(|cx| open_main(cx, tx.clone(), Some(library.clone())))
                            .await
                        {
                            Ok(handle) => main = handle,
                            Err(e) => eprintln!("打开主窗口失败：{e}"),
                        }
                    }
                }
                Command::CloseShelf if tray.as_ref().is_some_and(native::active) => {
                    let _ = main.update(cx, |_, w, _| hide(w));
                }
                Command::CloseShelf | Command::Quit => {
                    library.update(cx, |l, cx| l.close_reader(true, cx));
                    if let Some(handle) = reader {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    }
                    let _ = main.update(cx, |_, w, _| w.remove_window());
                    break;
                }
                Command::ShowReader => {
                    if reader.is_none() {
                        match cx.update(|cx| open_reader(cx, library.clone())).await {
                            Ok(handle) => reader = Some(handle),
                            Err(e) => {
                                library.update(cx, |l, cx| {
                                    l.reader_open_failed(format!("打开阅读窗口失败：{e}"), cx)
                                });
                                continue;
                            }
                        }
                    }
                    if let Some(handle) = reader {
                        visible = handle
                            .update(cx, |r, w, _| {
                                r.on_show();
                                show(w, true);
                            })
                            .is_ok();
                    }
                }
                Command::Hide | Command::Close => {
                    let close = matches!(command, Command::Close);
                    visible = false;
                    if let Some(handle) = reader {
                        let kept = handle
                            .update(cx, |r, w, _| {
                                r.on_hide();
                                if close {
                                    w.remove_window();
                                    false
                                } else {
                                    hide(w)
                                }
                            })
                            .unwrap_or(false);
                        if !kept {
                            reader = None;
                        }
                    }
                    library.update(cx, |l, cx| {
                        if close {
                            l.close_reader(false, cx);
                        } else {
                            l.flush_pending_save();
                        }
                    });
                }
                Command::Toggle => unreachable!(),
            }
        }
    })
    .detach();
}

fn icon() -> image::RgbaImage {
    image::load_from_memory(include_bytes!("../../icons/64x64.png"))
        .expect("应用图标")
        .into_rgba8()
}

fn show(window: &mut Window, reader: bool) {
    if let Err(e) = native::visible(window, true, reader) {
        eprintln!("显示窗口：{e}");
    }
    window.activate_window();
    window.refresh();
}

fn hide(window: &mut Window) -> bool {
    if native::visible(window, false, false).is_ok() {
        return true;
    }
    // Wayland 不支持取消映射普通顶层窗口。保留视图数据，呼出时重建表面。
    window.remove_window();
    false
}

pub use native::drag;

#[cfg(target_os = "linux")]
mod native {
    use super::*;
    use ksni::{Tray, TrayMethods};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{connection::Connection, protocol::xproto::*, wrapper::ConnectionExt as _};

    pub struct Menu(Sender<Command>);
    impl Tray for Menu {
        fn id(&self) -> String {
            "reader-mini".into()
        }
        fn title(&self) -> String {
            "reader-mini".into()
        }
        fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
            let _ = self.0.try_send(Command::Shelf);
        }
        fn tray_unavailable(&self, _: ksni::Error) -> bool {
            let _ = self.0.try_send(Command::Shelf);
            false
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let mut data = icon().into_raw();
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.rotate_right(1);
            }
            vec![ksni::Icon {
                width: 64,
                height: 64,
                data,
            }]
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            [
                ("打开书架", Command::Shelf),
                ("继续阅读 / 收起", Command::Toggle),
                ("退出", Command::Quit),
            ]
            .into_iter()
            .map(|(label, action)| {
                ksni::menu::StandardItem {
                    label: label.into(),
                    activate: Box::new(move |menu: &mut Self, _| {
                        let _ = menu.0.try_send(action);
                    }),
                    ..Default::default()
                }
                .into()
            })
            .collect()
        }
    }
    pub async fn tray(tx: Sender<Command>) -> anyhow::Result<ksni::Handle<Menu>> {
        Ok(Menu(tx).spawn().await?)
    }
    pub fn active(tray: &ksni::Handle<Menu>) -> bool {
        !tray.is_stopped()
    }
    pub fn drag(window: &gpui::Window, edge: Option<ResizeEdge>) {
        if let Some(edge) = edge {
            window.start_window_resize(edge);
        } else {
            window.start_window_move();
        }
    }
    pub fn visible(window: &gpui::Window, show: bool, reader: bool) -> anyhow::Result<()> {
        let RawWindowHandle::Xcb(handle) = HasWindowHandle::window_handle(window)?.as_raw() else {
            anyhow::ensure!(show, "Wayland");
            return Ok(());
        };
        let id = handle.window.get();
        let (conn, screen) = x11rb::connect(None)?;
        if show {
            conn.map_window(id)?.check()?;
            if reader {
                let atom = |name: &[u8]| -> anyhow::Result<u32> {
                    Ok(conn.intern_atom(false, name)?.reply()?.atom)
                };
                // 无合成器时 GPUI 会切回服务端装饰，显式移除系统标题栏。
                let hints = atom(b"_MOTIF_WM_HINTS")?;
                conn.change_property32(PropMode::REPLACE, id, hints, hints, &[2, 0, 0, 0, 0])?
                    .check()?;
                let event = ClientMessageEvent::new(
                    32,
                    id,
                    atom(b"_NET_WM_STATE")?,
                    [1, atom(b"_NET_WM_STATE_SKIP_TASKBAR")?, 0, 1, 0],
                );
                conn.send_event(
                    false,
                    conn.setup().roots[screen].root,
                    EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                    event,
                )?
                .check()?;
            }
        } else {
            conn.unmap_window(id)?.check()?;
        }
        Ok(())
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use tray_icon::{
        MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem},
    };
    use windows_sys::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DwmSetWindowAttribute},
        UI::WindowsAndMessaging::*,
    };
    pub async fn tray(tx: Sender<Command>) -> anyhow::Result<TrayIcon> {
        let menu = Menu::new();
        for (id, label) in [
            ("shelf", "打开书架"),
            ("toggle", "继续阅读 / 收起"),
            ("quit", "退出"),
        ] {
            menu.append(&MenuItem::with_id(id, label, true, None))?;
        }
        let menu_tx = tx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            let _ = menu_tx.try_send(match event.id.as_ref() {
                "shelf" => Command::Shelf,
                "toggle" => Command::Toggle,
                "quit" => Command::Quit,
                _ => return,
            });
        })));
        TrayIconEvent::set_event_handler(Some(move |e| {
            if matches!(
                e,
                TrayIconEvent::Click {
                    button: tray_icon::MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                let _ = tx.try_send(Command::Shelf);
            }
        }));
        Ok(TrayIconBuilder::new()
            .with_tooltip("reader-mini")
            .with_icon(tray_icon::Icon::from_rgba(icon().into_raw(), 64, 64)?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(true)
            .build()?)
    }
    pub fn active(_: &TrayIcon) -> bool {
        true
    }
    fn hwnd(window: &Window) -> anyhow::Result<HWND> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window)?.as_raw()
        else {
            anyhow::bail!("无效窗口")
        };
        Ok(handle.hwnd.get() as HWND)
    }
    pub fn remove_shadow(window: &Window) -> anyhow::Result<()> {
        let hwnd = hwnd(window)?;
        let policy = DWMNCRP_DISABLED;
        // SAFETY: DWM reads the four-byte policy value during the call, and hwnd is valid.
        let result = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_POLICY as u32,
                (&policy as *const i32).cast::<std::ffi::c_void>(),
                std::mem::size_of_val(&policy) as u32,
            )
        };
        anyhow::ensure!(result >= 0, "DwmSetWindowAttribute 失败：{result:#x}");
        Ok(())
    }
    pub fn visible(window: &Window, show: bool, _: bool) -> anyhow::Result<()> {
        // SAFETY: GPUI 在 UI 线程持有该窗口，调用期间句柄有效。
        unsafe {
            ShowWindow(hwnd(window)?, if show { SW_SHOW } else { SW_HIDE });
        }
        Ok(())
    }
    pub fn drag(window: &gpui::Window, edge: Option<ResizeEdge>) {
        let Ok(hwnd) = hwnd(window) else {
            return;
        };
        let action = match edge {
            None => SC_MOVE | HTCAPTION,
            Some(edge) => {
                SC_SIZE
                    | match edge {
                        ResizeEdge::Left => WMSZ_LEFT,
                        ResizeEdge::Right => WMSZ_RIGHT,
                        ResizeEdge::Top => WMSZ_TOP,
                        ResizeEdge::Bottom => WMSZ_BOTTOM,
                        ResizeEdge::TopLeft => WMSZ_TOPLEFT,
                        ResizeEdge::TopRight => WMSZ_TOPRIGHT,
                        ResizeEdge::BottomLeft => WMSZ_BOTTOMLEFT,
                        ResizeEdge::BottomRight => WMSZ_BOTTOMRIGHT,
                    }
            }
        };
        // SAFETY: 投递给当前窗口，避免在 GPUI 鼠标回调中重入系统拖动循环。
        unsafe {
            PostMessageW(hwnd, WM_SYSCOMMAND, action as usize, 0);
        }
    }
}
