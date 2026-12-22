<script setup>
import { computed, onMounted, onUnmounted, reactive, ref } from "vue";
import {
  call,
  getAppVersion,
  getBookshelf,
  getChapterList,
  cacheBooks,
  getConfig,
  hideReader,
  on,
  openReader,
  refreshReaderStyle,
  saveConfig,
  send,
  setCurrentBook,
  showReader,
} from "./bridge";
import SettingsPage from "./components/SettingsPage.vue";
import { continueIndex, findBook } from "./bookshelf";
import { migrate } from "./theme";

const tab = ref("shelf");
const page = ref("books");
const books = ref([]);
const chapters = ref([]);
/**
 * 最后一本读过的书，按 `bookUrl` 记 —— 不能记下标。
 *
 * 书架会被远端按阅读时间重排，收起阅读窗口后又会悄悄刷一次书架，
 * 手上那个下标早就指到别的书上去了。快捷键续读要是照下标取，
 * 就会「打开 A、收起、打开 B」轮流出现（见 ISSUE #12）。
 */
const currentBookUrl = ref("");
const loading = ref(false);
/** 正在打开的书的 bookUrl：后端要先联网取正文，这一下不是抬手就有的 */
const openingUrl = ref("");
const status = ref("");

const config = ref(null);
/** 设置页实例：顶栏那颗「保存」要能叫它交作业（见 `saveFromTopbar`） */
const settingsRef = ref(null);
/** 设置保存后递增，让已开着的阅读窗口重新读一遍样式 */
const styleTick = ref(0);
/** 阅读窗口最近一次回传的位置，收起 / 退出时用它把进度收干净 */
const readerState = reactive({
  bookUrl: "",
  chapterIndex: 0,
  title: "",
  line: 0,
  pos: 0,
});
let pollTimer = null;
let stopTick = null;
let stopPos = null;
let stopClosed = null;
let stopFailed = null;

// 与 Rust 侧 Config::default() 同一套默认值
const DEFAULT_CONFIG = {
  baseUrl: "http://127.0.0.1:1122",
  themes: [],
  readThemeId: "",
  readBg: "#181818",
  readFg: "#bdbdbd",
  readFontSize: 20,
  readFontFamily: "system-ui",
  readFontWeight: "normal",
  readLineHeight: 1.5,
  keyHide: "Esc",
  keyNext: "PgDn",
  keyPrev: "PgUp",
  hotkey: "Alt+PgDn",
  readerWidth: 460,
  readerHeight: 560,
  // 阅读窗口失焦即收起是个容易误伤的行为（点一下别处窗口就没了），默认关掉
  closeOnBlur: false,
};

/** 版本号：通过 Tauri 接口读取当前应用版本 */
const version = ref("");

/** 设置页里那份表单有没有改过：顶栏的「保存」据此决定亮不亮 */
const dirty = ref(false);

/** 当前目录属于哪本书（目录页标题旁那行小字） */
const currentBookName = computed(
  () => findBook(books.value, currentBookUrl.value)?.name ?? "",
);

async function bootstrap() {
  try {
    const raw = { ...DEFAULT_CONFIG, ...(await getConfig()) };
    // 旧配置里那些散着的 readXxx 到这里才变成「默认主题」
    const { themes, id } = migrate(raw);
    config.value = { ...raw, themes, readThemeId: id };
  } catch {
    config.value = { ...DEFAULT_CONFIG };
  }
  await refresh();
}

/**
 * 拉一次书架。
 *
 * `quiet` 是收起阅读窗口后自动刷的那一次：它不写状态栏 —— 那是后台刷新，
 * 读者要看到的还是「已收起《…》」，不是「书架已更新」。
 */
async function refresh(quiet = false) {
  loading.value = true;
  try {
    const list = await getBookshelf();
    books.value = list;
    await cacheBooks(list);
    if (!quiet) status.value = "书架已更新";
  } catch (e) {
    if (!quiet) status.value = `获取书架失败: ${e}`;
  } finally {
    loading.value = false;
  }
}

/** 打开某本书：带上这本书 + 上次读到的章节与行号 */
async function read(idx) {
  if (idx < 0 || idx >= books.value.length) return;
  // 认书一律用 bookUrl：远端可能刚把书架重排过，这个下标指的是眼前这份列表，
  // 等它传到后端时可能已经指到别的书上了
  const book = books.value[idx];
  if (openingUrl.value) return;
  currentBookUrl.value = book.bookUrl;
  // 这几步都要走网络（问续读点、取正文），等的时候按钮上给个「加载中」
  openingUrl.value = book.bookUrl;
  status.value = `正在打开《${book.name}》…`;
  try {
    await setCurrentBook(book.bookUrl);
    const point = await call("resume_point", { bookUrl: book.bookUrl }).catch(
      () => null,
    );
    const chapterIndex = point?.chapterIndex ?? book.durChapterIndex ?? 0;
    const title = point?.chapterTitle || book.durChapterTitle || book.name;
    // 「阅读」不是一个开关：窗口关着就打开，开着就把这本交到开着的那一个上，
    // 不会把正在读的窗口收掉（收起是快捷键 / 托盘那一下的事，见 `handleToggle`）
    await openReader({
      bookUrl: book.bookUrl,
      chapterIndex,
      chapterTitle: title,
      startLine: point?.startLine ?? 0,
      styleTick: styleTick.value,
    });
    status.value = `正在阅读《${book.name}》`;
  } catch (e) {
    status.value = `打开阅读窗口失败: ${e}`;
  } finally {
    openingUrl.value = "";
  }
}

/** 目录里点某章：从该章正文最开始读起 */
async function openChapter(chapterIndex) {
  // 目录属于哪本书同样按 bookUrl 认：这份目录是打开时拉的，
  // 期间书架可能已经被重排过
  const book = findBook(books.value, currentBookUrl.value);
  if (!book) {
    status.value = "请先从书架打开一本书的目录";
    return;
  }
  const ch = chapters.value[chapterIndex];
  // 目录下标就是 getBookContent 的 index，不能因为空标题重新编号
  const title = ch?.title || `第${chapterIndex + 1}章`;
  page.value = "books";
  // 后端要联网取这一章的正文，等的时候目录上给个「加载中」
  openingUrl.value = book.bookUrl;
  status.value = `正在打开《${book.name}》…`;
  try {
    // 从目录进是按章节读，阅读窗口开着就带上新样式一起刷新
    await openReader({
      bookUrl: book.bookUrl,
      chapterIndex,
      chapterTitle: title,
      startLine: 0,
      styleTick: styleTick.value,
    });
    status.value = `正在阅读《${book.name}》`;
  } catch (e) {
    status.value = `打开阅读窗口失败: ${e}`;
  } finally {
    openingUrl.value = "";
  }
}

async function openToc(idx) {
  currentBookUrl.value = books.value[idx].bookUrl;
  await setCurrentBook(books.value[idx].bookUrl);
  page.value = "toc";
  loading.value = true;
  try {
    chapters.value = await getChapterList(books.value[idx].bookUrl);
  } catch (e) {
    status.value = `获取目录失败: ${e}`;
    chapters.value = [];
  } finally {
    loading.value = false;
  }
}

/**
 * 托盘「继续阅读」/ 全局快捷键：同一套续读规则。
 *
 * 窗口只是被收起了（收起是 `hide`，内容还在它自己那里）时直接把它叫出来：
 * 不再走 `open_reader` —— 那一路要联网取正文（窗口得先摆「加载中」），
 * 还会按服务端记的位置把读者挪走，而读者要的就是刚才那一屏。
 */
async function continueReading() {
  if (await showReader().catch(() => false)) {
    status.value = "已呼出阅读窗口";
    return;
  }
  if (!books.value.length) {
    status.value = "书架还没加载出来";
    return;
  }
  // 认书只认 bookUrl，下标只在眼前这份列表里临时算一下。
  // 记住的下标会在书架被重排后指到别的书上 —— 那正是「两本书轮流出现」的来源
  await read(continueIndex(books.value, currentBookUrl.value));
}

async function handleToggle(name) {
  if (name === "reader") {
    await continueReading();
    return;
  }
  // 收起只是把窗口藏起来：窗口手上的书、章、第几屏全都还在，再按一下就是原样。
  // 不走 `close_reader`：那一路要联网写进度、写完再让主窗口刷一次书架，
  // 读者按完收起还得等这一圈。翻页本来就上报过，还攒着的那一次让窗口自己发掉
  if (name === "close") {
    send("reader://flush").catch(() => {});
    await hideReader().catch(() => {});
    return;
  }
  // 退出要把进度收干净：这时窗口可能已经没了，手上这份位置就是唯一线索
  if (name === "quit") {
    await call("close_reader", {
      chapterIndex: readerState.chapterIndex,
      chapterTitle: readerState.title,
      line: readerState.line,
      pos: readerState.pos ?? 0,
      hide: true,
    }).catch(() => {});
    await call("quit_app").catch(() => {});
  }
}

async function saveSettings(next) {
  try {
    const saved = {
      ...DEFAULT_CONFIG,
      ...(await saveConfig({ ...config.value, ...next })),
    };
    // 后端会把主题整理一遍（补 id / 补名字 / 选中项兜底），照它回来的那份为准
    const { themes, id } = migrate(saved);
    config.value = { ...saved, themes, readThemeId: id };
    dirty.value = false;
    // 背景色 / 字色 / 字号 / 行高改了，已经开着的阅读窗口也得换上新样式：
    // 递增标记 + 重新呼出一次，阅读窗口收到就原地重排
    styleTick.value += 1;
    await refreshReaderStyle(styleTick.value).catch(() => {});
    status.value = `设置已保存并已应用；快捷键已生效：${config.value.hotkey}`;
    return "";
  } catch (e) {
    const msg = String(e);
    status.value = msg;
    return msg;
  }
}

/**
 * 顶栏那颗「保存」：让设置页走它自己那一套校验（颜色、快捷键冲突），
 * 校验过了再交给 `saveSettings`。校验没过就把那句话留在状态栏 ——
 * 顶栏离设置页远，光在那儿标红读者看不见。
 */
async function saveFromTopbar() {
  const message = await settingsRef.value?.submit();
  if (message) status.value = message;
}

onMounted(async () => {
  getAppVersion()
    .then((value) => {
      version.value = value;
    })
    .catch(() => {});
  await bootstrap();
  // 托盘菜单与全局快捷键的信号都落在同一条队列里。
  // 后端在入队时会发一个 `reader://tick` 提示，但定时轮询才是取走信号的地方 ——
  // 只靠事件会漏（窗口还没起来时发的就丢了），只靠轮询又慢，
  // 所以两个都留着，轮询兜底。
  pollTimer = setInterval(async () => {
    const name = await call("poll_toggle").catch(() => null);
    if (name) await handleToggle(name);
  }, 300);
  stopTick = await on("reader://tick", async () => {
    const name = await call("poll_toggle").catch(() => null);
    if (name) await handleToggle(name);
  });
  // 阅读窗口每次定位都回传一下「读到哪」，退出时才有东西可写
  stopPos = await on("reader://position", (event) => {
    Object.assign(readerState, event.payload ?? {});
  });
  // 阅读窗口收起、后端把进度写进服务端之后才发这个：这时拉一次书架，
  // 书架上「读至第几章」才是刚读到的那一章
  stopClosed = await on("reader://closed", () => {
    refresh(true);
  });
  // 窗口是立刻叫出来的、正文在后台取：取不到由后端回头说一声，写进状态栏
  stopFailed = await on("reader://failed", (event) => {
    status.value = String(event.payload ?? "取正文失败");
  });
});

onUnmounted(() => {
  stopTick?.();
  stopPos?.();
  stopClosed?.();
  stopFailed?.();
  if (pollTimer) clearInterval(pollTimer);
});
</script>

<template>
  <div class="shell">
    <aside class="rail">
      <div class="brand">
        <span class="mark" aria-hidden="true">r.</span>
        <span class="name">reader-mini</span>
      </div>
      <nav class="nav" aria-label="主导航">
        <button
          :class="['nav-item', { on: tab === 'shelf' }]"
          :aria-current="tab === 'shelf' ? 'page' : undefined"
          aria-label="书架"
          title="书架"
          @click="tab = 'shelf'"
        >
          <span class="ico" aria-hidden="true">▤</span>
          <span>书架</span>
          <span class="badge">{{ books.length }}</span>
        </button>
        <button
          :class="['nav-item', { on: tab === 'settings' }]"
          :aria-current="tab === 'settings' ? 'page' : undefined"
          aria-label="设置"
          title="设置"
          @click="tab = 'settings'"
        >
          <span class="ico" aria-hidden="true">⚙</span>
          <span>设置</span>
        </button>
      </nav>
      <div class="rail-foot">
        <p v-if="version" class="ver">v{{ version }}</p>
      </div>
    </aside>

    <div class="body">
      <header class="topbar">
        <h1>{{ tab === "shelf" ? (page === "toc" ? "章节目录" : "我的书架") : "设置" }}</h1>
        <p v-if="tab === 'shelf'" class="crumb">
          {{ page === "books" ? `${books.length} 本书` : currentBookName }}
        </p>
        <span class="grow" />
        <!-- 书架的右上角：刷新书架；设置的右上角：保存 -->
        <button
          v-if="tab === 'shelf'"
          class="top-action"
          :disabled="loading"
          @click="refresh()"
        >
          {{ loading ? "刷新中…" : "刷新书架" }}
        </button>
        <button
          v-else
          class="top-action primary"
          :class="{ armed: dirty }"
          @click="saveFromTopbar"
        >
          保存
        </button>
      </header>

      <main
        v-if="tab === 'shelf'"
        :class="['content', page === 'toc' ? 'toc-page' : 'shelf-page']"
      >
        <template v-if="page === 'books'">
          <article v-for="(book, i) in books" :key="book.bookUrl || i" class="book">
            <div class="cover" aria-hidden="true">
              {{ (book.name || "?").slice(0, 1) }}
            </div>
            <div class="info">
              <h3>{{ book.name }}</h3>
              <p class="meta">{{ book.author }}</p>
              <p class="progress">
                <span>读至 {{ book.durChapterIndex }} 章</span>
                <span class="sep">·</span>
                <span class="ell">{{ book.durChapterTitle }}</span>
              </p>
              <p class="intro">{{ book.intro }}</p>
            </div>
            <div class="ops">
              <button
                class="primary"
                :disabled="openingUrl !== ''"
                @click="read(i)"
              >
                <span
                  v-if="openingUrl === book.bookUrl"
                  class="spinner"
                  aria-hidden="true"
                />
                {{ openingUrl === book.bookUrl ? "加载中…" : "阅读" }}
              </button>
              <button class="plain" @click="openToc(i)">查看目录</button>
            </div>
          </article>
          <div v-if="!books.length" class="empty" role="status">
            <span :class="['empty-mark', { spinning: loading }]" aria-hidden="true">{{ loading ? "↻" : "书" }}</span>
            <h2>{{ loading ? "正在获取书架" : "书架还没有书" }}</h2>
            <p>{{ loading ? "正在从服务同步书籍，请稍候。" : "先在设置中填写服务地址，再刷新书架。" }}</p>
            <button v-if="!loading" class="empty-action" @click="tab = 'settings'">前往设置 <span aria-hidden="true">→</span></button>
          </div>
        </template>

        <template v-else>
          <div class="toc-head">
            <button class="plain" @click="page = 'books'">← 返回书架</button>
            <strong>目录</strong>
            <span class="grow" />
            <span class="crumb">{{ chapters.length }} 章</span>
          </div>
          <ul class="toc">
            <li v-for="(ch, i) in chapters" :key="i">
              <button class="chapter-row" @click="openChapter(i)">
                <span class="no">{{ i + 1 }}</span>
                <span class="t">{{ ch.title || ('第 ' + (i + 1) + ' 章') }}</span>
                <span class="chapter-arrow" aria-hidden="true">→</span>
              </button>
            </li>
          </ul>
          <div v-if="!chapters.length" class="empty" role="status">
            <span class="empty-mark" aria-hidden="true">▤</span>
            <h2>{{ loading ? '正在获取目录' : '暂无目录' }}</h2>
            <p>{{ loading ? '正在同步章节信息，请稍候。' : '这本书目前没有可显示的章节。' }}</p>
          </div>
        </template>
      </main>

      <SettingsPage
        v-else
        ref="settingsRef"
        :config="config"
        :on-save="saveSettings"
        @dirty="dirty = $event"
      />

      <footer class="statusbar" role="status">
        <span :class="['status', { busy: loading }]">{{ status || "就绪" }}</span>
      </footer>
    </div>
  </div>
</template>

<style scoped>
.shell {
  --app-bg: #17191e;
  --app-line: #303740;
  --app-accent: #9be5ca;
  display: flex;
  height: 100%;
  overflow: hidden;
  background: var(--app-bg);
}

.rail {
  display: flex;
  flex: 0 0 200px;
  flex-direction: column;
  padding: 22px 12px 16px;
  border-right: 1px solid #2d3635;
  background: linear-gradient(178deg, #1d2525, #1a1f22 45%, #191d21);
}

.brand {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 7px 30px;
}

.mark {
  display: grid;
  place-items: center;
  flex: 0 0 37px;
  height: 37px;
  border: 1px solid #526f61;
  border-radius: 11px;
  background: linear-gradient(145deg, #3b5d4c, #283a32);
  color: #d0f3df;
  font-family: Georgia, serif;
  font-size: 23px;
  font-weight: 700;
  letter-spacing: -0.08em;
}

.name {
  color: #edf0ef;
  font-size: 14px;
  font-weight: 650;
}

.nav {
  display: flex;
  flex-direction: column;
  gap: 6px;
  width: 100%;
}

.nav-item {
  position: relative;
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 43px;
  padding: 0 10px;
  border: 1px solid transparent;
  border-radius: 9px;
  background: transparent;
  color: #a3adab;
  font: inherit;
  font-size: 14px;
  text-align: left;
  cursor: pointer;
  transition: background 140ms ease, border-color 140ms ease;
}

.nav-item:hover {
  border-color: #343e3d;
  background: #252c2d;
  color: #e7edeb;
}

.nav-item.on {
  border-color: #3c5248;
  background: linear-gradient(110deg, #293a32, #252e2e);
  color: #c9f0dc;
  box-shadow: inset 2px 0 var(--app-accent);
}

.ico {
  display: grid;
  place-items: center;
  flex: 0 0 24px;
  height: 24px;
  border: 1px solid #394342;
  border-radius: 7px;
  background: #252c2d;
  color: #afc0b7;
}

.nav-item.on .ico {
  border-color: #4b6759;
  background: #33493d;
  color: #c9f0dc;
}

.badge,
.crumb {
  padding: 3px 8px;
  border: 1px solid #394441;
  border-radius: 99px;
  background: #232a29;
  color: #a5b9ae;
  font-size: 11px;
  white-space: nowrap;
}

.badge {
  min-width: 23px;
  margin-left: auto;
  text-align: center;
  font-variant-numeric: tabular-nums;
}

.nav-item.on .badge {
  border-color: #496858;
  background: #334a3d;
  color: #d1f1df;
}

.rail-foot {
  margin-top: auto;
  padding: 16px 9px 0;
  border-top: 1px solid #303939;
}

.ver {
  margin: 0;
  color: #84908e;
  font-size: 11px;
}

.body {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
}

.topbar {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: 12px;
  min-height: 78px;
  padding: 14px 23px;
  border-bottom: 1px solid #2c3235;
  background: linear-gradient(100deg, #1c2023, #191e20);
}

.topbar h1 {
  flex-shrink: 0;
  margin: 0;
  color: #edf0ef;
  font-size: 20px;
  font-weight: 600;
  letter-spacing: -0.025em;
}

.crumb {
  overflow: hidden;
  min-width: 0;
  max-width: 260px;
  margin: 0;
  text-overflow: ellipsis;
}

.grow {
  flex: 1;
}

.top-action,
.ops button,
.toc-head button,
.empty-action {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  min-height: 36px;
  padding: 0 13px;
  border: 1px solid #3d4848;
  border-radius: 8px;
  background: #252d2e;
  color: #d5ddda;
  font: inherit;
  font-size: 12px;
  cursor: pointer;
  transition: border-color 140ms ease, background 140ms ease;
}

.top-action {
  flex-shrink: 0;
  min-width: 100px;
}

.top-action:hover:not(:disabled),
.ops .plain:hover,
.toc-head button:hover {
  border-color: #5b7568;
  background: #303938;
}

.top-action.primary,
.ops .primary,
.empty-action {
  border-color: #8bc8a8;
  background: var(--app-accent);
  color: #14251d;
  font-weight: 650;
}

.top-action.primary:hover,
.ops .primary:hover:not(:disabled),
.empty-action:hover {
  border-color: #b6f1d5;
  background: #b6f1d5;
}

.top-action.primary.armed {
  box-shadow: 0 0 0 3px rgba(155, 229, 202, 0.16);
}

button:disabled {
  opacity: 0.6;
  cursor: default;
}

.content {
  flex: 1;
  min-width: 0;
  min-height: 0;
  padding: 22px 23px 25px;
  overflow-y: auto;
  background:
    radial-gradient(ellipse at 93% 0%, rgba(96, 148, 126, 0.07), transparent 36%),
    var(--app-bg);
}

.shelf-page {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  align-content: start;
  gap: 14px;
}

.book {
  display: grid;
  grid-template-columns: 60px minmax(0, 1fr);
  grid-template-rows: 1fr auto;
  gap: 14px;
  min-width: 0;
  padding: 16px;
  border: 1px solid var(--app-line);
  border-radius: 13px;
  background: linear-gradient(145deg, #1f232a, #1b1e24);
  box-shadow: 0 8px 20px rgba(0, 0, 0, 0.12);
  transition: border-color 140ms ease;
}

.book:hover {
  border-color: #536c60;
}

.cover {
  position: relative;
  display: grid;
  place-items: center;
  height: 86px;
  border: 1px solid #526b5e;
  border-radius: 5px 8px 8px 5px;
  background: linear-gradient(145deg, #426b59, #233c34);
  color: #e0f4e8;
  font-family: "Songti SC", "STSong", serif;
  font-size: 27px;
  box-shadow: inset 4px 0 rgba(13, 25, 20, 0.22), 0 5px 13px rgba(0, 0, 0, 0.22);
}

.cover::before {
  position: absolute;
  inset: 7px 5px 7px 9px;
  border: 1px solid rgba(235, 248, 237, 0.2);
  border-radius: 3px;
  content: "";
}

.book:nth-child(4n + 2) .cover {
  border-color: #72654c;
  background: linear-gradient(145deg, #675e43, #3a3629);
  color: #f0e7ca;
}

.book:nth-child(4n + 3) .cover {
  border-color: #596778;
  background: linear-gradient(145deg, #53667c, #2d3c4a);
  color: #dceafa;
}

.book:nth-child(4n) .cover {
  border-color: #785c56;
  background: linear-gradient(145deg, #694e4a, #3d302e);
  color: #f5dfd9;
}

.info {
  min-width: 0;
}

.info h3 {
  display: -webkit-box;
  overflow: hidden;
  margin: 0;
  color: #edf0ee;
  font-size: 15px;
  font-weight: 600;
  line-height: 1.5;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 2;
}

.meta,
.progress,
.intro {
  margin: 6px 0 0;
  color: #99a5a0;
  font-size: 12px;
  line-height: 1.6;
}

.progress {
  display: flex;
  align-items: center;
  gap: 5px;
  color: #a9cbb9;
  font-size: 11px;
}

.progress > span:first-child,
.sep {
  flex-shrink: 0;
}

.sep {
  color: #63716e;
}

.ell {
  overflow: hidden;
  min-width: 0;
  color: #8e9d99;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.intro {
  display: -webkit-box;
  overflow: hidden;
  color: #929c99;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 2;
}

.ops {
  display: flex;
  grid-column: 1 / -1;
  gap: 8px;
  padding-top: 12px;
  border-top: 1px solid #30383a;
}

.ops .primary {
  flex: 1;
}

.ops .plain {
  min-width: 78px;
}

.spinner {
  width: 12px;
  height: 12px;
  border: 2px solid currentColor;
  border-top-color: transparent;
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
}

.spinning {
  animation: spin 0.8s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

.toc-page {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.toc-head {
  display: flex;
  align-items: center;
  gap: 13px;
  padding: 14px;
  border: 1px solid #303a3a;
  border-radius: 11px;
  background: linear-gradient(135deg, #24312c, #1e2428);
}

.toc-head strong {
  color: #e7eeea;
  font-size: 13px;
}

.toc-head .crumb {
  flex-shrink: 0;
}

.toc {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 8px 12px;
  margin: 0;
  padding: 0;
  list-style: none;
}

.toc li {
  min-width: 0;
}

.chapter-row {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  min-height: 46px;
  padding: 8px 11px;
  border: 1px solid var(--app-line);
  border-radius: 8px;
  background: #1e2329;
  color: #cbd2cf;
  font: inherit;
  font-size: 12px;
  text-align: left;
  cursor: pointer;
  transition: border-color 140ms ease, background 140ms ease;
}

.chapter-row:hover {
  border-color: #536c60;
  background: #25322c;
}

.toc .no {
  display: grid;
  place-items: center;
  flex: 0 0 auto;
  min-width: 27px;
  padding: 3px;
  border: 1px solid #394440;
  border-radius: 6px;
  background: #272f30;
  color: #a3c7b3;
  font-size: 10px;
  font-variant-numeric: tabular-nums;
}

.toc .t {
  overflow: hidden;
  min-width: 0;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.chapter-arrow {
  margin-left: auto;
  color: #7ba68d;
}

.empty {
  display: flex;
  grid-column: 1 / -1;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 12px;
  min-height: 280px;
  padding: 30px;
  border: 1px dashed #3b4941;
  border-radius: 13px;
  background: radial-gradient(ellipse at 50% 30%, rgba(111, 170, 140, 0.06), transparent 65%);
  text-align: center;
}

.empty-mark {
  display: grid;
  place-items: center;
  width: 47px;
  height: 52px;
  border: 1px solid #465b4f;
  border-radius: 10px;
  background: linear-gradient(145deg, #2b3b32, #232b2b);
  color: #b4e2c9;
  font-family: "Songti SC", "STSong", serif;
  font-size: 21px;
}

.empty h2 {
  margin: 0;
  color: #e1e8e4;
  font-size: 17px;
  font-weight: 600;
}

.empty p {
  max-width: 440px;
  margin: 0;
  color: #98a59e;
  font-size: 12px;
  line-height: 1.6;
}

.empty-action {
  margin-top: 4px;
}

.statusbar {
  display: flex;
  flex: 0 0 32px;
  align-items: center;
  gap: 8px;
  min-width: 0;
  padding: 0 23px;
  border-top: 1px solid var(--app-line);
  background: #191e21;
}

.statusbar::before {
  flex: 0 0 6px;
  height: 6px;
  border-radius: 50%;
  background: #9bbbaa;
  content: "";
}

.status {
  overflow: hidden;
  color: #a5b4ac;
  font-size: 11px;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.status.busy {
  color: #d8b46a;
}

@media (min-width: 1400px) {
  .shelf-page {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }
}

@media (max-width: 900px) {
  .rail {
    flex-basis: 70px;
    align-items: center;
    padding-right: 8px;
    padding-left: 8px;
  }

  .brand {
    padding-right: 0;
    padding-left: 0;
  }

  .name,
  .nav-item > span:not(.ico):not(.badge) {
    display: none;
  }

  .nav-item {
    justify-content: center;
    padding: 0;
  }

  .badge {
    position: absolute;
    right: 0;
    bottom: 1px;
    min-width: 16px;
    padding: 0 3px;
    font-size: 8px;
  }

  .rail-foot {
    padding-right: 0;
    padding-left: 0;
  }

  .ver {
    font-size: 9px;
  }
}

@media (max-width: 680px) {
  .content {
    padding: 16px;
  }

  .shelf-page,
  .toc {
    grid-template-columns: 1fr;
  }

  .topbar {
    flex-wrap: wrap;
    gap: 9px;
    min-height: 68px;
    padding: 14px;
  }

  .topbar h1 {
    font-size: 17px;
  }

  .top-action {
    min-width: 0;
    min-height: 33px;
    padding: 0 9px;
    font-size: 11px;
  }

  .toc-head {
    flex-wrap: wrap;
  }
}

@media (prefers-reduced-motion: reduce) {
  .nav-item,
  .top-action,
  .ops button,
  .book,
  .chapter-row,
  .empty-action {
    transition: none;
  }

  .spinner,
  .spinning {
    animation: none;
  }
}
</style>
