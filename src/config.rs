//! 配置：baseUrl、阅读样式（含字体 / 字重）、快捷键、阅读窗口尺寸、失焦是否自动收起。
//!
//! 落在系统配置目录（`~/.config/reader-mini/config.json`，Windows 在 `%APPDATA%`），
//! 不进仓库、不进安装包。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 一套字体主题：名字 + 阅读窗口要的那几样样式。
///
/// 设置页里可以存好几套，「一个圆圈 + 圆圈底下的名字」就是它在界面上的样子
/// （圆圈的背景是这个 `bg`，圈里那个「字」用的是 `fg` 与这套字体）。
/// 读者选中哪一套，阅读窗口就照哪一套排 —— 见 `Config::active_theme`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Theme {
    pub id: String,
    pub name: String,
    /// 阅读页面的底色
    pub bg: String,
    /// 正文字色
    pub fg: String,
    pub font_size: i32,
    /// CSS `font-family` 的值，如 `system-ui, sans-serif`
    pub font_family: String,
    /// CSS `font-weight`：100..900 或 normal / bold
    pub font_weight: String,
    /// 行高倍数（相对字号）
    pub line_height: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            id: "default".into(),
            name: "默认主题".into(),
            bg: "#181818".into(),
            fg: "#bdbdbd".into(),
            font_size: 20,
            font_family: "system-ui".into(),
            font_weight: "normal".into(),
            line_height: 1.5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub base_url: String,
    /// 字体主题：可以有好几套，`read_theme_id` 指的那一套是「正在用的」
    pub themes: Vec<Theme>,
    /// 正在用的主题的 id；指不到人时（主题被删了）退回第一套
    pub read_theme_id: String,
    /// 阅读窗口内的三个快捷键：隐藏窗口 / 下一页 / 上一页。
    /// 只写主键与修饰键的配置串（如 `Esc`、`PgDn`），阅读窗口照它认键；
    /// 除这三个之外的一概不理（含鼠标滚轮与右键）
    pub key_hide: String,
    pub key_next: String,
    pub key_prev: String,
    pub hotkey: String,
    pub reader_width: f32,
    pub reader_height: f32,
    /// 阅读窗口失去焦点时自动收起。默认关：点一下别处窗口就没了，容易误伤读者
    pub close_on_blur: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            base_url: "http://127.0.0.1:1122".into(),
            themes: vec![Theme::default()],
            read_theme_id: "default".into(),
            key_hide: "Esc".into(),
            key_next: "PgDn".into(),
            key_prev: "PgUp".into(),
            hotkey: "Alt+PgDn".into(),
            reader_width: 460.0,
            reader_height: 560.0,
            close_on_blur: false,
        }
    }
}

fn dir() -> PathBuf {
    directories::ProjectDirs::from("io", "readermini", "reader-mini")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    dir().join("config.json")
}

impl Config {
    pub fn load() -> Self {
        let mut cfg: Self = std::fs::read_to_string(config_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        cfg.normalize_themes();
        cfg
    }

    /// 保证主题列表和当前选择始终可供设置页与阅读窗口使用。
    pub fn normalize_themes(&mut self) {
        if self.themes.is_empty() {
            self.themes.push(Theme::default());
        }
        for (i, t) in self.themes.iter_mut().enumerate() {
            if t.id.is_empty() {
                t.id = format!("t{i}");
            }
            if t.name.trim().is_empty() {
                t.name = if i == 0 {
                    "默认主题".into()
                } else {
                    format!("主题 {}", i + 1)
                };
            }
            if t.font_size <= 0 {
                t.font_size = Theme::default().font_size;
            }
            if t.line_height <= 0.0 {
                t.line_height = Theme::default().line_height;
            }
            if t.bg.is_empty() {
                t.bg = Theme::default().bg;
            }
            if t.fg.is_empty() {
                t.fg = Theme::default().fg;
            }
            if t.font_family.trim().is_empty() {
                t.font_family = Theme::default().font_family;
            }
            if t.font_weight.trim().is_empty() {
                t.font_weight = Theme::default().font_weight;
            }
        }
        if !self.themes.iter().any(|t| t.id == self.read_theme_id) {
            self.read_theme_id = self.themes[0].id.clone();
        }
    }

    /// 正在用的那一套主题。
    ///
    /// 阅读窗口读取样式的唯一入口。选中项失效时使用第一套可用主题。
    pub fn active_theme(&self) -> Theme {
        self.themes
            .iter()
            .find(|t| t.id == self.read_theme_id)
            .or_else(|| self.themes.first())
            .cloned()
            .unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}
