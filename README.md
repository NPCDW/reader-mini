# reader-mini

面向 Windows 和 Linux 的 GPUI 桌面阅读器。UI、窗口和分页由 Rust 原生实现。

## 功能

- 书架按书名、作者、简介和当前阅读章节搜索，支持阅读和查看目录。章节目录支持按标题筛选。
- 阅读窗口按主题和窗口尺寸排版，逐屏翻页，并在章节边界切换到相邻章节。正文行会完整落在单页内。
- 上次阅读位置保存在本地并同步到服务端，书籍始终按 `bookUrl` 关联。
- 可配置多个阅读主题，包括背景色、文字色、字体、字号、字重和行高。
- 阅读快捷键可录制独立按键，全局快捷键默认使用 `Alt+PgDn`。系统托盘和全局快捷键可以呼出或收起阅读窗口。
- 阅读窗口支持拖动、调整大小、记住窗口尺寸和失焦收起。关闭主窗口时应用收起到系统托盘。
- 设置和阅读位置保存在系统配置目录。Linux 使用 `~/.config/reader-mini/`，Windows 使用 `%APPDATA%\readermini\reader-mini\config\`。
- 默认阅读主题使用 `#181818` 背景、`#bdbdbd` 文字、20px 字号和 1.5 倍行高。失焦收起默认关闭。

## 项目结构

```text
src/
  main.rs                 GPUI 应用入口和运行时初始化
  app/                    书架与阅读窗口共享的 Library 实体和视图
    mod.rs                应用状态、请求编排和阅读进度生命周期
    views/                GPUI Render 视图
      mod.rs
      shelf.rs            书架、目录和共享控件样式
      reader.rs           无边框阅读窗口
      settings.rs         服务地址、主题和快捷键设置
  platform/
    mod.rs
    desktop.rs            GPUI 窗口、托盘和系统级窗口操作
  reading/
    mod.rs
    paging.rs             正文排版、行位置和分页
  services/
    mod.rs
    api.rs                书架、目录、正文和进度接口
    hotkey.rs             快捷键录制和全局注册
    progress.rs           本地记录和顺序同步
  config.rs               当前配置结构、主题状态和持久化
  tests.rs                应用状态和配置回归测试
build.rs                  Windows 图标资源
icons/                    应用与托盘图标
```

`main.rs` 启动 GPUI Application。`app::Library` 保存应用状态，通过 `Entity<Library>` 在主窗口与阅读窗口之间共享。`app::views` 从 Entity 读取状态并通过 GPUI callbacks 发起操作。网络请求和进度写入在 services 中处理，桌面 API 集中在 platform 中。阅读行测量和分页算法位于 reading。

## 服务接口

应用访问配置的书源地址，接口字段和响应信封格式见 [README-api.md](./README-api.md)。

| 接口 | 方法 | 作用 |
| --- | --- | --- |
| `/getBookshelf` | GET | 获取书架 |
| `/getChapterList?url=<bookUrl>` | GET | 获取章节目录 |
| `/getBookContent?url=<bookUrl>&index=<n>` | GET | 获取章节正文 |
| `/saveBookProgress` | POST | 保存阅读位置 |

## 开发

需要 Rust stable。Debian 或 Ubuntu 的 Linux 构建还需要图形系统开发依赖。

```bash
sudo apt-get install libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-xkb-dev libwayland-dev libfontconfig1-dev libvulkan-dev pkg-config
cargo run
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

## 打包

打包工具通过 `cargo install cargo-packager --locked` 安装。先构建 release 二进制，再执行对应平台的打包命令。

```bash
cargo build --locked --release
cargo packager --release --formats deb
cargo packager --release --formats appimage
```

Windows 安装包使用 `cargo packager --release --formats nsis`。GPUI release shader 编译需要 Windows SDK 中的 `fxc.exe`，Windows release 应在 Windows 构建环境执行。所有打包产物写入 `target/packages/`。版本标签构建会将 Linux x86、Linux ARM 和 Windows 安装包附加到 GitHub Release。

## 自动更新

AppImage 和 Windows NSIS 安装包会在应用启动时检查 GitHub 最新 Release，并通过 `cargo-packager-updater` 校验签名后安装更新。Linux `.deb` 安装不执行原地更新。

更新检查需要构建时嵌入清单地址和公钥。GitHub Actions 发布工作流会设置这两个编译环境变量，本地构建默认不启用更新检查。

发布前需要运行 `cargo packager signer generate --ci --path private.key` 生成 minisign 密钥，将 `private.key` 内容保存为仓库 Actions secret `CARGO_PACKAGER_SIGN_PRIVATE_KEY`，并将 `private.key.pub` 内容保存为 Actions repository variable `READER_MINI_UPDATE_PUBKEY`。工作流会为安装包签名并生成 `updater.json`，再将清单附加到 Release。
