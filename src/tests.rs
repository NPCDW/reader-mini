use crate::{
    app::find_book,
    config::{Config, Theme},
    services::api,
};

fn book(url: &str, name: &str) -> api::Book {
    api::Book {
        book_url: url.into(),
        name: name.into(),
        ..Default::default()
    }
}

/// 书架是照书找的，不是照下标。
///
/// 远端按阅读时间重排书架之后，主窗口手上那个下标已经指到别的书上，
/// 照下标续读就会「读 A 续到 B」—— 这正是要按 `bookUrl` 认书的原因。
#[test]
fn book_is_found_by_url_after_the_shelf_is_reordered() {
    let shelf = [
        book("https://example.org/a", "甲"),
        book("https://example.org/b", "乙"),
    ];
    // 读者点的是「甲」（下标 0）
    let target = shelf[0].book_url.clone();

    // 远端把「乙」排到了前面：原来那个下标下已经是另一本书了
    let reordered = [
        book("https://example.org/b", "乙"),
        book("https://example.org/a", "甲"),
    ];
    assert_eq!(reordered[0].name, "乙");
    assert_eq!(find_book(&reordered, &target).unwrap().name, "甲");
}

/// 书被远端移出书架之后找不到，也就不该再往上写进度
#[test]
fn missing_book_has_no_match() {
    let shelf = vec![book("https://example.org/a", "甲")];
    assert!(find_book(&shelf, "https://example.org/gone").is_none());
}

#[test]
fn default_config_has_an_active_theme() {
    let cfg = Config::default();
    assert_eq!(cfg.themes.len(), 1);
    assert_eq!(cfg.active_theme().id, cfg.read_theme_id);
}

/// 选中的主题被删掉之后，退回第一套 —— 不能留下一个指不到人的 id
#[test]
fn missing_active_theme_falls_back_to_the_first() {
    let mut cfg = Config {
        themes: vec![Theme {
            id: "a".into(),
            name: "甲".into(),
            bg: "#111111".into(),
            ..Theme::default()
        }],
        read_theme_id: "gone".into(),
        ..Default::default()
    };
    cfg.normalize_themes();
    assert_eq!(cfg.read_theme_id, "a");
    assert_eq!(cfg.active_theme().bg, "#111111");
}

/// 主题一个不剩（被删空了）也得有一套样式可读
#[test]
fn empty_theme_list_still_yields_a_theme() {
    let mut cfg = Config::default();
    cfg.themes.clear();
    cfg.normalize_themes();
    assert_eq!(cfg.themes.len(), 1);
    assert_eq!(cfg.active_theme().id, cfg.read_theme_id);
}
