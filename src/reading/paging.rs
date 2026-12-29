use crate::config::Theme;
use gpui::{Decorations, FontWeight, Pixels, SharedString, Size, TextStyle, Window, px};
use std::ops::Range;

pub const SIDE: f32 = 18.;
pub const HEADER: f32 = 36.;
pub const FOOTER: f32 = 38.;
const CLIENT_SHADOW: Pixels = px(20.);
const CLIENT_BORDER: Pixels = px(1.);

fn content_size(window: &Window) -> Size<Pixels> {
    let mut size = window.viewport_size();
    let Decorations::Client { tiling } = window.window_decorations() else {
        return size;
    };
    let shadow = window
        .client_inset()
        .unwrap_or(if cfg!(target_os = "linux") {
            CLIENT_SHADOW
        } else {
            px(0.)
        });
    let inset = |tiled| {
        if tiled {
            px(0.)
        } else {
            shadow + CLIENT_BORDER
        }
    };
    size.width = (size.width - inset(tiling.left) - inset(tiling.right)).max(px(0.));
    size.height = (size.height - inset(tiling.top) - inset(tiling.bottom)).max(px(0.));
    size
}

impl Theme {
    pub fn family(&self) -> SharedString {
        let first = self
            .font_family
            .split(',')
            .next()
            .unwrap_or_default()
            .trim()
            .trim_matches(['\'', '"']);
        match first {
            "system-ui" | "sans-serif" | "" => ".SystemUIFont".into(),
            "serif" if cfg!(windows) => "SimSun".into(),
            "serif" => "Noto Serif CJK SC".into(),
            "monospace" if cfg!(windows) => "Consolas".into(),
            "monospace" => "DejaVu Sans Mono".into(),
            _ => first.to_owned().into(),
        }
    }

    pub fn weight(&self) -> FontWeight {
        match self.font_weight.as_str() {
            "bold" => FontWeight::BOLD,
            s => FontWeight(s.parse::<f32>().unwrap_or(400.).clamp(100., 900.)),
        }
    }
}

#[derive(Clone, Copy)]
pub enum Start {
    Position(usize),
    Line(usize),
    End,
}

struct Row {
    text: SharedString,
    line: usize,
    // 沿用文本接口的 UTF-16 字符串下标，并计入段落间的换行符。
    pos: usize,
}

#[derive(Default)]
struct Pages {
    rows: Vec<Row>,
    per_page: usize,
    current: usize,
    length: usize,
}

impl Pages {
    fn stride(&self) -> usize {
        self.per_page.saturating_sub(1).max(1)
    }

    fn page_count(&self) -> usize {
        if self.rows.len() <= self.per_page {
            1
        } else {
            1 + (self.rows.len() - self.per_page).div_ceil(self.stride())
        }
    }

    fn paragraph(&mut self, line: usize, text: &str, breaks: impl Iterator<Item = usize>) {
        if line > 0 {
            self.length += 1;
        }
        let mut from = 0;
        for to in breaks.chain([text.len()]) {
            if to < from || (from == to && !text.is_empty()) {
                continue;
            }
            let part = &text[from..to];
            self.rows.push(Row {
                text: SharedString::new(part.trim_end_matches('\r')),
                line,
                pos: self.length,
            });
            self.length += part.encode_utf16().count();
            from = to;
        }
    }

    fn locate(&mut self, anchor: Start) {
        let row = match anchor {
            Start::End => self.rows.len().saturating_sub(1),
            Start::Line(n) => self.rows.iter().position(|row| row.line == n).unwrap_or(0),
            Start::Position(pos) if pos <= self.length => self
                .rows
                .partition_point(|row| row.pos <= pos)
                .saturating_sub(1),
            _ => 0,
        };
        self.current = (row / self.stride()).min(self.page_count() - 1);
    }

    fn visible(&self) -> Range<usize> {
        let first = self.current * self.stride();
        first..(first + self.per_page).min(self.rows.len())
    }
}

pub struct Document {
    pub url: String,
    pub index: i64,
    pub title: String,
    text: SharedString,
    anchor: Start,
    layout: Option<(Size<Pixels>, Theme)>,
    pages: Pages,
    pub line_height: Pixels,
}

impl Document {
    pub fn new(url: String, index: i64, title: String, text: String, anchor: Start) -> Self {
        Self {
            url,
            index,
            title,
            text: text.into(),
            anchor,
            layout: None,
            pages: Pages::default(),
            line_height: px(0.),
        }
    }

    pub fn reflow(&mut self, theme: &Theme, window: &Window) -> anyhow::Result<()> {
        let size = content_size(window);
        if self
            .layout
            .as_ref()
            .is_some_and(|(s, t)| *s == size && t == theme)
        {
            return Ok(());
        }
        let font_size = px(theme.font_size.clamp(8, 72) as f32);
        let width = (size.width - px(SIDE * 2.)).max(font_size);
        let height = (size.height - px(HEADER + FOOTER)).max(font_size);
        let style = TextStyle {
            font_family: theme.family(),
            font_weight: theme.weight(),
            ..Default::default()
        };
        let lines = window.text_system().shape_text(
            self.text.clone(),
            font_size,
            &[style.to_run(self.text.len())],
            Some(width),
            None,
        )?;
        let mut natural = font_size;
        let mut pages = Pages::default();
        for (i, line) in lines.iter().enumerate() {
            natural = natural.max(line.ascent() + line.descent());
            let breaks = line
                .wrap_boundaries()
                .iter()
                .map(|b| line.runs()[b.run_ix].glyphs[b.glyph_ix].index);
            pages.paragraph(i, &line.text, breaks);
        }
        self.line_height = (natural * theme.line_height.clamp(1., 3.))
            .ceil()
            .min(height);
        pages.per_page = ((height / self.line_height).floor() as usize).max(1);
        pages.locate(self.anchor);
        self.pages = pages;
        self.layout = Some((size, theme.clone()));
        Ok(())
    }

    pub fn position(&self) -> Option<(usize, i64)> {
        let row = self.pages.rows.get(self.pages.visible().start)?;
        Some((row.line, row.pos as i64))
    }

    pub fn visible_text(&self) -> impl Iterator<Item = SharedString> + '_ {
        self.pages.rows[self.pages.visible()]
            .iter()
            .map(|row| row.text.clone())
    }

    pub fn info(&self) -> String {
        let p = &self.pages;
        let count = p.rows.len().max(1);
        let percent = (p.visible().end * 100 + count / 2) / count;
        format!("第 {}/{} 页 · {percent}%", p.current + 1, p.page_count())
    }

    pub fn step(&mut self, delta: i64) -> bool {
        let p = &mut self.pages;
        let Some(next) = p.current.checked_add_signed(delta as isize) else {
            return false;
        };
        if next >= p.page_count() {
            return false;
        }
        p.current = next;
        self.anchor = Start::Position(p.rows[p.visible().start].pos);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_pages_share_the_boundary_line() {
        let mut doc = Document::new("u".into(), 3, String::new(), String::new(), Start::End);
        doc.pages
            .paragraph(0, "甲乙丙丁戊", [3, 6, 9, 12].into_iter());
        doc.pages.per_page = 2;
        assert_eq!(doc.pages.visible(), 0..2);
        assert!(doc.step(1));
        assert_eq!(doc.pages.visible(), 1..3);
        assert_eq!(
            doc.pages.rows[doc.pages.visible().start].text.as_ref(),
            "乙"
        );
        assert!(doc.step(1));
        assert_eq!(doc.pages.visible(), 2..4);
        assert!(doc.step(1));
        assert_eq!(doc.pages.visible(), 3..5);
        assert_eq!(doc.info(), "第 4/4 页 · 100%");
        assert!(!doc.step(1));
        assert!(doc.step(-1));
        assert_eq!(doc.pages.visible(), 2..4);
        doc.pages.locate(Start::End);
        assert_eq!(doc.position(), Some((0, 3)));
    }

    #[test]
    fn utf16_resume_and_blank_lines_survive_reflow() {
        let mut p = Pages {
            per_page: 2,
            ..Default::default()
        };
        p.paragraph(0, "甲😀乙", [7].into_iter());
        p.paragraph(1, "", std::iter::empty());
        p.paragraph(2, "末行", std::iter::empty());
        assert_eq!(
            p.rows.iter().map(|r| r.pos).collect::<Vec<_>>(),
            [0, 3, 5, 6]
        );
        p.locate(Start::Position(5));
        assert_eq!(p.current, 2);
        p.per_page = 1;
        p.locate(Start::Line(2));
        assert_eq!(p.current, 3);
        p.locate(Start::Position(999));
        assert_eq!(p.current, 0);
    }
}
