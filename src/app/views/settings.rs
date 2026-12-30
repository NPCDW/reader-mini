use crate::{
    app::{
        Command, Library, UpdateState,
        views::shelf::{ACCENT, MUTED, button, column, input, panel, row},
    },
    config::{Config, Theme},
    services::{api, hotkey},
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};
use std::collections::HashSet;

pub fn color(raw: &str) -> Option<u32> {
    let hex = raw.trim().strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => Some(
            hex.chars()
                .fold(0, |rgb, c| rgb * 256 + c.to_digit(16).unwrap() * 17),
        ),
        _ => None,
    }
}

fn validate_base_url(base_url: &str) -> anyhow::Result<()> {
    let valid = reqwest::Url::parse(base_url)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host());
    anyhow::ensure!(valid, "请填写 http:// 或 https:// 开头的服务地址");
    Ok(())
}

fn validate_themes(cfg: &Config) -> anyhow::Result<()> {
    anyhow::ensure!(!cfg.themes.is_empty(), "至少留一套字体主题");
    let mut names = HashSet::new();
    for t in &cfg.themes {
        let name = t.name.trim();
        anyhow::ensure!(!name.is_empty(), "字体主题要有名字");
        anyhow::ensure!(names.insert(name), "字体主题不要重名");
        anyhow::ensure!(
            (8..=72).contains(&t.font_size),
            "主题「{name}」的字号需为 8 至 72 之间的整数"
        );
        anyhow::ensure!(
            (1.0..=3.0).contains(&t.line_height),
            "主题「{name}」的行高需在 1 至 3 之间"
        );
        anyhow::ensure!(
            color(&t.bg).is_some() && color(&t.fg).is_some(),
            "主题「{name}」的颜色需采用 #RGB 或 #RRGGBB 格式"
        );
    }
    Ok(())
}

#[cfg(test)]
fn validate(cfg: &Config) -> anyhow::Result<()> {
    validate_base_url(&cfg.base_url)?;
    hotkey::validate_reading(cfg)?;
    validate_themes(cfg)
}

type Field = Entity<InputState>;
struct Editor {
    id: String,
    name: Field,
    bg: Field,
    fg: Field,
    size: Field,
    height: Field,
    family: Field,
    weight: String,
}

fn value(field: &Field, cx: &App) -> String {
    field.read(cx).value().to_string()
}

impl Editor {
    fn new(t: &Theme, w: &mut Window, cx: &mut Context<Library>) -> Self {
        Self {
            id: t.id.clone(),
            name: input(t.name.clone(), "主题名称", w, cx),
            bg: input(t.bg.clone(), "#181818", w, cx),
            fg: input(t.fg.clone(), "#bdbdbd", w, cx),
            size: input(t.font_size.to_string(), "8–72", w, cx),
            height: input(t.line_height.to_string(), "1–3", w, cx),
            family: input(t.font_family.clone(), "system-ui", w, cx),
            weight: t.font_weight.clone(),
        }
    }
    fn snapshot(&self, cx: &App) -> Theme {
        Theme {
            id: self.id.clone(),
            name: value(&self.name, cx),
            bg: value(&self.bg, cx),
            fg: value(&self.fg, cx),
            font_size: value(&self.size, cx).trim().parse().unwrap_or_default(),
            line_height: value(&self.height, cx).trim().parse().unwrap_or_default(),
            font_family: value(&self.family, cx),
            font_weight: self.weight.clone(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Slot {
    Hide,
    Next,
    Prev,
    Global,
}
impl Slot {
    fn label(self) -> &'static str {
        match self {
            Self::Hide => "隐藏窗口",
            Self::Next => "下一页",
            Self::Prev => "上一页",
            Self::Global => "全局快捷键",
        }
    }
    fn field(self, cfg: &mut Config) -> &mut String {
        match self {
            Self::Hide => &mut cfg.key_hide,
            Self::Next => &mut cfg.key_next,
            Self::Prev => &mut cfg.key_prev,
            Self::Global => &mut cfg.hotkey,
        }
    }
}

pub struct Settings {
    base: Field,
    themes: Vec<Editor>,
    active: usize,
    keys: Config,
    pub capture: Option<Slot>,
    focus: FocusHandle,
    deleting: bool,
}

impl Settings {
    pub fn new(cfg: &Config, w: &mut Window, cx: &mut Context<Library>) -> Self {
        let focus = cx.focus_handle();
        let base = input(cfg.base_url.clone(), "http://127.0.0.1:1122", w, cx);
        cx.subscribe(&base, |l, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                l.save_base_url(cx);
            }
        })
        .detach();
        cx.on_blur(&focus, w, |l, _, cx| {
            l.settings.capture = None;
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(w, |l, w, cx| {
            if !w.is_window_active() {
                l.settings.capture = None;
                cx.notify();
            }
        })
        .detach();
        Self {
            base,
            themes: cfg.themes.iter().map(|t| Editor::new(t, w, cx)).collect(),
            active: cfg
                .themes
                .iter()
                .position(|t| t.id == cfg.read_theme_id)
                .unwrap_or(0),
            keys: cfg.clone(),
            capture: None,
            focus,
            deleting: false,
        }
    }

    fn theme_snapshot(&self, cx: &App) -> Vec<Theme> {
        self.themes
            .iter()
            .map(|editor| {
                let mut theme = editor.snapshot(cx);
                theme.name = theme.name.trim().into();
                theme.bg = theme.bg.trim().into();
                theme.fg = theme.fg.trim().into();
                theme.font_family = theme.font_family.trim().into();
                theme
            })
            .collect()
    }

    fn add(&mut self, w: &mut Window, cx: &mut Context<Library>) {
        let mut theme = self.themes[self.active].snapshot(cx);
        let mut i = 1;
        while self
            .themes
            .iter()
            .any(|t| value(&t.name, cx).trim() == format!("主题 {i}"))
        {
            i += 1;
        }
        theme.name = format!("主题 {i}");
        theme.id = format!("t{}", api::now_ms());
        while self.themes.iter().any(|t| t.id == theme.id) {
            theme.id.push('x');
        }
        self.active = self.themes.len();
        self.themes.push(Editor::new(&theme, w, cx));
        cx.notify();
    }
}

impl Library {
    fn persist(
        &mut self,
        next: Config,
        success_message: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let rebind = self.cfg.hotkey != next.hotkey;
        if rebind {
            self.binding.bind(
                &next.hotkey,
                super::super::hotkey_action(self.commands.clone()),
            )?;
        }
        if let Err(e) = next.save() {
            if rebind {
                let _ = self.binding.bind(
                    &self.cfg.hotkey,
                    super::super::hotkey_action(self.commands.clone()),
                );
            }
            return Err(e);
        }
        let changed = next.base_url != self.cfg.base_url;
        if changed {
            self.save_progress();
            self.opening = None;
            self.document = None;
            self.read_error = None;
            self.current_url.clear();
            self.books = Default::default();
            self.chapters = Default::default();
            self.toc_url = None;
            let _ = self.commands.try_send(Command::Hide);
        }
        self.cfg = next;
        if changed {
            self.refresh(true, cx);
        }
        self.notice = None;
        self.success(success_message, cx);
        Ok(())
    }

    fn save_base_url(&mut self, cx: &mut Context<Self>) {
        let base_url = value(&self.settings.base, cx).trim().to_owned();
        if base_url == self.cfg.base_url {
            return;
        }
        if let Err(e) = validate_base_url(&base_url) {
            return self.error(e.to_string(), cx);
        }
        let cfg = Config {
            base_url,
            ..self.cfg.clone()
        };
        if let Err(e) = self.persist(cfg, "服务地址已保存", cx) {
            self.error(e.to_string(), cx);
        }
    }

    fn save_theme_settings(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let mut cfg = self.cfg.clone();
        cfg.themes = self.settings.theme_snapshot(cx);
        cfg.read_theme_id = self.settings.themes[self.settings.active].id.clone();
        validate_themes(&cfg)?;
        cfg.normalize_themes();
        self.persist(cfg, "阅读样式已应用", cx)
    }

    fn record(&mut self, slot: Slot, key: String, cx: &mut Context<Self>) {
        self.settings.capture = None;
        *slot.field(&mut self.settings.keys) = key;
        // 自动保存只能取对应的字段，服务地址和主题草稿仍留在编辑器里。
        let mut cfg = self.cfg.clone();
        if slot == Slot::Global {
            cfg.hotkey = self.settings.keys.hotkey.clone();
        } else {
            cfg.key_hide = hotkey::normalize(&self.settings.keys.key_hide);
            cfg.key_next = hotkey::normalize(&self.settings.keys.key_next);
            cfg.key_prev = hotkey::normalize(&self.settings.keys.key_prev);
            if let Err(e) = hotkey::validate_reading(&cfg) {
                return self.error(e.to_string(), cx);
            }
        }
        if let Err(e) = self.persist(cfg, "快捷键已保存", cx) {
            self.error(e.to_string(), cx);
        }
    }

    fn keyboard(&self, cx: &Context<Self>) -> Div {
        let mut keys = self.settings.keys.clone();
        let mut content = panel().child(heading("快捷键"));
        for slot in [Slot::Hide, Slot::Next, Slot::Prev, Slot::Global] {
            let active = self.settings.capture == Some(slot);
            let label = if active {
                "请按键…".into()
            } else {
                slot.field(&mut keys).clone()
            };
            content = content.child(
                row().justify_between().child(slot.label()).child(
                    button(slot.label(), label, active)
                        .w(px(174.))
                        .on_click(cx.listener(move |l, _, w, cx| {
                            l.settings.capture = Some(slot);
                            w.focus(&l.settings.focus, cx);
                            cx.notify();
                        })),
                ),
            );
        }
        content
            .child(note(format!("当前全局快捷键  {}", self.cfg.hotkey)))
            .child(note(
                "阅读键只录制一个按键，全局快捷键需带修饰键。录制后自动保存。",
            ))
    }

    fn theme_panel(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let editor = &self.settings.themes[self.settings.active];
        let theme = editor.snapshot(cx);
        let theme_dirty = self.settings.theme_snapshot(cx) != self.cfg.themes
            || self.settings.themes[self.settings.active].id != self.cfg.read_theme_id;
        let size = theme.font_size.clamp(8, 72) as f32;
        let mut tiles = row().flex_wrap().gap_2();
        for (i, e) in self.settings.themes.iter().enumerate() {
            let t = e.snapshot(cx);
            tiles = tiles.child(
                row()
                    .id(("theme", i))
                    .p_2()
                    .cursor_pointer()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if i == self.settings.active {
                        ACCENT
                    } else {
                        0x424b50
                    }))
                    .hover(|s| s.bg(rgb(0x303a3b)))
                    .child(
                        row()
                            .justify_center()
                            .size(px(36.))
                            .rounded_full()
                            .font_family(t.family())
                            .font_weight(t.weight())
                            .bg(rgb(color(&t.bg).unwrap_or(0x181818)))
                            .text_color(rgb(color(&t.fg).unwrap_or(0xbdbdbd)))
                            .child("Aa"),
                    )
                    .child(
                        column()
                            .max_w(px(160.))
                            .child(div().truncate().child(t.name))
                            .child(
                                note(format!("{} px · {}", t.font_size, t.font_family)).truncate(),
                            ),
                    )
                    .on_click(cx.listener(move |l, _, _, cx| {
                        l.settings.active = i;
                        cx.notify();
                    })),
            );
        }
        tiles = tiles.child(
            button("add-theme", "＋ 新增主题", false)
                .on_click(cx.listener(|l, _, w, cx| l.settings.add(w, cx))),
        );
        let preview = column()
            .justify_between()
            .rounded_md()
            .p_4()
            .min_h(px(160.))
            .overflow_hidden()
            .gap_3()
            .when(!narrow, |s| s.w(relative(0.36)))
            .bg(rgb(color(&theme.bg).unwrap_or(0x181818)))
            .text_color(rgb(color(&theme.fg).unwrap_or(0xbdbdbd)))
            .child(div().opacity(0.7).text_size(px(12.)).child("即时预览"))
            .child(
                div()
                    .font_family(theme.family())
                    .font_weight(theme.weight())
                    .text_size(px(size))
                    .line_height(px(size * theme.line_height.clamp(1., 3.)))
                    .child("这段字就是阅读页面的样子。"),
            )
            .child(
                div()
                    .opacity(0.7)
                    .text_size(px(12.))
                    .child("Aa · 中文排版示例"),
            );
        let mut weights = row().gap_1().flex_wrap();
        for (key, label) in [
            ("300", "300"),
            ("normal", "400"),
            ("500", "500"),
            ("600", "600"),
            ("bold", "700"),
            ("800", "800"),
        ] {
            weights = weights.child(
                button(label, label, theme.font_weight == key)
                    .px_2()
                    .h(px(28.))
                    .on_click(cx.listener(move |l, _, _, cx| {
                        l.settings.themes[l.settings.active].weight = key.into();
                        cx.notify();
                    })),
            );
        }
        let form = column()
            .gap_3()
            .flex_1()
            .min_w_0()
            .child(
                row()
                    .items_end()
                    .child(field("主题名称", &editor.name))
                    .child(
                        button("delete", "删除主题", false)
                            .when(self.settings.themes.len() > 1, |s| {
                                s.text_color(rgb(0xf4aca1))
                                    .on_click(cx.listener(|l, _, w, cx| {
                                        w.blur(cx);
                                        l.settings.deleting = true;
                                        cx.notify();
                                    }))
                            })
                            .when(self.settings.themes.len() == 1, |s| s.opacity(0.4)),
                    ),
            )
            .child(
                row()
                    .child(field("背景色", &editor.bg))
                    .child(field("字体色", &editor.fg)),
            )
            .child(
                row()
                    .child(field("字号", &editor.size))
                    .child(field("行高倍数", &editor.height)),
            )
            .child(field("字体", &editor.family))
            .child(column().gap_1().child(note("字重")).child(weights));
        panel()
            .child(heading("字体主题"))
            .child(tiles)
            .child(
                div()
                    .flex()
                    .gap_4()
                    .when(narrow, |s| s.flex_col())
                    .child(preview)
                    .child(form),
            )
            .child(row().justify_end().child(
                button("save-theme", "保存并应用", theme_dirty).on_click(cx.listener(
                    |l, _, _, cx| {
                        if let Err(e) = l.save_theme_settings(cx) {
                            l.error(e.to_string(), cx);
                        }
                    },
                )),
            ))
    }

    fn update_panel(&self, cx: &Context<Self>) -> Div {
        let status = match &self.update_state {
            UpdateState::Idle => "尚未检查更新".to_owned(),
            UpdateState::Checking => "正在检查更新…".to_owned(),
            UpdateState::Unavailable => "此版本暂未配置在线更新".to_owned(),
            UpdateState::UpToDate => "当前已是最新版本".to_owned(),
            UpdateState::Available(update) => format!("发现新版本 v{}", update.version),
            UpdateState::Installing => "正在下载并安装更新…".to_owned(),
            UpdateState::Installed => "更新安装已启动，请按提示完成安装".to_owned(),
        };
        let busy = matches!(
            &self.update_state,
            UpdateState::Checking | UpdateState::Installing
        );
        let mut content = panel()
            .child(heading("应用更新"))
            .child(
                row()
                    .justify_between()
                    .child(note(format!("当前版本 v{}", env!("CARGO_PKG_VERSION"))))
                    .child(
                        button(
                            "check-updates",
                            if matches!(&self.update_state, UpdateState::Checking) {
                                "检查中…"
                            } else {
                                "检查更新"
                            },
                            false,
                        )
                        .when(!busy, |s| {
                            s.on_click(cx.listener(|library, _, _, cx| {
                                library.check_for_updates(cx);
                            }))
                        }),
                    ),
            )
            .child(note(status));
        if let UpdateState::Available(update) = &self.update_state {
            let version = update.version.clone();
            content = content.child(
                row()
                    .justify_between()
                    .child(note(format!("v{version} 已可用")))
                    .child(
                        button("install-update", "下载并安装", true)
                            .on_click(cx.listener(|library, _, _, cx| library.install_update(cx))),
                    ),
            );
        }
        content
    }

    pub fn settings_page(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let blur = self.settings.keys.close_on_blur;
        let service = panel()
            .child(heading("书源服务"))
            .child(field("服务地址", &self.settings.base))
            .child(note("输入完成后按回车或离开输入框，服务地址会自动保存。"))
            .child(row().justify_between().child("失去焦点后自动收起").child(
                button("blur", if blur { "已开启" } else { "已关闭" }, blur).on_click(cx.listener(
                    move |l, _, _, cx| {
                        l.settings.keys.close_on_blur = !blur;
                        let cfg = Config {
                            close_on_blur: !blur,
                            ..l.cfg.clone()
                        };
                        if let Err(e) = l.persist(cfg, "设置已保存", cx) {
                            l.error(e.to_string(), cx);
                        }
                    },
                )),
            ))
            .child(note("开关更改后自动保存。"));
        let header = row()
            .p_5()
            .flex_none()
            .child(heading("设置"))
            .when(self.settings.capture.is_some(), |s| {
                s.child(note("正在录制快捷键")).child(
                    button("cancel-record", "取消录制", false).on_click(cx.listener(
                        |l, _, _, cx| {
                            l.settings.capture = None;
                            cx.notify();
                        },
                    )),
                )
            })
            .child(div().ml_auto());
        let scroll = column()
            .id("settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_5()
            .pb_5()
            .gap_4()
            .child(self.update_panel(cx))
            .child(self.theme_panel(narrow, cx))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap_4()
                    .when(narrow, |s| s.flex_col())
                    .child(div().flex_1().min_w_0().child(service))
                    .child(div().flex_1().min_w_0().child(self.keyboard(cx))),
            );
        column()
            .size_full()
            .relative()
            .track_focus(&self.settings.focus)
            .capture_key_down(cx.listener(|l, ev: &KeyDownEvent, w, cx| {
                let Some(slot) = l.settings.capture else {
                    return;
                };
                w.prevent_default();
                cx.stop_propagation();
                if ev.is_held {
                    return;
                }
                let key = if slot == Slot::Global {
                    hotkey::stroke(&ev.keystroke)
                } else {
                    hotkey::normalize(&ev.keystroke.key)
                };
                l.record(slot, key, cx);
            }))
            .on_modifiers_changed(cx.listener(|l, ev: &ModifiersChangedEvent, _, cx| {
                if let Some(slot) = l.settings.capture
                    && slot != Slot::Global
                    && let Some(key) = hotkey::single_modifier(ev.modifiers)
                {
                    l.record(slot, key.into(), cx);
                }
            }))
            .child(header)
            .child(scroll)
            .when(self.settings.deleting, |page| {
                page.child(
                    row()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(rgba(0x060709bd))
                        .justify_center()
                        .child(
                            panel()
                                .w(px(340.))
                                .child(heading("删除主题？"))
                                .child(format!(
                                    "确认删除「{}」？",
                                    value(&self.settings.themes[self.settings.active].name, cx)
                                ))
                                .child(
                                    row()
                                        .justify_end()
                                        .child(button("cancel", "取消", false).on_click(
                                            cx.listener(|l, _, _, cx| {
                                                l.settings.deleting = false;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(
                                            button("confirm", "确认删除", false)
                                                .text_color(rgb(0xff9988))
                                                .on_click(cx.listener(|l, _, _, cx| {
                                                    let s = &mut l.settings;
                                                    if s.themes.len() > 1 {
                                                        s.themes.remove(s.active);
                                                        s.active = s.active.min(s.themes.len() - 1);
                                                    }
                                                    s.deleting = false;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        ),
                )
            })
    }
}

fn heading(text: &'static str) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(16.))
        .child(text)
}
fn note(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(text.into())
}
fn field(label: &'static str, state: &Field) -> Div {
    column()
        .gap_1()
        .flex_1()
        .min_w_0()
        .child(note(label))
        .child(Input::new(state))
}

#[cfg(test)]
mod tests {
    use super::{Config, Theme, color, validate};
    #[test]
    fn validates_all_themes_and_service() {
        let mut c = Config::default();
        c.normalize_themes();
        assert!(validate(&c).is_ok());
        assert_eq!(color("#abc"), Some(0xaabbcc));
        assert_eq!(color("#ggg"), None);
        c.themes.push(Theme {
            name: "副本".into(),
            font_size: 99,
            ..Default::default()
        });
        assert!(validate(&c).is_err());
        c.themes.pop();
        c.base_url = "file:///tmp".into();
        assert!(validate(&c).is_err());
    }
}
