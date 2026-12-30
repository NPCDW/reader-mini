use self::views::{settings::Settings, shelf::Search};
use crate::services::api::{Book, Chapter};
use crate::{
    config::Config,
    reading::paging::{Document, Start},
    services::{api, hotkey, progress, updater},
};
use async_channel::Sender;
use gpui::{Context, Task};
use std::{sync::Arc, time::Duration};

pub(crate) mod views;

#[derive(Clone, Copy)]
pub(crate) enum Command {
    Shelf,
    CloseShelf,
    Toggle,
    ShowReader,
    Hide,
    Close,
    Quit,
}

fn hotkey_action(commands: Sender<Command>) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(move || {
        let _ = commands.try_send(Command::Toggle);
    })
}

pub(crate) fn find_book<'a>(books: &'a [Book], url: &str) -> Option<&'a Book> {
    books
        .iter()
        .find(|book| !url.is_empty() && book.book_url == url)
}

fn chapter_title(title: &str, index: i64) -> String {
    if title.is_empty() {
        format!("第 {} 章", index.saturating_add(1))
    } else {
        title.into()
    }
}

enum UpdateState {
    Idle,
    Checking,
    Unavailable,
    UpToDate,
    Available(Box<updater::Update>),
    Installing,
    Installed,
}

#[derive(Default)]
struct Catalog<T> {
    items: Vec<T>,
    loading: Option<Task<()>>,
    error: Option<String>,
}

pub(crate) struct Library {
    cfg: Config,
    binding: hotkey::Binding,
    commands: Sender<Command>,
    books: Catalog<Book>,
    chapters: Catalog<Chapter>,
    toc_url: Option<String>,
    current_url: String,
    search: Search,
    settings: Settings,
    editing: bool,
    notice: Option<(bool, String)>,
    dismiss: Option<Task<()>>,
    update_state: UpdateState,
    document: Option<Document>,
    opening: Option<Task<()>>,
    read_error: Option<String>,
    saves: progress::Writer,
    pending_save: Option<Task<()>>,
    pending_size: Option<Task<()>>,
}

impl Library {
    pub(crate) fn new(
        commands: Sender<Command>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cfg = Config::load();
        let mut this = Self {
            settings: Settings::new(&cfg, window, cx),
            cfg,
            binding: Default::default(),
            commands,
            books: Default::default(),
            chapters: Default::default(),
            toc_url: None,
            current_url: String::new(),
            search: Search::new(window, cx),
            editing: false,
            notice: None,
            dismiss: None,
            update_state: UpdateState::Idle,
            document: None,
            opening: None,
            read_error: None,
            saves: progress::Writer::new(),
            pending_save: None,
            pending_size: None,
        };
        if let Err(e) = this
            .binding
            .bind(&this.cfg.hotkey, hotkey_action(this.commands.clone()))
        {
            this.error(e.to_string(), cx);
        }
        this.refresh(true, cx);
        this
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.document.is_none() && self.opening.is_none()
    }

    pub(crate) fn resume_current_or_first(&mut self, cx: &mut Context<Self>) {
        let url = find_book(&self.books.items, &self.current_url)
            .or_else(|| self.books.items.first())
            .map(|book| book.book_url.clone());
        if let Some(url) = url {
            self.resume(&url, cx);
        } else {
            self.error("书架还没加载出来".into(), cx);
        }
    }

    pub(crate) fn reader_size(&self) -> (f32, f32) {
        (self.cfg.reader_width, self.cfg.reader_height)
    }

    pub(crate) fn command_sender(&self) -> Sender<Command> {
        self.commands.clone()
    }

    pub(crate) fn reader_open_failed(&mut self, message: String, cx: &mut Context<Self>) {
        self.opening = None;
        self.error(message, cx);
    }

    pub(crate) fn flush_pending_save(&mut self) {
        if self.pending_save.is_some() {
            self.save_progress();
        }
    }

    fn error(&mut self, message: String, cx: &mut Context<Self>) {
        self.dismiss = None;
        self.notice = Some((true, message));
        cx.notify();
    }

    fn success(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        if matches!(self.notice, Some((true, _))) {
            return;
        }
        self.notice = Some((false, message.into()));
        self.dismiss = Some(cx.spawn(async |this, cx| {
            tokio::time::sleep(Duration::from_millis(3200)).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if matches!(
            &self.update_state,
            UpdateState::Checking | UpdateState::Installing
        ) {
            return;
        }
        self.update_state = UpdateState::Checking;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = tokio::task::spawn_blocking(updater::check)
                .await
                .unwrap_or_else(|error| Err(error.into()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(updater::CheckResult::Unavailable) => {
                        this.update_state = UpdateState::Unavailable;
                    }
                    Ok(updater::CheckResult::UpToDate) => {
                        this.update_state = UpdateState::UpToDate;
                    }
                    Ok(updater::CheckResult::Available(update)) => {
                        let version = update.version.clone();
                        this.update_state = UpdateState::Available(update);
                        this.success(format!("发现新版本 v{version}，可在设置中下载并安装"), cx);
                    }
                    Err(error) => {
                        this.update_state = UpdateState::Idle;
                        this.error(format!("检查更新失败：{error:#}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn install_update(&mut self, cx: &mut Context<Self>) {
        let UpdateState::Available(update) = &self.update_state else {
            return;
        };
        let update = update.clone();
        let install_update = update.clone();
        self.update_state = UpdateState::Installing;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = tokio::task::spawn_blocking(move || updater::install(&install_update))
                .await
                .unwrap_or_else(|error| Err(error.into()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.update_state = UpdateState::Installed;
                        this.success("更新安装已启动，请按提示完成安装", cx);
                    }
                    Err(error) => {
                        this.update_state = UpdateState::Available(update);
                        this.error(format!("下载并安装更新失败：{error:#}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh(&mut self, quiet: bool, cx: &mut Context<Self>) {
        let base = self.cfg.base_url.clone();
        self.books.error = None;
        // 替换任务会取消上一份结果的交付，旧服务地址的响应不会盖过新书架。
        self.books.loading = Some(cx.spawn(async move |this, cx| {
            let result = tokio::spawn(async move { api::get_bookshelf(&base).await })
                .await
                .unwrap_or_else(|e| Err(e.into()));
            let _ = this.update(cx, |this, cx| {
                this.books.loading = None;
                match result {
                    Ok(books) => {
                        this.books.items = books;
                        if !quiet {
                            this.success("书架已更新", cx);
                        }
                    }
                    Err(e) => this.books.error = Some(format!("获取书架失败：{e}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_toc(&mut self, url: String, cx: &mut Context<Self>) {
        let base = self.cfg.base_url.clone();
        self.toc_url = Some(url.clone());
        self.chapters = Catalog::default();
        self.chapters.loading = Some(cx.spawn(async move |this, cx| {
            let result = tokio::spawn(async move { api::get_chapter_list(&base, &url).await })
                .await
                .unwrap_or_else(|e| Err(e.into()));
            let _ = this.update(cx, |this, cx| {
                this.chapters.loading = None;
                match result {
                    Ok(list) => this.chapters.items = list,
                    Err(e) => this.chapters.error = Some(format!("获取目录失败：{e}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn resume(&mut self, url: &str, cx: &mut Context<Self>) {
        let Some(book) = find_book(&self.books.items, url) else {
            return self.error("书架上找不到这本书".into(), cx);
        };
        let point = progress::resume(url, book.dur_chapter_index, &book.dur_chapter_title);
        let start = if point.chapter_index == book.dur_chapter_index && book.dur_chapter_pos > 0 {
            Start::Position(book.dur_chapter_pos as usize)
        } else {
            Start::Line(point.start_line)
        };
        self.load(
            point.book_url,
            point.chapter_index,
            Some(point.chapter_title),
            start,
            cx,
        );
    }

    fn load(
        &mut self,
        url: String,
        index: i64,
        title: Option<String>,
        start: Start,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = find_book(&self.books.items, &url) else {
            self.read_error = Some("书架上找不到这本书".into());
            return self.error("书架上找不到这本书".into(), cx);
        };
        let name = book.name.clone();
        let base = self.cfg.base_url.clone();
        let from_shelf = title.is_some();
        if from_shelf {
            let _ = self.commands.try_send(Command::ShowReader);
        }
        self.current_url = url.clone();
        self.read_error = None;
        self.opening = Some(cx.spawn(async move |this, cx| {
            let result = tokio::spawn(async move {
                let title = match title {
                    Some(t) => t,
                    None => {
                        let chapters = api::get_chapter_list(&base, &url).await?;
                        anyhow::ensure!(index >= 0, "已经是第一章");
                        chapters
                            .get(index as usize)
                            .ok_or_else(|| anyhow::anyhow!("已经是最后一章"))?
                            .title
                            .clone()
                    }
                };
                let text = api::get_book_content(&base, &url, index).await?;
                anyhow::ensure!(!text.is_empty(), "章节正文为空");
                Ok::<_, anyhow::Error>(Document::new(
                    url,
                    index,
                    chapter_title(&title, index),
                    text,
                    start,
                ))
            })
            .await
            .unwrap_or_else(|e| Err(e.into()));
            let _ = this.update(cx, |this, cx| {
                this.opening = None;
                match result {
                    Ok(document) => {
                        if this.document.as_ref().is_some_and(|old| {
                            old.url != document.url || old.index != document.index
                        }) {
                            this.save_progress();
                        }
                        this.document = Some(document);
                        this.schedule_save(1200, cx);
                        if from_shelf {
                            this.success(format!("正在阅读《{name}》"), cx);
                        }
                    }
                    Err(e) => {
                        this.read_error = Some(e.to_string());
                        if from_shelf {
                            this.error(format!("打开《{name}》失败：{e}"), cx);
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn step(&mut self, delta: i64, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        let Some(doc) = &mut self.document else {
            return;
        };
        self.read_error = None;
        if doc.step(delta) {
            self.schedule_save(5000, cx);
            cx.notify();
        } else {
            let url = doc.url.clone();
            let index = doc.index.saturating_add(delta);
            self.load(
                url,
                index,
                None,
                if delta < 0 {
                    Start::End
                } else {
                    Start::Position(0)
                },
                cx,
            );
        }
    }

    fn schedule_save(&mut self, millis: u64, cx: &mut Context<Self>) {
        self.pending_save = Some(cx.spawn(async move |this, cx| {
            tokio::time::sleep(Duration::from_millis(millis)).await;
            let _ = this.update(cx, |this, _| this.save_progress());
        }));
    }

    fn save_progress(&mut self) {
        self.pending_save = None;
        let Some(doc) = &self.document else {
            return;
        };
        let Some((line, pos)) = doc.position() else {
            return;
        };
        if let Some(book) = find_book(&self.books.items, &doc.url) {
            self.saves
                .save(&self.cfg.base_url, book, doc.index, &doc.title, line, pos);
        }
    }

    pub(crate) fn close_reader(&mut self, quitting: bool, cx: &mut Context<Self>) {
        self.opening = None;
        self.save_progress();
        self.document = None;
        self.read_error = None;
        if self.pending_size.take().is_some() {
            let _ = self.cfg.save();
        }
        let done = self.saves.flush();
        let base = self.cfg.base_url.clone();
        cx.spawn(async move |this, cx| {
            let _ = done.await;
            if quitting {
                cx.update(|cx| cx.quit());
            } else {
                let _ = this.update(cx, |this, cx| {
                    if this.cfg.base_url == base {
                        this.refresh(true, cx);
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}
