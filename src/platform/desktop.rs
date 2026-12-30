//! GPUI 线程统一处理托盘、快捷键与系统窗口事件。
use crate::app::{Command, Library, views::reader::Reader};
use async_channel::Sender;
#[cfg(windows)]
use global_hotkey::hotkey::HotKey;
#[cfg(not(windows))]
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use gpui::{
    App, Bounds, Entity, ResizeEdge, Task, TitlebarOptions, Window, WindowBounds,
    WindowDecorations, WindowHandle, WindowKind, WindowOptions, prelude::*, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(windows)]
pub(crate) struct GlobalHotkeyRegistration {
    _registration: native::Registration,
}

#[cfg(windows)]
pub(crate) fn bind_global_hotkey(
    hotkey: HotKey,
    commands: Sender<Command>,
) -> anyhow::Result<GlobalHotkeyRegistration> {
    native::bind_global_hotkey(hotkey, commands).map(|registration| GlobalHotkeyRegistration {
        _registration: registration,
    })
}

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

fn open_reader(cx: &mut App, library: Entity<Library>) -> Task<anyhow::Result<WindowHandle<Root>>> {
    let (reader_width, reader_height) = library.read(cx).reader_size();
    let commands = library.read(cx).command_sender();
    let bounds = Bounds::centered(
        None,
        size(px(reader_width.max(260.)), px(reader_height.max(200.))),
        cx,
    );
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            // A reader is a regular window. Popup windows are kept above all other windows
            // by GPUI on some platforms, which is not appropriate for the reader.
            kind: WindowKind::Normal,
            is_minimizable: false,
            // Apply the Windows tool-window style before the shell sees the reader.
            show: !cfg!(windows),
            window_min_size: Some(size(px(260.), px(200.))),
            ..Default::default()
        },
        move |window, cx| {
            window.set_window_title("reader");
            intercept_close(window, cx, commands, Command::Close);
            let reader = cx.new(|cx| Reader::new(library, window, cx));
            cx.new(|cx| Root::new(reader, window, cx))
        },
    );
    #[cfg(not(windows))]
    {
        opened
    }
    #[cfg(windows)]
    cx.spawn(async move |cx| {
        let handle = opened.await?;
        let hwnd = handle.update(cx, |_, window, _| native::hwnd(window))??;
        // Changing the frame sends synchronous resize messages. Let GPUI finish
        // opening the window and release its App borrow before doing so.
        if let Err(error) = native::configure_reader(hwnd, bounds) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            return Err(error);
        }
        Ok(handle)
    })
}

pub(crate) fn launch(cx: &mut App) {
    gpui_component::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    let (tx, rx) = async_channel::unbounded();
    #[cfg(not(windows))]
    let hotkey = tx.clone();
    let mut last = None::<Instant>;
    #[cfg(not(windows))]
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
        cx.update(|cx| {
            library.update(cx, |library, cx| library.check_for_updates(cx));
        });
        let tray = native::tray(tx.clone())
            .await
            .map_err(|e| eprintln!("托盘不可用：{e}"))
            .ok();
        let mut reader: Option<WindowHandle<Root>> = None;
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
                        let shown = handle.update(cx, |root, w, cx| {
                            reader_view(root).update(cx, |reader, _| reader.on_show());
                            #[cfg(not(windows))]
                            show(w, true);
                            #[cfg(windows)]
                            {
                                w.refresh();
                                native::hwnd(w)
                            }
                        });
                        // Activation can synchronously dispatch input back into GPUI.
                        #[cfg(windows)]
                        let shown = shown.and_then(|hwnd| hwnd).and_then(native::show_reader);
                        match shown {
                            Ok(()) => visible = true,
                            Err(error) => {
                                eprintln!("显示阅读窗口失败：{error:#}");
                                visible = false;
                                let _ = handle.update(cx, |root, _, cx| {
                                    reader_view(root).update(cx, |reader, _| reader.on_hide());
                                });
                            }
                        }
                    }
                }
                Command::Hide | Command::Close => {
                    let close = matches!(command, Command::Close);
                    visible = false;
                    if let Some(handle) = reader {
                        let kept = handle
                            .update(cx, |root, w, cx| {
                                reader_view(root).update(cx, |reader, _| reader.on_hide());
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

fn reader_view(root: &Root) -> Entity<Reader> {
    root.view()
        .clone()
        .downcast::<Reader>()
        .expect("阅读窗口根视图")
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

pub(crate) fn is_window_active(window: &Window) -> bool {
    let active = window.is_window_active();
    #[cfg(target_os = "linux")]
    let active = active || native::has_input_focus(window).unwrap_or(false);
    active
}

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
    // X11 抓取全局快捷键时会发送 FocusOut，但输入焦点仍在阅读窗口。
    // 此时若先自动收起，接下来的 Toggle 就会把窗口重新打开。
    pub(super) fn has_input_focus(window: &gpui::Window) -> anyhow::Result<bool> {
        let RawWindowHandle::Xcb(handle) = HasWindowHandle::window_handle(window)?.as_raw() else {
            return Ok(false);
        };
        let (conn, _) = x11rb::connect(None)?;
        Ok(conn.get_input_focus()?.reply()?.focus == handle.window.get())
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
    use global_hotkey::hotkey::{Code, Modifiers as HotKeyModifiers};
    use gpui::Pixels;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ptr::null_mut;
    use tray_icon::{
        MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem},
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_CLASS_ALREADY_EXISTS, ERROR_HOTKEY_ALREADY_REGISTERED, GetLastError, HWND,
            LPARAM, LRESULT, POINT, SetLastError, WPARAM,
        },
        Graphics::{
            Dwm::{
                DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
                DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmExtendFrameIntoClientArea,
                DwmSetWindowAttribute,
            },
            Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::MARGINS,
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    };
    use windows_sys::core::w;

    const HOTKEY_ID: i32 = 1;

    pub(super) struct Registration {
        hwnd: HWND,
        _commands: Box<Sender<Command>>,
    }

    impl Drop for Registration {
        fn drop(&mut self) {
            // Detach the sender before its storage is released.
            unsafe {
                UnregisterHotKey(self.hwnd, HOTKEY_ID);
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
            }
        }
    }

    // Receive WM_HOTKEY on the reader's UI thread so its input queue can use the
    // foreground activation permission that Windows grants for the shortcut.
    pub(super) fn bind_global_hotkey(
        hotkey: HotKey,
        commands: Sender<Command>,
    ) -> anyhow::Result<Registration> {
        let key = virtual_key(hotkey.key)
            .ok_or_else(|| anyhow::anyhow!("Windows 不支持全局快捷键主键 {}", hotkey.key))?;
        let modifiers = modifier_mask(hotkey.mods) | MOD_NOREPEAT;
        let commands = Box::new(commands);
        let hwnd = create_hotkey_window(&commands)?;
        if unsafe { RegisterHotKey(hwnd, HOTKEY_ID, modifiers, key) } == 0 {
            let error = unsafe { GetLastError() };
            unsafe { DestroyWindow(hwnd) };
            anyhow::ensure!(
                error != ERROR_HOTKEY_ALREADY_REGISTERED,
                "全局快捷键已被其他程序占用"
            );
            anyhow::bail!(
                "RegisterHotKey 失败：{}",
                std::io::Error::from_raw_os_error(error as i32)
            );
        }
        Ok(Registration {
            hwnd,
            _commands: commands,
        })
    }

    // The sender must stay at a stable address until the message window is destroyed.
    fn create_hotkey_window(commands: &Sender<Command>) -> anyhow::Result<HWND> {
        let class_name = w!("reader-mini.hotkey");
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let class = WNDCLASSW {
            lpfnWndProc: Some(hotkey_window_proc),
            hInstance: instance,
            lpszClassName: class_name,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_CLASS_ALREADY_EXISTS as i32) {
                anyhow::bail!("注册快捷键窗口类失败：{error}");
            }
        }
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name,
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                std::ptr::from_ref(commands).cast(),
            )
        };
        anyhow::ensure!(
            !hwnd.is_null(),
            "创建快捷键窗口失败：{}",
            std::io::Error::last_os_error()
        );
        Ok(hwnd)
    }

    unsafe extern "system" fn hotkey_window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_NCCREATE => unsafe {
                let create = &*(lparam as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            },
            WM_HOTKEY if wparam == HOTKEY_ID as usize => {
                let commands = unsafe {
                    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Sender<Command>).as_ref()
                };
                if let Some(commands) = commands {
                    let _ = commands.try_send(Command::Toggle);
                }
                return 0;
            }
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    fn modifier_mask(modifiers: HotKeyModifiers) -> HOT_KEY_MODIFIERS {
        let mut mask = 0;
        if modifiers.contains(HotKeyModifiers::ALT) {
            mask |= MOD_ALT;
        }
        if modifiers.contains(HotKeyModifiers::CONTROL) {
            mask |= MOD_CONTROL;
        }
        if modifiers.contains(HotKeyModifiers::SHIFT) {
            mask |= MOD_SHIFT;
        }
        if modifiers.contains(HotKeyModifiers::META) {
            mask |= MOD_WIN;
        }
        mask
    }

    fn virtual_key(code: Code) -> Option<u32> {
        let name = code.to_string();
        if let Some(letter) = name.strip_prefix("Key")
            && let [letter] = letter.as_bytes()
            && letter.is_ascii_uppercase()
        {
            return Some((VK_A as u32) + u32::from(*letter - b'A'));
        }
        if let Some(digit) = name.strip_prefix("Digit")
            && let [digit] = digit.as_bytes()
            && digit.is_ascii_digit()
        {
            return Some((VK_0 as u32) + u32::from(*digit - b'0'));
        }
        if let Some(function_key) = name
            .strip_prefix('F')
            .and_then(|number| number.parse::<u32>().ok())
            && (1..=12).contains(&function_key)
        {
            return Some((VK_F1 as u32) + function_key - 1);
        }
        match name.as_str() {
            "Space" => Some(VK_SPACE as u32),
            "ArrowUp" => Some(VK_UP as u32),
            "ArrowDown" => Some(VK_DOWN as u32),
            "ArrowLeft" => Some(VK_LEFT as u32),
            "ArrowRight" => Some(VK_RIGHT as u32),
            "PageUp" => Some(VK_PRIOR as u32),
            "PageDown" => Some(VK_NEXT as u32),
            "Home" => Some(VK_HOME as u32),
            "End" => Some(VK_END as u32),
            "Insert" => Some(VK_INSERT as u32),
            "Enter" => Some(VK_RETURN as u32),
            "Escape" => Some(VK_ESCAPE as u32),
            "Tab" => Some(VK_TAB as u32),
            _ => None,
        }
    }

    #[cfg(test)]
    #[test]
    fn maps_page_down_to_its_windows_virtual_key() {
        assert_eq!(virtual_key(Code::PageDown), Some(VK_NEXT as u32));
    }

    #[cfg(test)]
    #[test]
    fn maps_shortcut_modifiers_to_register_hotkey_flags() {
        let modifiers = HotKeyModifiers::ALT | HotKeyModifiers::CONTROL | HotKeyModifiers::SHIFT;
        assert_eq!(modifier_mask(modifiers), MOD_ALT | MOD_CONTROL | MOD_SHIFT);
    }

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
    pub(super) fn hwnd(window: &Window) -> anyhow::Result<HWND> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window)?.as_raw()
        else {
            anyhow::bail!("无效窗口")
        };
        Ok(handle.hwnd.get() as HWND)
    }
    pub(super) fn configure_reader(hwnd: HWND, bounds: Bounds<Pixels>) -> anyhow::Result<()> {
        // GPUI defers the initial placement of hidden windows until activate().
        // The requested bounds are relative to the primary display's logical scale.
        let (mut dpi_x, mut dpi_y) = (0, 0);
        let result = unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
        };
        anyhow::ensure!(result >= 0, "读取主显示器 DPI 失败：{result:#x}");
        let bounds = bounds.to_device_pixels(dpi_x as f32 / 96.0);

        // Preserve renderer-specific flags such as WS_EX_NOREDIRECTIONBITMAP.
        // WS_EX_APPWINDOW forces a taskbar button even for a tool window.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        set_window_style(hwnd, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW) | WS_POPUP)?;
        set_window_style(
            hwnd,
            GWL_EXSTYLE,
            (ex_style
                & !(WS_EX_APPWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_WINDOWEDGE
                    | WS_EX_CLIENTEDGE
                    | WS_EX_DLGMODALFRAME
                    | WS_EX_STATICEDGE))
                | WS_EX_TOOLWINDOW,
        )?;
        if let Err(error) = remove_shadow(hwnd) {
            eprintln!("禁用阅读窗口阴影：{error:#}");
        }
        // Flush Windows' cached non-client metrics and explicitly use the normal
        // Z order. This runs outside a GPUI update so WM_SIZE can reflow the view.
        anyhow::ensure!(
            unsafe {
                SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    bounds.origin.x.0,
                    bounds.origin.y.0,
                    bounds.size.width.0,
                    bounds.size.height.0,
                    SWP_FRAMECHANGED | SWP_NOACTIVATE,
                )
            } != 0,
            "更新阅读窗口位置、尺寸和边框失败：{}",
            std::io::Error::last_os_error()
        );
        Ok(())
    }

    fn set_window_style(
        hwnd: HWND,
        index: WINDOW_LONG_PTR_INDEX,
        value: u32,
    ) -> anyhow::Result<()> {
        // A zero return value is also a valid previous style.
        unsafe {
            SetLastError(0);
            let previous = SetWindowLongPtrW(hwnd, index, value as isize);
            anyhow::ensure!(
                previous != 0 || GetLastError() == 0,
                "设置阅读窗口样式失败：{}",
                std::io::Error::last_os_error()
            );
        }
        Ok(())
    }

    fn remove_shadow(hwnd: HWND) -> anyhow::Result<()> {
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
        // Clear any extended glass frame. Newer Windows versions also expose
        // rounded-corner and border attributes; older versions may reject them.
        unsafe {
            DwmExtendFrameIntoClientArea(hwnd, &MARGINS::default());
            let corner = DWMWCP_DONOTROUND;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&corner as *const i32).cast(),
                std::mem::size_of_val(&corner) as u32,
            );
            let border = DWMWA_COLOR_NONE;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR as u32,
                (&border as *const u32).cast(),
                std::mem::size_of_val(&border) as u32,
            );
        }
        Ok(())
    }
    pub fn visible(window: &Window, show: bool, _: bool) -> anyhow::Result<()> {
        // SAFETY: GPUI 在 UI 线程持有该窗口，调用期间句柄有效。
        unsafe {
            ShowWindow(hwnd(window)?, if show { SW_SHOW } else { SW_HIDE });
        }
        Ok(())
    }
    pub(super) fn show_reader(hwnd: HWND) -> anyhow::Result<()> {
        // GPUI 的 activate_window() 会用 SendInput 模拟 Alt 按下和松开来激活窗口。
        // Alt+PgDn 触发显示时，模拟的 Alt 松开会清除用户仍按住的 Alt 状态，
        // 使后续 PgDn 无法继续触发全局快捷键。这里直接用 Win32 显示并激活窗口，
        // 避免注入这组按键事件，保留真实的 Alt 按住状态。
        unsafe {
            ShowWindow(
                hwnd,
                if IsIconic(hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOWNA
                },
            );
            if SetForegroundWindow(hwnd) == 0 && GetForegroundWindow() != hwnd {
                ShowWindow(hwnd, SW_HIDE);
                anyhow::bail!("Windows 拒绝将阅读窗口设为前台窗口");
            }
        }
        Ok(())
    }

    pub fn drag(window: &gpui::Window, edge: Option<ResizeEdge>) {
        if let Err(error) = hwnd(window).and_then(|hwnd| begin_drag(hwnd, edge)) {
            eprintln!("移动或缩放阅读窗口失败：{error:#}");
        }
    }

    fn begin_drag(hwnd: HWND, edge: Option<ResizeEdge>) -> anyhow::Result<()> {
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
        let mut cursor = POINT { x: 0, y: 0 };
        // WM_SYSCOMMAND uses screen coordinates to anchor its interactive move/size loop.
        anyhow::ensure!(
            unsafe { GetCursorPos(&mut cursor) } != 0,
            "获取鼠标屏幕坐标失败：{}",
            std::io::Error::last_os_error()
        );
        let position = ((cursor.y as u16 as u32) << 16 | cursor.x as u16 as u32) as isize;
        // GPUI captures the mouse on button-down. Release it so DefWindowProc can
        // own the move/size loop, then queue the command so GPUI's input callback
        // and App borrow have unwound before resize and repaint callbacks run.
        unsafe {
            ReleaseCapture();
            anyhow::ensure!(
                PostMessageW(hwnd, WM_SYSCOMMAND, action as usize, position) != 0,
                "投递系统移动或缩放命令失败：{}",
                std::io::Error::last_os_error()
            );
        }
        Ok(())
    }

    #[cfg(test)]
    mod window_tests {
        use super::*;
        use gpui::point;
        use windows_sys::{Win32::Foundation::RECT, core::w};

        const READER_BOUNDS: Bounds<Pixels> = Bounds {
            origin: point(px(40.), px(50.)),
            size: size(px(411.), px(454.)),
        };

        struct TestWindow(HWND);

        impl TestWindow {
            fn new() -> Self {
                let hwnd = unsafe {
                    CreateWindowExW(
                        WS_EX_APPWINDOW | WS_EX_WINDOWEDGE | WS_EX_NOREDIRECTIONBITMAP,
                        w!("STATIC"),
                        w!("reader window test"),
                        WS_OVERLAPPEDWINDOW,
                        0,
                        0,
                        411,
                        454,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null(),
                    )
                };
                assert!(!hwnd.is_null(), "{}", std::io::Error::last_os_error());
                Self(hwnd)
            }
        }

        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe { DestroyWindow(self.0) };
            }
        }

        #[test]
        fn hotkey_window_dispatches_one_toggle_per_message() {
            let (commands, receiver) = async_channel::unbounded();
            let window = TestWindow(create_hotkey_window(&commands).unwrap());
            let mut message = MSG::default();
            unsafe {
                assert_ne!(PostMessageW(window.0, WM_HOTKEY, HOTKEY_ID as usize, 0), 0);
                assert_ne!(
                    PeekMessageW(&mut message, window.0, WM_HOTKEY, WM_HOTKEY, PM_REMOVE),
                    0
                );
                DispatchMessageW(&message);
            }
            assert!(matches!(receiver.try_recv(), Ok(Command::Toggle)));
            assert_eq!(
                receiver.try_recv().err(),
                Some(async_channel::TryRecvError::Empty)
            );
        }

        #[test]
        fn reader_is_a_hidden_borderless_tool_window_in_normal_z_order() {
            let window = TestWindow::new();
            configure_reader(window.0, READER_BOUNDS).unwrap();
            let style = unsafe { GetWindowLongPtrW(window.0, GWL_STYLE) } as u32;
            let ex_style = unsafe { GetWindowLongPtrW(window.0, GWL_EXSTYLE) } as u32;
            assert_ne!(style & WS_POPUP, 0);
            assert_eq!(style & WS_OVERLAPPEDWINDOW, 0);
            assert_eq!(style & WS_VISIBLE, 0);
            assert_ne!(ex_style & WS_EX_TOOLWINDOW, 0);
            assert_ne!(ex_style & WS_EX_NOREDIRECTIONBITMAP, 0);
            assert_eq!(ex_style & (WS_EX_APPWINDOW | WS_EX_TOPMOST), 0);
            let mut outer = RECT::default();
            let mut client = RECT::default();
            unsafe {
                assert_ne!(GetWindowRect(window.0, &mut outer), 0);
                assert_ne!(GetClientRect(window.0, &mut client), 0);
            }
            assert_eq!(outer.right - outer.left, client.right);
            assert_eq!(outer.bottom - outer.top, client.bottom);
        }

        #[test]
        fn move_and_all_resize_edges_release_capture_and_queue_the_system_command() {
            let window = TestWindow::new();
            configure_reader(window.0, READER_BOUNDS).unwrap();
            for (edge, action) in [
                (None, SC_MOVE | HTCAPTION),
                (Some(ResizeEdge::Left), SC_SIZE | WMSZ_LEFT),
                (Some(ResizeEdge::Right), SC_SIZE | WMSZ_RIGHT),
                (Some(ResizeEdge::Top), SC_SIZE | WMSZ_TOP),
                (Some(ResizeEdge::Bottom), SC_SIZE | WMSZ_BOTTOM),
                (Some(ResizeEdge::TopLeft), SC_SIZE | WMSZ_TOPLEFT),
                (Some(ResizeEdge::TopRight), SC_SIZE | WMSZ_TOPRIGHT),
                (Some(ResizeEdge::BottomLeft), SC_SIZE | WMSZ_BOTTOMLEFT),
                (Some(ResizeEdge::BottomRight), SC_SIZE | WMSZ_BOTTOMRIGHT),
            ] {
                unsafe { SetCapture(window.0) };
                begin_drag(window.0, edge).unwrap();
                assert!(unsafe { GetCapture() }.is_null());
                let mut message = MSG::default();
                assert_ne!(
                    unsafe {
                        PeekMessageW(
                            &mut message,
                            window.0,
                            WM_SYSCOMMAND,
                            WM_SYSCOMMAND,
                            PM_REMOVE,
                        )
                    },
                    0
                );
                assert_eq!(message.wParam, action as usize);
            }
        }
    }
}
