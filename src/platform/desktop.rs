//! GPUI 线程统一处理托盘、快捷键与系统窗口事件。
use crate::{
    app::{Command, Library, views::reader::Reader},
    services::updater,
};
use async_channel::Sender;
#[cfg(windows)]
use global_hotkey::hotkey::HotKey;
#[cfg(not(windows))]
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use gpui::{prelude::*, *};
use gpui_component::{Root, Theme, ThemeMode};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(windows)]
pub(crate) fn bind_global_hotkey(
    hotkey: HotKey,
    on_pressed: Arc<dyn Fn() + Send + Sync>,
) -> anyhow::Result<()> {
    native::bind_global_hotkey(hotkey, on_pressed)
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
        if let Err(error) = native::configure_reader(hwnd) {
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
    let update = tokio::task::spawn_blocking(updater::check_and_install);
    cx.spawn(async move |_| match update.await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => eprintln!("启动时检查更新失败：{error:#}"),
        Err(error) => eprintln!("启动时更新任务失败：{error}"),
    })
    .detach();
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
                        visible = handle
                            .update(cx, |root, w, cx| {
                                reader_view(root).update(cx, |reader, _| reader.on_show());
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
    use global_hotkey::hotkey::{Code, Modifiers as HotKeyModifiers};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::{Mutex, OnceLock};
    use tray_icon::{
        MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem},
    };
    use windows_sys::Win32::{
        Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, SetLastError, WPARAM},
        Graphics::Dwm::{
            DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmExtendFrameIntoClientArea,
            DwmSetWindowAttribute,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::MARGINS, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };

    struct InterceptedShortcut {
        key: u32,
        modifiers: u8,
        on_pressed: Arc<dyn Fn() + Send + Sync>,
    }

    #[derive(Default)]
    struct KeyboardHookState {
        hook: usize,
        binding: Option<InterceptedShortcut>,
        consumed_key: Option<u32>,
        consumed_key_swallowed: bool,
    }

    fn keyboard_hook_state() -> &'static Mutex<KeyboardHookState> {
        static STATE: OnceLock<Mutex<KeyboardHookState>> = OnceLock::new();
        STATE.get_or_init(Default::default)
    }

    // RegisterHotKey reports a match but can still leave the keystroke for the foreground app.
    // The low-level hook lets the global shortcut consume its main key before that app handles it.
    pub(super) fn bind_global_hotkey(
        hotkey: HotKey,
        on_pressed: Arc<dyn Fn() + Send + Sync>,
    ) -> anyhow::Result<()> {
        let key = virtual_key(hotkey.key)
            .ok_or_else(|| anyhow::anyhow!("Windows 不支持拦截快捷键主键 {}", hotkey.key))?;
        let modifiers = modifier_mask(hotkey.mods);
        let mut state = keyboard_hook_state().lock().unwrap();
        if state.hook == 0 {
            let module = unsafe { GetModuleHandleW(std::ptr::null()) };
            let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), module, 0) };
            anyhow::ensure!(
                !hook.is_null(),
                "安装 Windows 全局快捷键拦截器失败：{}",
                std::io::Error::last_os_error()
            );
            state.hook = hook as usize;
        }
        state.binding = Some(InterceptedShortcut {
            key,
            modifiers,
            on_pressed,
        });
        Ok(())
    }

    unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code != HC_ACTION as i32 {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }
        let event = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if event.flags & LLKHF_INJECTED != 0 {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }
        let key_up = event.flags & LLKHF_UP != 0
            || wparam == WM_KEYUP as usize
            || wparam == WM_SYSKEYUP as usize;
        let key_down = wparam == WM_KEYDOWN as usize || wparam == WM_SYSKEYDOWN as usize;
        let (consume, swallow, on_pressed) = {
            let mut state = keyboard_hook_state().lock().unwrap();
            let vk = event.vkCode;
            if state.consumed_key == Some(vk) {
                let swallow = state.consumed_key_swallowed;
                if key_up {
                    state.consumed_key = None;
                }
                (true, swallow, None)
            } else if key_down {
                let on_pressed = state.binding.as_ref().and_then(|binding| {
                    if binding.key != vk {
                        return None;
                    }
                    let modifiers = event_modifiers(event.flags, |key| unsafe {
                        GetAsyncKeyState(i32::from(key)) < 0
                    });
                    if matches_shortcut(binding, vk, modifiers) {
                        Some(binding.on_pressed.clone())
                    } else {
                        None
                    }
                });
                if let Some(on_pressed) = on_pressed {
                    let swallow = !foreground_is_current_process();
                    state.consumed_key = Some(vk);
                    state.consumed_key_swallowed = swallow;
                    (true, swallow, Some(on_pressed))
                } else {
                    (false, false, None)
                }
            } else {
                (false, false, None)
            }
        };
        if let Some(on_pressed) = on_pressed {
            on_pressed();
        }
        // Keep the app's own settings capture available when it is focused.
        if consume && swallow {
            return 1;
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    fn foreground_is_current_process() -> bool {
        let mut process_id = 0;
        unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), &mut process_id);
        }
        process_id == std::process::id()
    }

    fn matches_shortcut(binding: &InterceptedShortcut, key: u32, modifiers: u8) -> bool {
        binding.key == key && modifiers == binding.modifiers
    }

    const ALT: u8 = 1;
    const CONTROL: u8 = 2;
    const SHIFT: u8 = 4;
    const SUPER: u8 = 8;

    fn event_modifiers(flags: u32, mut key_is_down: impl FnMut(u16) -> bool) -> u8 {
        // The hook can start while a modifier is already held, and another hook
        // can hide its transitions. Do not rely on previously observed events.
        // Alt is supplied with this event; the other keys have already updated
        // their async state when the shortcut's main key reaches this callback.
        let mut mask = if flags & LLKHF_ALTDOWN != 0 { ALT } else { 0 };
        if key_is_down(VK_CONTROL) {
            mask |= CONTROL;
        }
        if key_is_down(VK_SHIFT) {
            mask |= SHIFT;
        }
        if key_is_down(VK_LWIN) || key_is_down(VK_RWIN) {
            mask |= SUPER;
        }
        mask
    }

    fn modifier_mask(modifiers: HotKeyModifiers) -> u8 {
        let mut mask = 0;
        if modifiers.contains(HotKeyModifiers::ALT) {
            mask |= ALT;
        }
        if modifiers.contains(HotKeyModifiers::CONTROL) {
            mask |= CONTROL;
        }
        if modifiers.contains(HotKeyModifiers::SHIFT) {
            mask |= SHIFT;
        }
        if modifiers.contains(HotKeyModifiers::META) {
            mask |= SUPER;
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
    fn page_down_is_intercepted_only_with_the_configured_modifier() {
        let binding = InterceptedShortcut {
            key: VK_NEXT as u32,
            modifiers: ALT,
            on_pressed: Arc::new(|| {}),
        };

        assert!(!matches_shortcut(&binding, VK_NEXT as u32, 0));
        assert!(matches_shortcut(&binding, VK_NEXT as u32, ALT));
        assert!(!matches_shortcut(&binding, VK_NEXT as u32, ALT | CONTROL));
        assert!(!matches_shortcut(&binding, VK_PRIOR as u32, ALT));
    }

    #[cfg(test)]
    #[test]
    fn first_alt_shortcut_does_not_need_an_observed_alt_key_down() {
        let binding = InterceptedShortcut {
            key: VK_NEXT as u32,
            modifiers: ALT,
            on_pressed: Arc::new(|| {}),
        };
        let modifiers = event_modifiers(LLKHF_ALTDOWN, |_| false);

        assert!(matches_shortcut(&binding, VK_NEXT as u32, modifiers));
        assert!(!matches_shortcut(
            &binding,
            VK_NEXT as u32,
            event_modifiers(0, |_| false)
        ));
    }

    #[cfg(test)]
    #[test]
    fn detects_modifiers_held_before_the_hook_started() {
        for (key, modifier) in [
            (VK_CONTROL, CONTROL),
            (VK_SHIFT, SHIFT),
            (VK_LWIN, SUPER),
            (VK_RWIN, SUPER),
        ] {
            assert_eq!(event_modifiers(0, |vk| vk == key), modifier);
            assert_eq!(
                event_modifiers(LLKHF_ALTDOWN, |vk| vk == key),
                ALT | modifier
            );
        }
    }

    #[cfg(test)]
    #[test]
    fn released_modifiers_do_not_affect_the_next_shortcut() {
        assert_eq!(
            event_modifiers(LLKHF_ALTDOWN, |_| true),
            ALT | CONTROL | SHIFT | SUPER
        );
        assert_eq!(event_modifiers(LLKHF_ALTDOWN, |_| false), ALT);
        assert_eq!(event_modifiers(0, |_| false), 0);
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
    pub(super) fn configure_reader(hwnd: HWND) -> anyhow::Result<()> {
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
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            } != 0,
            "更新阅读窗口边框失败：{}",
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
        use windows_sys::{Win32::Foundation::RECT, core::w};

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
        fn reader_is_a_hidden_borderless_tool_window_in_normal_z_order() {
            let window = TestWindow::new();
            configure_reader(window.0).unwrap();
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
            configure_reader(window.0).unwrap();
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
