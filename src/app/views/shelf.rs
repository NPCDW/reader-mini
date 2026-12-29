use crate::{
    app::{Library, chapter_title, find_book},
    reading::paging::Start,
    services::api::Book,
};
use gpui::{prelude::*, *};
use gpui_component::{
    IconName,
    input::{Input, InputEvent, InputState},
    tooltip::Tooltip,
};

pub const ACCENT: u32 = 0x9be5ca;
pub const MUTED: u32 = 0x9ca9ac;
pub const BORDER: u32 = 0x343c42;

pub fn row() -> Div {
    div().flex().items_center().gap_3()
}
pub fn column() -> Div {
    div().flex().flex_col()
}
pub fn panel() -> Div {
    column()
        .bg(rgb(0x20252b))
        .rounded_lg()
        .border_1()
        .border_color(rgb(BORDER))
        .p_4()
        .gap_3()
        .flex_none()
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    row()
        .id(id)
        .justify_center()
        .rounded_md()
        .flex_none()
        .h(px(34.))
        .px_3()
        .cursor_pointer()
        .text_size(px(13.))
        .border_1()
        .border_color(rgb(if primary { ACCENT } else { 0x40494f }))
        .text_color(rgb(if primary { 0x162b23 } else { 0xd5dddc }))
        .bg(rgb(if primary { ACCENT } else { 0x282e34 }))
        .hover(move |s| s.bg(rgb(if primary { 0xb2f2db } else { 0x35413f })))
        .child(label.into())
}

pub fn input(
    value: String,
    hint: &'static str,
    window: &mut Window,
    cx: &mut Context<Library>,
) -> Entity<InputState> {
    let field = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(hint)
            .default_value(value)
    });
    cx.subscribe(&field, |_, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    field
}

pub struct Search {
    books: Entity<InputState>,
    chapters: Entity<InputState>,
    book_scroll: UniformListScrollHandle,
    chapter_scroll: UniformListScrollHandle,
}
impl Search {
    pub fn new(window: &mut Window, cx: &mut Context<Library>) -> Self {
        let books = input(String::new(), "搜索书名、作者或简介", window, cx);
        let chapters = input(String::new(), "搜索章节标题", window, cx);
        for (field, toc) in [(&books, false), (&chapters, true)] {
            cx.subscribe(field, move |l, _, event: &InputEvent, _| {
                if matches!(event, InputEvent::Change) {
                    l.search.scroll(toc).scroll_to_item(0, ScrollStrategy::Top);
                }
            })
            .detach();
        }
        Self {
            books,
            chapters,
            book_scroll: Default::default(),
            chapter_scroll: Default::default(),
        }
    }
    fn scroll(&self, toc: bool) -> &UniformListScrollHandle {
        if toc {
            &self.chapter_scroll
        } else {
            &self.book_scroll
        }
    }
    fn field(&self, toc: bool) -> &Entity<InputState> {
        if toc { &self.chapters } else { &self.books }
    }
    fn clear(&self, toc: bool, w: &mut Window, cx: &mut App) {
        self.field(toc).update(cx, |s, cx| s.set_value("", w, cx));
        self.scroll(toc).scroll_to_item(0, ScrollStrategy::Top);
    }
}

fn matches_book(book: &Book, needle: &str) -> bool {
    needle.is_empty()
        || [
            &book.name,
            &book.author,
            &book.intro,
            &book.dur_chapter_title,
        ]
        .iter()
        .any(|s| s.to_lowercase().contains(needle))
}

impl Library {
    fn rail(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let mut rail = column()
            .w(px(if narrow { 120. } else { 184. }))
            .flex_none()
            .h_full()
            .bg(rgb(0x1b2124))
            .border_r_1()
            .border_color(rgb(0x2d3635))
            .px_3()
            .py_5()
            .gap_2()
            .child(
                row()
                    .mb_5()
                    .px_1()
                    .child(
                        row()
                            .size(px(36.))
                            .rounded_lg()
                            .justify_center()
                            .bg(rgb(0x364f45))
                            .text_color(rgb(0xc6efda))
                            .text_size(px(22.))
                            .font_weight(FontWeight::BOLD)
                            .child("r."),
                    )
                    .when(!narrow, |r| {
                        r.child(div().font_weight(FontWeight::SEMIBOLD).child("reader-mini"))
                    }),
            );
        for (settings, label, icon) in [
            (false, "书架", IconName::BookOpen),
            (true, "设置", IconName::Settings),
        ] {
            rail = rail.child(
                row()
                    .id(label)
                    .p_3()
                    .rounded_md()
                    .cursor_pointer()
                    .child(icon)
                    .child(label)
                    .text_color(rgb(MUTED))
                    .hover(|s| s.bg(rgb(0x28312f)))
                    .when(self.editing == settings, |s| {
                        s.bg(rgb(0x2d4039)).text_color(rgb(0xc6f2db))
                    })
                    .when(!narrow && !settings, |s| {
                        s.child(
                            div()
                                .ml_auto()
                                .text_size(px(12.))
                                .child(self.books.items.len().to_string()),
                        )
                    })
                    .on_click(cx.listener(move |l, _, w, cx| {
                        w.blur(cx);
                        l.editing = settings;
                        l.settings.capture = None;
                        cx.notify();
                    })),
            );
        }
        rail.child(
            div()
                .mt_auto()
                .border_t_1()
                .border_color(rgb(BORDER))
                .pt_4()
                .px_2()
                .text_color(rgb(MUTED))
                .text_size(px(12.))
                .child(concat!("v", env!("CARGO_PKG_VERSION"))),
        )
    }

    fn book_row(&self, i: usize, cx: &Context<Self>) -> Div {
        let b = &self.books.items[i];
        let url = b.book_url.clone();
        let toc_url = url.clone();
        let opening = self.opening.is_some() && self.current_url == url;
        let intro = if b.intro.is_empty() {
            "暂无简介".into()
        } else {
            b.intro.clone()
        };
        let busy = self.opening.is_some();
        div().h(px(154.)).px_5().pb_3().child(
            row()
                .size_full()
                .bg(rgb(0x20252b))
                .rounded_lg()
                .border_1()
                .border_color(rgb(BORDER))
                .p_4()
                .gap_4()
                .child(
                    row()
                        .justify_center()
                        .flex_none()
                        .rounded_md()
                        .w(px(72.))
                        .h(px(102.))
                        .bg(rgb(0x30443e))
                        .text_color(rgb(0xc3e4d4))
                        .text_size(px(30.))
                        .child(b.name.chars().next().unwrap_or('?').to_string()),
                )
                .child(
                    column()
                        .min_w_0()
                        .flex_1()
                        .gap_1()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(17.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(b.name.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_color(rgb(MUTED))
                                .child(b.author.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(rgb(ACCENT))
                                .child(format!(
                                    "读至  {}",
                                    chapter_title(&b.dur_chapter_title, b.dur_chapter_index)
                                )),
                        )
                        .child(
                            div()
                                .id(("intro", i))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(intro.replace('\n', " "))
                                .tooltip(move |w, cx| Tooltip::new(intro.clone()).build(w, cx)),
                        ),
                )
                .child(
                    column()
                        .gap_2()
                        .flex_none()
                        .when(busy, |s| s.opacity(0.65))
                        .child(
                            button(("read", i), if opening { "加载中…" } else { "阅读" }, true)
                                .when(!busy, |s| {
                                    s.on_click(cx.listener(move |l, _, _, cx| l.resume(&url, cx)))
                                }),
                        )
                        .child(button(("toc", i), "查看目录", false).when(!busy, |s| {
                            s.on_click(cx.listener(move |l, _, w, cx| {
                                l.search.clear(true, w, cx);
                                l.open_toc(toc_url.clone(), cx);
                            }))
                        })),
                ),
        )
    }

    fn chapter_row(&self, i: usize, cx: &Context<Self>) -> Div {
        let title = chapter_title(&self.chapters.items[i].title, i as i64);
        let url = self.toc_url.clone().unwrap_or_default();
        div().px_5().h(px(46.)).child(
            row()
                .id(("chapter", i))
                .size_full()
                .px_3()
                .border_b_1()
                .border_color(rgb(BORDER))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(0x242d2e)))
                .child(
                    div()
                        .w(px(48.))
                        .text_color(rgb(MUTED))
                        .child((i + 1).to_string()),
                )
                .child(div().flex_1().truncate().child(title.clone()))
                .child(IconName::ChevronRight)
                .when(self.opening.is_none(), |s| {
                    s.on_click(cx.listener(move |l, _, _, cx| {
                        l.load(
                            url.clone(),
                            i as i64,
                            Some(title.clone()),
                            Start::Position(0),
                            cx,
                        )
                    }))
                }),
        )
    }

    fn shelf(&self, cx: &Context<Self>) -> Div {
        let toc = self.toc_url.is_some();
        let field = self.search.field(toc);
        let query = field.read(cx).value().trim().to_lowercase();
        // 过滤只产生原下标，空标题和重名章节仍能定位到接口里的同一章。
        let indices: Vec<usize> = if toc {
            self.chapters
                .items
                .iter()
                .enumerate()
                .filter(|(_, c)| query.is_empty() || c.title.to_lowercase().contains(&query))
                .map(|(i, _)| i)
                .collect()
        } else {
            self.books
                .items
                .iter()
                .enumerate()
                .filter(|(_, b)| matches_book(b, &query))
                .map(|(i, _)| i)
                .collect()
        };
        let (total, loading, error) = if toc {
            (
                self.chapters.items.len(),
                self.chapters.loading.is_some(),
                &self.chapters.error,
            )
        } else {
            (
                self.books.items.len(),
                self.books.loading.is_some(),
                &self.books.error,
            )
        };
        let count = format!(
            "{} / {} {}",
            indices.len(),
            total,
            if toc { "章" } else { "本书" }
        );
        let mut content = column().size_full().child(
            row()
                .p_5()
                .flex_none()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(19.))
                        .child(if toc { "章节目录" } else { "我的书架" }),
                )
                .child(div().text_color(rgb(MUTED)).text_size(px(12.)).child(count))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(field).cleanable(true)),
                )
                .child(
                    button(
                        "refresh",
                        if self.books.loading.is_some() {
                            "刷新中…"
                        } else {
                            "刷新书架"
                        },
                        false,
                    )
                    .when(self.books.loading.is_none(), |s| {
                        s.on_click(cx.listener(|l, _, _, cx| l.refresh(false, cx)))
                    }),
                ),
        );
        if let Some(url) = &self.toc_url {
            let name = find_book(&self.books.items, url)
                .map(|b| b.name.clone())
                .unwrap_or_default();
            content = content.child(
                row()
                    .px_5()
                    .pb_3()
                    .flex_none()
                    .child(button("back", "← 返回书架", false).on_click(cx.listener(
                        |l, _, _, cx| {
                            l.toc_url = None;
                            cx.notify();
                        },
                    )))
                    .child(div().flex_1().truncate().child(name))
                    .when(self.opening.is_some(), |r| r.child("加载中…")),
            );
        }
        if let Some(error) = error {
            content = content.child(
                row()
                    .mx_5()
                    .mb_3()
                    .rounded_md()
                    .p_3()
                    .bg(rgb(0x372929))
                    .text_color(rgb(0xf4aca1))
                    .child(div().flex_1().child(error.clone()))
                    .child(
                        button("retry", "重试", false).on_click(cx.listener(|l, _, _, cx| {
                            if let Some(url) = &l.toc_url {
                                l.open_toc(url.clone(), cx);
                            } else {
                                l.refresh(false, cx);
                            }
                        })),
                    ),
            );
        }
        if indices.is_empty() {
            let title = match (loading, error.is_some(), total > 0, toc) {
                (true, _, _, true) => "正在获取目录…",
                (true, _, _, false) => "正在获取书架…",
                (_, true, _, true) => "目录加载失败",
                (_, true, _, false) => "书架加载失败",
                (_, _, true, true) => "没有匹配的章节",
                (_, _, true, false) => "没有匹配的书",
                (_, _, _, true) => "暂无目录",
                _ => "书架还没有书",
            };
            return content.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .text_color(rgb(MUTED))
                    .child(IconName::BookOpen)
                    .child(title)
                    .when(total > 0, |s| {
                        s.child(button("clear", "清除搜索", false).on_click(cx.listener(
                            move |l, _, w, cx| {
                                l.search.clear(toc, w, cx);
                                cx.notify();
                            },
                        )))
                    })
                    .when(!toc && !loading && total == 0, |s| {
                        s.child(button("configure", "前往设置", false).on_click(cx.listener(
                            |l, _, _, cx| {
                                l.editing = true;
                                cx.notify();
                            },
                        )))
                    }),
            );
        }
        content.child(
            uniform_list(
                if toc { "chapters" } else { "books" },
                indices.len(),
                cx.processor(move |l, range: std::ops::Range<usize>, _, cx| {
                    indices[range]
                        .iter()
                        .map(|&i| {
                            if toc {
                                l.chapter_row(i, cx)
                            } else {
                                l.book_row(i, cx)
                            }
                        })
                        .collect()
                }),
            )
            .track_scroll(self.search.scroll(toc))
            .flex_1()
            .min_h_0(),
        )
    }
}

impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = window.viewport_size().width < px(810.);
        let mut body = column().flex_1().h_full().min_w_0();
        if let Some((error, text)) = &self.notice {
            body = body.child(
                row()
                    .mx_5()
                    .mt_3()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .flex_none()
                    .bg(rgb(if *error { 0x372929 } else { 0x223b31 }))
                    .text_color(rgb(if *error { 0xf4aca1 } else { ACCENT }))
                    .child(div().flex_1().child(text.clone()))
                    .child(
                        div()
                            .id("dismiss")
                            .p_1()
                            .cursor_pointer()
                            .child("×")
                            .on_click(cx.listener(|l, _, _, cx| {
                                l.notice = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        let page = if self.editing {
            self.settings_page(narrow, cx)
        } else {
            self.shelf(cx)
        };
        div()
            .size_full()
            .flex()
            .bg(rgb(0x17191e))
            .text_color(rgb(0xe3e9e7))
            .text_size(px(14.))
            .child(self.rail(narrow, cx))
            .child(body.child(div().flex_1().min_h_0().child(page)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Book, matches_book};
    #[test]
    fn search_includes_progress_and_intro() {
        let book = Book {
            intro: "Test".into(),
            dur_chapter_title: "序章".into(),
            ..Default::default()
        };
        assert!(matches_book(&book, "test"));
        assert!(matches_book(&book, "序"));
        assert!(!matches_book(&book, "尾声"));
    }
}
