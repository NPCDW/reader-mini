use crate::{
    app::{Command, Library, views::settings::color},
    platform::desktop,
    reading::paging::{FOOTER, HEADER, SIDE},
    services::hotkey,
};
use gpui::{prelude::*, *};
use gpui_component::label::Label;
use std::time::{Duration, Instant};

pub struct Reader {
    library: Entity<Library>,
    focus: FocusHandle,
    shown: bool,
    blur: Option<Task<()>>,
    interacted: Instant,
    modifiers: Modifiers,
}

impl Reader {
    pub fn new(library: Entity<Library>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        cx.observe_window_activation(window, Self::activation)
            .detach();
        cx.observe_window_bounds(window, |this, window, cx| {
            this.interacted = Instant::now();
            let size = window.viewport_size();
            let (width, height) = (f32::from(size.width), f32::from(size.height));
            this.library.update(cx, |l, cx| {
                if width < 260.
                    || height < 200.
                    || (width, height) == (l.cfg.reader_width, l.cfg.reader_height)
                {
                    return;
                }
                l.cfg.reader_width = width;
                l.cfg.reader_height = height;
                l.pending_size = Some(cx.spawn(async |this, cx| {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    let _ = this.update(cx, |l, cx| {
                        l.pending_size = None;
                        if let Err(e) = l.cfg.save() {
                            l.error(e.to_string(), cx);
                        }
                    });
                }));
            });
            cx.notify();
        })
        .detach();
        Self {
            library,
            focus,
            shown: true,
            blur: None,
            interacted: Instant::now(),
            modifiers: Modifiers::default(),
        }
    }

    pub fn on_show(&mut self) {
        self.shown = true;
        self.blur = None;
        self.interacted = Instant::now();
    }
    pub fn on_hide(&mut self) {
        self.shown = false;
        self.blur = None;
    }

    fn activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.blur = None;
        self.modifiers = Modifiers::default();
        if window.is_window_active() || !self.shown || !self.library.read(cx).cfg.close_on_blur {
            return;
        }
        self.blur = Some(cx.spawn_in(window, async |this, cx| {
            // 窗口管理器在拖动、缩放和重新映射时可能短暂转移焦点。
            loop {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let done = this
                    .update_in(cx, |this, window, cx| {
                        let l = this.library.read(cx);
                        if window.is_window_active() || !this.shown || !l.cfg.close_on_blur {
                            return true;
                        }
                        if this.interacted.elapsed() < Duration::from_millis(800) {
                            return false;
                        }
                        let _ = l.commands.try_send(Command::Hide);
                        true
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
    }

    fn key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.shown {
            return false;
        }
        self.library.update(cx, |l, cx| {
            if hotkey::normalize(&l.cfg.key_hide) == key {
                let _ = l.commands.try_send(Command::Hide);
                true
            } else if hotkey::normalize(&l.cfg.key_next) == key {
                l.step(1, cx);
                true
            } else if hotkey::normalize(&l.cfg.key_prev) == key {
                l.step(-1, cx);
                true
            } else {
                false
            }
        })
    }

    fn resize_handles(&self, cx: &Context<Self>) -> Vec<Div> {
        use CursorStyle::*;
        use ResizeEdge::*;
        // Keep the hit areas inside the client region so all edges and corners
        // remain reachable without relying on a native window frame.
        let edge = px(8.);
        let corner = px(14.);
        [
            (Top, ResizeUpDown, div().top_0().left_0().w_full().h(edge)),
            (
                Bottom,
                ResizeUpDown,
                div().bottom_0().left_0().w_full().h(edge),
            ),
            (
                Left,
                ResizeLeftRight,
                div().top_0().left_0().h_full().w(edge),
            ),
            (
                Right,
                ResizeLeftRight,
                div().top_0().right_0().h_full().w(edge),
            ),
            (
                TopLeft,
                ResizeUpLeftDownRight,
                div().top_0().left_0().size(corner),
            ),
            (
                TopRight,
                ResizeUpRightDownLeft,
                div().top_0().right_0().size(corner),
            ),
            (
                BottomLeft,
                ResizeUpRightDownLeft,
                div().bottom_0().left_0().size(corner),
            ),
            (
                BottomRight,
                ResizeUpLeftDownRight,
                div().bottom_0().right_0().size(corner),
            ),
        ]
        .into_iter()
        .map(|(edge, cursor, handle)| {
            handle.absolute().occlude().cursor(cursor).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.interacted = Instant::now();
                    cx.stop_propagation();
                    desktop::drag(window, Some(edge));
                }),
            )
        })
        .collect()
    }
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.library.read(cx).cfg.active_theme();
        let layout_error = self.library.update(cx, |l, _| {
            l.document
                .as_mut()
                .and_then(|doc| doc.reflow(&theme, window).err())
        });
        let l = self.library.read(cx);
        let doc = l.document.as_ref();
        let title = doc.map(|d| d.title.clone()).unwrap_or_default();
        let status = if l.opening.is_some() {
            Some("加载中…".into())
        } else {
            layout_error
                .map(|e| e.to_string())
                .or_else(|| l.read_error.clone())
        };
        let action = |id: &'static str, label: String| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0x80808040)))
                .child(label)
        };
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .px(px(SIDE))
            .font_family(theme.family())
            .font_weight(theme.weight())
            .text_size(px(theme.font_size.clamp(8, 72) as f32));
        if let Some(doc) = doc {
            body = body
                .line_height(doc.line_height)
                .children(doc.visible_text().enumerate().map(|(line_index, line)| {
                    div()
                        .flex_none()
                        .w_full()
                        .min_w_0()
                        .h(doc.line_height)
                        .overflow_hidden()
                        .child(
                            Label::new(line)
                                .id(("reader-text", line_index))
                                .w_full()
                                .min_w_0()
                                .h(doc.line_height)
                                .line_height(doc.line_height)
                                .selectable(true)
                                .whitespace_nowrap(),
                        )
                }));
        }
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .text_size(px(12.))
            .bg(rgb(color(&theme.bg).unwrap_or(0x181818)))
            .text_color(rgb(color(&theme.fg).unwrap_or(0xbdbdbd)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.key(&hotkey::stroke(&ev.keystroke), cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, _, cx| {
                let prev = std::mem::replace(&mut this.modifiers, ev.modifiers);
                if !prev.modified()
                    && let Some(key) = hotkey::single_modifier(ev.modifiers)
                {
                    this.key(key, cx);
                }
            }))
            .child(
                div()
                    .h(px(HEADER))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_3()
                    .opacity(0.75)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .truncate()
                            .cursor_move()
                            .child(format!("⠿  {title}"))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.interacted = Instant::now();
                                    cx.stop_propagation();
                                    desktop::drag(window, None);
                                }),
                            ),
                    )
                    .child(
                        action("close", "×".into())
                            .text_size(px(17.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.library.read(cx).commands.try_send(Command::Close);
                            })),
                    ),
            )
            .child(body)
            .child(
                div()
                    .h(px(FOOTER))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_3()
                    .gap_1()
                    .opacity(0.8)
                    .child(action("prev", l.cfg.key_prev.clone()).on_click(cx.listener(
                        |this, _, _, cx| this.library.update(cx, |l, cx| l.step(-1, cx)),
                    )))
                    .child(action("next", l.cfg.key_next.clone()).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.library.update(cx, |l, cx| l.step(1, cx))
                        }),
                    ))
                    .child(
                        div()
                            .ml_auto()
                            .child(doc.map(|d| d.info()).unwrap_or_default()),
                    ),
            )
            .when_some(status, |root, message| {
                root.child(
                    div()
                        .absolute()
                        .top(px(HEADER))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0x303740))
                                .text_color(rgb(0xffffff))
                                .child(message),
                        ),
                )
            })
            .children(self.resize_handles(cx))
    }
}
