//! 快捷键：把 `Ctrl+Alt+R` 这种写法转成全局快捷键，并统一写法。

/// 主键名与全局快捷键的对应。全局快捷键用 W3C 键盘事件的 `code`，
/// 字母是 `KeyX`、数字是 `DigitN` —— 和 Ctrl/Alt 组合在一起时尤其要写对。
fn code_of(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    if name.chars().count() == 1 {
        let c = name.chars().next()?;
        if c.is_ascii_alphabetic() {
            return Some(format!("Key{}", c.to_ascii_uppercase()));
        }
        if c.is_ascii_digit() {
            return Some(format!("Digit{c}"));
        }
    }
    let named = match upper.as_str() {
        "SPACE" | "空格" => "Space",
        "UP" | "ARROWUP" => "ArrowUp",
        "DOWN" | "ARROWDOWN" => "ArrowDown",
        "LEFT" | "ARROWLEFT" => "ArrowLeft",
        "RIGHT" | "ARROWRIGHT" => "ArrowRight",
        "PAGEUP" | "PGUP" => "PageUp",
        "PAGEDOWN" | "PGDN" => "PageDown",
        "HOME" => "Home",
        "END" => "End",
        "INSERT" | "INS" => "Insert",
        "ENTER" | "RETURN" => "Enter",
        "ESCAPE" | "ESC" => "Escape",
        "TAB" => "Tab",
        "F1" => "F1",
        "F2" => "F2",
        "F3" => "F3",
        "F4" => "F4",
        "F5" => "F5",
        "F6" => "F6",
        "F7" => "F7",
        "F8" => "F8",
        "F9" => "F9",
        "F10" => "F10",
        "F11" => "F11",
        "F12" => "F12",
        _ => return None,
    };
    Some(named.to_string())
}

/// 配置串 ->全局快捷键。认不出来返回 `None`。
pub fn to_accelerator(spec: &str) -> Option<String> {
    let mut mods: Vec<&str> = Vec::new();
    let mut code: Option<String> = None;
    for part in spec.split('+') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods.push("Ctrl"),
            "alt" | "option" => mods.push("Alt"),
            "shift" => mods.push("Shift"),
            "super" | "meta" | "win" | "cmd" => mods.push("Super"),
            other => code = code_of(other),
        }
    }
    let code = code?;
    mods.push(&code);
    Some(mods.join("+"))
}

use crate::config::Config;
#[cfg(not(windows))]
use global_hotkey::GlobalHotKeyManager;
use global_hotkey::hotkey::HotKey;
use gpui::{Keystroke, Modifiers};
use std::sync::Arc;

pub fn normalize(spec: &str) -> String {
    if spec.trim() == "+" {
        return "+".into();
    }
    spec.split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(key_name)
        .collect::<Vec<_>>()
        .join("+")
}

fn key_name(key: &str) -> String {
    match key.to_ascii_lowercase().as_str() {
        "control" | "ctrl" => "Ctrl",
        "option" | "alt" => "Alt",
        "shift" => "Shift",
        "cmd" | "command" | "win" | "meta" | "os" | "super" => "Super",
        "escape" | "esc" => "Esc",
        "pageup" | "pgup" => "PgUp",
        "pagedown" | "pgdn" => "PgDn",
        "left" | "arrowleft" => "Left",
        "right" | "arrowright" => "Right",
        "up" | "arrowup" => "Up",
        "down" | "arrowdown" => "Down",
        "space" | " " => "Space",
        "return" | "enter" => "Enter",
        _ => {
            let mut name = key.to_string();
            if let Some(first) = name.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            return name;
        }
    }
    .into()
}

pub fn single_modifier(m: Modifiers) -> Option<&'static str> {
    match (m.control, m.alt, m.shift, m.platform) {
        (true, false, false, false) => Some("Ctrl"),
        (false, true, false, false) => Some("Alt"),
        (false, false, true, false) => Some("Shift"),
        (false, false, false, true) => Some("Super"),
        _ => None,
    }
}

pub fn stroke(k: &Keystroke) -> String {
    let mut parts = vec![];
    let m = k.modifiers;
    if m.control {
        parts.push("Ctrl");
    }
    if m.alt {
        parts.push("Alt");
    }
    let key = key_name(&k.key);
    if m.shift && !(key.len() == 1 && key.as_bytes()[0].is_ascii_punctuation()) {
        parts.push("Shift");
    }
    if m.platform {
        parts.push("Super");
    }
    parts.push(&key);
    parts.join("+")
}

pub fn validate_reading(cfg: &Config) -> anyhow::Result<()> {
    let keys = [&cfg.key_hide, &cfg.key_next, &cfg.key_prev].map(|s| normalize(s));
    for (i, key) in keys.iter().enumerate() {
        anyhow::ensure!(
            !key.is_empty() && (key == "+" || !key.contains('+')),
            "阅读快捷键只能设置一个按键"
        );
        anyhow::ensure!(!keys[..i].contains(key), "三个阅读快捷键不能重复");
    }
    Ok(())
}

#[derive(Default)]
pub struct Binding {
    #[cfg(not(windows))]
    manager: Option<GlobalHotKeyManager>,
    #[cfg(windows)]
    _registration: Option<crate::platform::desktop::GlobalHotkeyRegistration>,
    current: Option<HotKey>,
}

impl Binding {
    pub fn bind(
        &mut self,
        spec: &str,
        on_pressed: Arc<dyn Fn() + Send + Sync>,
    ) -> anyhow::Result<()> {
        let acc =
            to_accelerator(spec).ok_or_else(|| anyhow::anyhow!("快捷键「{spec}」无法识别"))?;
        anyhow::ensure!(
            acc.contains('+'),
            "全局快捷键需要至少一个修饰键（如 Ctrl / Alt）"
        );
        let new = acc.parse::<HotKey>()?;
        if self.current == Some(new) {
            return Ok(());
        }
        #[cfg(windows)]
        {
            self._registration = Some(crate::platform::desktop::bind_global_hotkey(
                new, on_pressed,
            )?);
        }
        #[cfg(not(windows))]
        {
            let _ = on_pressed;
            #[cfg(target_os = "linux")]
            anyhow::ensure!(
                std::env::var_os("DISPLAY").is_some(),
                "全局快捷键需要 X11 或 XWayland"
            );
            if self.manager.is_none() {
                self.manager = Some(GlobalHotKeyManager::new()?);
            }
            let manager = self.manager.as_ref().unwrap();
            manager
                .register(new)
                .map_err(|e| anyhow::anyhow!("注册快捷键「{spec}」失败：{e}"))?;
            if let Some(old) = self.current
                && let Err(error) = manager.unregister(old)
            {
                let _ = manager.unregister(new);
                return Err(error.into());
            }
        }
        self.current = Some(new);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_common_specs() {
        assert_eq!(to_accelerator("Ctrl+Alt+R").unwrap(), "Ctrl+Alt+KeyR");
        assert_eq!(to_accelerator("ctrl+shift+f12").unwrap(), "Ctrl+Shift+F12");
        assert_eq!(to_accelerator("Super+Space").unwrap(), "Super+Space");
        assert_eq!(to_accelerator("Ctrl+Alt+PgUp").unwrap(), "Ctrl+Alt+PageUp");
        assert_eq!(to_accelerator("Alt+PgDn").unwrap(), "Alt+PageDown");
    }

    #[test]
    fn rejects_garbage() {
        assert!(to_accelerator("Ctrl+Alt+").is_none());
        assert!(to_accelerator("Ctrl+Alt+NotAKey").is_none());
    }

    #[test]
    fn normalizes_case() {
        assert_eq!(normalize("ctrl+alt+k"), "Ctrl+Alt+K");
        assert_eq!(normalize("CTRL + ALT + F12"), "Ctrl+Alt+F12");
        assert!(to_accelerator(&normalize("ctrl+alt+k")).is_some());
    }
}
