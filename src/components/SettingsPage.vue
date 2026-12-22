<script setup>
import { computed, nextTick, reactive, ref, watch } from "vue";
import { hasModifier, isSingleKeySpec, keyFromEvent, normalizeSpec, specFromEvent } from "../keys";
import { newThemeId, normalizeTheme, themePatch, THEME_DEFAULTS } from "../theme";

const props = defineProps({
  config: { type: Object, required: true },
  // 用回调 prop 而不是事件：保存结果（成功与否、失败原因）要能带回来，
  // `emit()` 拿不到父组件的返回值。
  onSave: { type: Function, required: true },
});

const emit = defineEmits(["dirty", "saving", "error"]);

// 与 Rust 侧 Config::default() 同一套默认值：回退到默认时不能回退成另一套
const DEFAULTS = {
  baseUrl: "http://127.0.0.1:1122",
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
  closeOnBlur: false,
};

/** 正文字重：下拉比手填稳 —— 字重不是任意数都有效，写成 350 有的字体压根不认 */
const FONT_WEIGHTS = [
  { value: "300", label: "细体 300" },
  { value: "normal", label: "常规 400" },
  { value: "500", label: "中等 500" },
  { value: "600", label: "半粗 600" },
  { value: "bold", label: "加粗 700" },
  { value: "800", label: "特粗 800" },
];

/** 阅读窗口那三个快捷键，照这个顺序录 */
const KEY_SLOTS = [
  { name: "keyHide", label: "隐藏窗口" },
  { name: "keyNext", label: "下一页" },
  { name: "keyPrev", label: "上一页" },
];

const form = reactive({ ...DEFAULTS });
/**
 * 主题列表与当前主题。不复用 `form.readBg` 那一堆：表单里那份是正在编辑的
 * 「草稿」，主题列表是「存着的几套」—— 读者点一下别的圆圈就该整份换过来，
 * 两者混在一起会让「改了一半再切主题」变得说不清。
 */
const themes = ref([]);
const activeId = ref("");
const capturing = ref("");
let captureHeldKey = "";
const hotkeyError = ref("");
const saving = ref(false);
const savedDraft = ref("");
let automaticFields = null;
/** 正要删的那一套主题的 id：非空时确认框亮着 */
const pendingRemoveId = ref("");

/** 正在编辑的那一套；id 指不到人时退回第一套（后端也是这么兜的） */
const activeTheme = computed(
  () => themes.value.find((t) => t.id === activeId.value) ?? themes.value[0],
);

/** 主题里的圆圈：背景是这套主题的底色，圈里那个「字」用的是这套的字 */
function swatchStyle(theme) {
  return {
    background: theme.bg,
    color: theme.fg,
    fontFamily: theme.fontFamily,
    fontWeight: theme.fontWeight,
  };
}

/** 改了主题里的一项：写回草稿，并让顶栏那颗「保存」亮起来 */
function draftSnapshot() {
  return JSON.stringify({ form, themes: themes.value, activeId: activeId.value });
}

function touch() {
  hotkeyError.value = "";
  emit("dirty", draftSnapshot() !== savedDraft.value);
}

function updateTheme(key, value) {
  if (!activeTheme.value) return;
  activeTheme.value[key] = value;
  touch();
}

function selectTheme(id) {
  if (id === activeId.value) return;
  activeId.value = id;
  touch();
}

function nextThemeName() {
  const used = new Set(themes.value.map((theme) => theme.name.trim()));
  let index = 1;
  while (used.has(`主题 ${index}`)) index += 1;
  return `主题 ${index}`;
}

/**
 * 新增：照当前这套复制一份，改名、换新 id。
 * 复制而不是从零开始 —— 读者多半是想「在这套基础上再改一点」。
 */
function addTheme() {
  const base = activeTheme.value ?? THEME_DEFAULTS;
  const name = nextThemeName();
  const theme = normalizeTheme(
    { ...base, id: newThemeId(), name },
    name,
  );
  themes.value.push(theme);
  activeId.value = theme.id;
  touch();
}

/**
 * 点「删除这个主题」：只是摆出确认框，真正的删在 `confirmRemoveTheme`。
 *
 * 删主题是「点错就没有了」的动作，直接删太容易手滑，先问一句。
 * 只剩一套时连问都不问 —— 本来就删不了。
 */
function askRemoveTheme() {
  if (!activeTheme.value) return;
  if (themes.value.length <= 1) {
    hotkeyError.value = "至少留一套字体主题";
    return;
  }
  pendingRemoveId.value = activeTheme.value.id;
}

/** 确认删除：至少留一套。 */
function confirmRemoveTheme() {
  const id = pendingRemoveId.value;
  pendingRemoveId.value = "";
  if (!id) return;
  if (themes.value.length <= 1) {
    hotkeyError.value = "至少留一套字体主题";
    return;
  }
  // 删掉的正好是当前这套时，就近选一套（删的是最后一个就往前一个），
  // 不能让「选中项」空着 —— 阅读窗口要照它排
  const at = themes.value.findIndex((t) => t.id === id);
  if (at < 0) return;
  themes.value.splice(at, 1);
  if (activeId.value === id) {
    activeId.value = themes.value[Math.min(at, themes.value.length - 1)].id;
  }
  hotkeyError.value = "";
  touch();
}

/** 要删的那一套（确认框里显示它的名字）；空串表示没在确认 */
const pendingRemoveName = computed(
  () => themes.value.find((t) => t.id === pendingRemoveId.value)?.name ?? "",
);

watch(
  () => props.config,
  (c) => {
    // 自动保存只更新对应设置，不能用返回的配置覆盖其他尚未保存的草稿。
    if (!c || automaticFields) return;
    form.baseUrl = c.baseUrl ?? DEFAULTS.baseUrl;
    form.keyHide = c.keyHide || DEFAULTS.keyHide;
    form.keyNext = c.keyNext || DEFAULTS.keyNext;
    form.keyPrev = c.keyPrev || DEFAULTS.keyPrev;
    form.hotkey = c.hotkey || DEFAULTS.hotkey;
    // 后端可能还没有这一项（旧配置），没有就按默认关掉
    form.closeOnBlur = c.closeOnBlur === true;

    const list = Array.isArray(c.themes) && c.themes.length ? c.themes : [];
    themes.value = list.map((t, i) => normalizeTheme(t, i === 0 ? "默认主题" : `主题 ${i + 1}`));
    if (!themes.value.length) themes.value.push(normalizeTheme({ id: "default" }));
    const wanted = themes.value.some((t) => t.id === c.readThemeId);
    activeId.value = wanted ? c.readThemeId : themes.value[0].id;
    savedDraft.value = draftSnapshot();
    emit("dirty", false);
  },
  { immediate: true, deep: true },
);

watch(draftSnapshot, touch, { flush: "sync" });

/** 点一下进入录制：阅读键只记第一个按键，全局快捷键继续等组合键。 */
function startCapture(name) {
  if (saving.value && name) return;
  capturing.value = name;
  captureHeldKey = "";
  hotkeyError.value = "";
}

function captureKey(event, name) {
  if (capturing.value !== name) {
    // 录完后仍按住 Enter / 空格时，别让按钮默认点击把录制重新打开。
    if (captureHeldKey === (event.code || event.key)) event.preventDefault();
    return;
  }
  event.preventDefault();
  if (event.repeat || saving.value) return;
  const spec = name === "hotkey" ? specFromEvent(event) : keyFromEvent(event);
  if (!spec) return; // 全局快捷键只按了修饰键，继续等
  form[name] = spec;
  capturing.value = "";
  captureHeldKey = event.code || event.key;
  touch();
  return saveAutomatically(name);
}

function releaseCaptureKey(event) {
  if (captureHeldKey !== (event.code || event.key)) return;
  // 空格的默认点击在 keyup，keydown 结束录制还不够。
  event.preventDefault();
  captureHeldKey = "";
}

function validateHotkey() {
  // 全局快捷键至少要有一个修饰键，否则会把整个键盘都吃掉。
  if (!hasModifier(form.hotkey)) {
    return "全局快捷键需要至少一个修饰键（如 Ctrl / Alt）";
  }
  return "";
}

function validateReadingKeys() {
  // 修饰键本身也能当阅读键，但不能保存成多个键的组合。
  for (const slot of KEY_SLOTS) {
    if (!isSingleKeySpec(form[slot.name])) {
      return `阅读快捷键「${slot.label}」只能设置一个按键，请重新录制`;
    }
  }
  // 三个键不能重：先统一写法，Escape / Esc、a / A 都算同一个键。
  const picked = KEY_SLOTS.map((s) => normalizeSpec(form[s.name]));
  if (new Set(picked).size !== picked.length) {
    return "阅读快捷键三个不能设成同一个键";
  }
  return "";
}

async function saveAutomatically(name) {
  if (saving.value) return "";
  const error = name === "closeOnBlur" ? ""
    : name === "hotkey" ? validateHotkey() : validateReadingKeys();
  if (error) {
    hotkeyError.value = error;
    emit("error", error);
    return error;
  }
  const next = name === "closeOnBlur" ? { closeOnBlur: form.closeOnBlur === true }
    : name === "hotkey" ? { hotkey: normalizeSpec(form.hotkey) }
    : Object.fromEntries(KEY_SLOTS.map(({ name }) => [name, normalizeSpec(form[name])]));
  const message = await persist(next, true);
  if (message) emit("error", message);
  return message;
}

async function save() {
  if (saving.value) return "";
  hotkeyError.value = validateHotkey() || validateReadingKeys();
  if (hotkeyError.value) return hotkeyError.value;
  if (!themes.value.length) {
    hotkeyError.value = "至少留一套字体主题";
    return hotkeyError.value;
  }
  // 名字不能空也不能重：圆圈底下就那一行字，两套同名读者分不出点的是哪套
  const names = themes.value.map((t) => t.name.trim());
  if (names.some((n) => !n)) {
    hotkeyError.value = "字体主题要有名字";
    return hotkeyError.value;
  }
  if (new Set(names).size !== names.length) {
    hotkeyError.value = "字体主题不要重名";
    return hotkeyError.value;
  }
  if (!form.baseUrl.trim()) {
    hotkeyError.value = "请填写书源服务地址";
    return hotkeyError.value;
  }
  try {
    const address = new URL(form.baseUrl.trim());
    if (!["http:", "https:"].includes(address.protocol) || !address.hostname) throw new Error();
  } catch {
    hotkeyError.value = "服务地址须以 http:// 或 https:// 开头，如 http://127.0.0.1:1122";
    return hotkeyError.value;
  }
  // 每一套都要查，不只当前这套：存下去的是整份主题列表
  for (const theme of themes.value) {
    const name = theme.name.trim();
    if (!Number.isInteger(Number(theme.fontSize)) || theme.fontSize < 8 || theme.fontSize > 72) {
      hotkeyError.value = `主题「${name}」的字号需在 8 至 72 之间`;
      return hotkeyError.value;
    }
    if (!Number.isFinite(Number(theme.lineHeight)) || theme.lineHeight < 1 || theme.lineHeight > 3) {
      hotkeyError.value = `主题「${name}」的行高需在 1 至 3 之间`;
      return hotkeyError.value;
    }
    if (
      !/^#([0-9a-f]{3}|[0-9a-f]{6})$/i.test(theme.bg.trim()) ||
      !/^#([0-9a-f]{3}|[0-9a-f]{6})$/i.test(theme.fg.trim())
    ) {
      hotkeyError.value = `主题「${name}」的颜色要写成十六进制，如 #181818`;
      return hotkeyError.value;
    }
  }
  // 存下去的是整理过的那份：名字去了空白、缺项按默认补齐
  const savedThemes = themes.value.map((t) =>
    normalizeTheme({ ...t, name: t.name.trim() }),
  );
  return persist({
      baseUrl: form.baseUrl.trim(),
      themes: savedThemes,
      readThemeId: savedThemes.some((t) => t.id === activeId.value)
        ? activeId.value
        : savedThemes[0].id,
      // 正在用的那一套照旧摊到那几个字段上：阅读窗口从配置里读的就是它们，
      // 主题是给设置页看的组织方式
      ...themePatch(
        savedThemes.find((t) => t.id === activeId.value) ?? savedThemes[0],
      ),
      // 存之前统一写法：`Escape` -> `Esc`、字母转大写，落盘的串是规范的那一种
      keyHide: normalizeSpec(form.keyHide) || DEFAULTS.keyHide,
      keyNext: normalizeSpec(form.keyNext) || DEFAULTS.keyNext,
      keyPrev: normalizeSpec(form.keyPrev) || DEFAULTS.keyPrev,
      hotkey: normalizeSpec(form.hotkey) || DEFAULTS.hotkey,
      closeOnBlur: form.closeOnBlur === true,
  });
}

async function persist(next, automatic = false) {
  automaticFields = automatic ? Object.keys(next) : null;
  saving.value = true;
  emit("saving", true);
  try {
    const message = await props.onSave(next);
    // 等父组件回传配置的 watcher 执行完，再结束自动保存状态。
    await nextTick();
    hotkeyError.value = message ? String(message) : "";
    if (!message) {
      if (automatic) {
        const saved = JSON.parse(savedDraft.value);
        for (const field of automaticFields) {
          form[field] = next[field];
          saved.form[field] = next[field];
        }
        savedDraft.value = JSON.stringify(saved);
      } else {
        savedDraft.value = draftSnapshot();
      }
      emit("dirty", draftSnapshot() !== savedDraft.value);
    }
    return message ? String(message) : "";
  } catch (e) {
    hotkeyError.value = String(e);
    return String(e);
  } finally {
    automaticFields = null;
    saving.value = false;
    emit("saving", false);
  }
}

/**
 * 顶栏那颗「保存」按的就是这里。
 *
 * 走同一套校验与同一个 `onSave`，返回值交给主窗口的通知层（成功是空串）——
 * 保存这件事只留一条路，顶栏与页内那颗按钮不会给出不一样的结论。
 */
defineExpose({ submit: save });
</script>

<template>
  <div
    class="settings"
    :aria-busy="saving"
    @keydown.esc="pendingRemoveId && (pendingRemoveId = '')"
  >
    <div class="settings-intro">
      <div>
        <span class="eyebrow">READER PREFERENCES</span>
        <h2>阅读偏好</h2>
        <p>调整阅读外观、快捷操作与服务连接。</p>
      </div>
      <div class="current-theme">
        <span class="live-dot" aria-hidden="true" />
        <span>当前主题</span>
        <strong>{{ activeTheme?.name || "默认主题" }}</strong>
      </div>
    </div>

    <section class="panel theme-panel">
      <div class="section-heading">
        <div class="section-icon" aria-hidden="true">Aa</div>
        <div class="section-title">
          <h3>阅读主题</h3>
          <p>选择一套样式，再按自己的习惯细调。</p>
        </div>
        <span class="theme-count">{{ themes.length }} 套主题</span>
      </div>

      <div class="themes">
        <button
          v-for="theme in themes"
          :key="theme.id"
          :class="['theme-tile', { on: theme.id === activeId }]"
          type="button"
          :aria-pressed="theme.id === activeId"
          :title="theme.name"
          @click="selectTheme(theme.id)"
        >
          <span class="tile-swatch" :style="swatchStyle(theme)">Aa</span>
          <span class="tile-copy">
            <strong>{{ theme.name }}</strong>
            <small>{{ theme.fontSize }} px · {{ theme.fontFamily }}</small>
          </span>
          <span v-if="theme.id === activeId" class="selected-mark" aria-hidden="true">✓</span>
        </button>
        <button class="theme-tile add-theme" type="button" title="新增主题" @click="addTheme">
          <span class="add-mark" aria-hidden="true">＋</span>
          <span class="tile-copy">
            <strong>新增主题</strong>
            <small>复制当前样式</small>
          </span>
        </button>
      </div>

      <template v-if="activeTheme">
        <div class="theme-workbench">
          <div class="preview-card" :style="{ background: activeTheme.bg, color: activeTheme.fg }">
            <div class="preview-head">
              <span>即时预览</span>
              <span>{{ activeTheme.fontSize }} PX</span>
            </div>
            <p
              class="preview-copy"
              :style="{
                fontFamily: activeTheme.fontFamily,
                fontWeight: activeTheme.fontWeight,
                fontSize: `${activeTheme.fontSize}px`,
                lineHeight: activeTheme.lineHeight,
              }"
            >
              这段字就是阅读页面的样子。
            </p>
            <span class="preview-caption">Aa · 中文排版示例</span>
          </div>

          <div class="theme-form">
            <div class="editor-top">
              <label class="field name-field">
                <span>主题名称</span>
                <input
                  :value="activeTheme.name"
                  type="text"
                  spellcheck="false"
                  @input="updateTheme('name', $event.target.value)"
                />
              </label>
              <button
                class="delete-theme"
                type="button"
                :disabled="themes.length <= 1"
                @click="askRemoveTheme"
              >
                删除主题
              </button>
            </div>
            <div class="control-grid">
              <label class="field">
                <span>背景色</span>
                <input
                  :value="activeTheme.bg"
                  type="text"
                  spellcheck="false"
                  @input="updateTheme('bg', $event.target.value)"
                />
              </label>
              <label class="field">
                <span>字体色</span>
                <input
                  :value="activeTheme.fg"
                  type="text"
                  spellcheck="false"
                  @input="updateTheme('fg', $event.target.value)"
                />
              </label>
              <label class="field">
                <span>字号</span>
                <input
                  :value="activeTheme.fontSize"
                  type="number"
                  min="8"
                  max="72"
                  step="1"
                  @input="updateTheme('fontSize', Number($event.target.value))"
                />
              </label>
              <label class="field">
                <span>行高倍数</span>
                <input
                  :value="activeTheme.lineHeight"
                  type="number"
                  step="0.1"
                  min="1"
                  max="3"
                  @input="updateTheme('lineHeight', Number($event.target.value))"
                />
              </label>
              <label class="field font-field">
                <span>字体</span>
                <input
                  :value="activeTheme.fontFamily"
                  type="text"
                  spellcheck="false"
                  placeholder="system-ui、Microsoft YaHei、serif…"
                  @input="updateTheme('fontFamily', $event.target.value)"
                />
              </label>
              <label class="field">
                <span>字重</span>
                <select
                  :value="activeTheme.fontWeight"
                  @change="updateTheme('fontWeight', $event.target.value)"
                >
                  <option v-for="w in FONT_WEIGHTS" :key="w.value" :value="w.value">
                    {{ w.label }}
                  </option>
                </select>
              </label>
            </div>
          </div>
        </div>
      </template>
    </section>

    <div class="settings-grid">
      <section class="panel compact-panel">
        <div class="section-heading">
          <div class="section-icon" aria-hidden="true">⌁</div>
          <div class="section-title">
            <h3>服务连接</h3>
            <p>填写书源服务的地址。</p>
          </div>
        </div>
        <label class="field">
          <span>服务地址 <code>baseUrl</code></span>
          <input
            v-model="form.baseUrl"
            type="text"
            spellcheck="false"
            placeholder="http://127.0.0.1:1122"
          />
        </label>
      </section>

      <section class="panel compact-panel">
        <div class="section-heading">
          <div class="section-icon" aria-hidden="true">⌨</div>
          <div class="section-title">
            <h3>阅读快捷键</h3>
            <p>单键控制阅读窗口，录制完成后自动保存。</p>
          </div>
        </div>
        <div class="shortcut-list">
          <div v-for="slot in KEY_SLOTS" :key="slot.name" class="field">
            <span>{{ slot.label }}</span>
            <button
              :class="['capture', { on: capturing === slot.name }]"
              type="button"
              :aria-pressed="capturing === slot.name"
              :disabled="saving"
              @click="startCapture(slot.name)"
              @keydown="captureKey($event, slot.name)"
              @keyup="releaseCaptureKey"
              @blur="capturing = ''; captureHeldKey = ''"
            >
              <span>{{ capturing === slot.name ? "请按下按键…" : form[slot.name] || "点击这里，再按下按键" }}</span>
              <kbd aria-hidden="true" />
            </button>
          </div>
        </div>
        <p class="help-copy">
          阅读窗口只认这三个键，其余按键（含鼠标滚轮和右键）一律屏蔽。
          每项只录制一个按键，支持 Ctrl、Shift、Alt、Meta 等控制键，按下后立即结束录制。
          如果选择了全局快捷键使用的控制键，按组合键时也会先触发这里的动作。
        </p>
      </section>

      <section class="panel compact-panel">
        <div class="section-heading">
          <div class="section-icon" aria-hidden="true">⌘</div>
          <div class="section-title">
            <h3>全局快捷键</h3>
            <p>从其他窗口呼出或收起阅读页，录制完成后自动保存。</p>
          </div>
        </div>
        <label class="field">
          <span>呼出 / 收起阅读窗口（自动保存并生效）</span>
          <button
            :class="['capture global-capture', { on: capturing === 'hotkey' }]"
            type="button"
            :aria-pressed="capturing === 'hotkey'"
            :disabled="saving"
            @click="startCapture('hotkey')"
            @keydown="captureKey($event, 'hotkey')"
            @keyup="releaseCaptureKey"
            @blur="capturing = ''; captureHeldKey = ''"
          >
            <span>{{ capturing === "hotkey" ? "请按下组合键…" : form.hotkey || "点击这里，再按下组合键" }}</span>
            <kbd aria-hidden="true" />
          </button>
        </label>
        <div class="active-shortcut">
          <span class="live-dot" aria-hidden="true" />
          <span>当前生效</span>
          <kbd>{{ config.hotkey }}</kbd>
        </div>
      </section>

      <section class="panel compact-panel behavior-panel">
        <div class="section-heading">
          <div class="section-icon" aria-hidden="true">◉</div>
          <div class="section-title">
            <h3>窗口行为</h3>
            <p>决定窗口何时自动收起，切换后自动保存。</p>
          </div>
        </div>
        <label class="toggle-row">
          <span class="toggle-copy">
            <strong>失去焦点后自动收起</strong>
            <small>点到其他窗口时隐藏阅读窗口</small>
          </span>
          <input
            v-model="form.closeOnBlur"
            type="checkbox"
            :disabled="saving"
            @change="saveAutomatically('closeOnBlur')"
          />
          <span class="toggle-switch" aria-hidden="true" />
        </label>
        <p class="help-copy">
          默认关闭：开着它时点一下别处窗口就没了。不选的话只按
          <code>Esc</code>（或你设的隐藏键）/ 右上角 ✕ / 同一个全局快捷键收起。
          拖拽、拉伸窗口不会触发关闭 —— 焦点回来或松手之后才算真的切走。
        </p>
      </section>
    </div>

    <p v-if="hotkeyError" class="error" role="alert">{{ hotkeyError }}</p>

    <div v-if="capturing" class="capture-actions">
      <span>录制中，按下对应按键即可完成</span>
      <button class="cancel-capture" type="button" @click="startCapture('')">取消录制</button>
    </div>

    <div v-if="pendingRemoveId" class="mask" @click.self="pendingRemoveId = ''">
      <div
        class="dialog"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="remove-theme-title"
        aria-describedby="remove-theme-description"
      >
        <div class="dialog-mark" aria-hidden="true">!</div>
        <h3 id="remove-theme-title">删除字体主题</h3>
        <p id="remove-theme-description">
          确定删除「{{ pendingRemoveName }}」吗？删掉之后就不在列表里了。
          这一套的样式设置会跟着没，且不能撤销。
        </p>
        <div class="dialog-actions">
          <button class="cancel-capture" type="button" @click="pendingRemoveId = ''">取消</button>
          <button class="confirm-delete" type="button" @click="confirmRemoveTheme">删除主题</button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.settings {
  --accent: #9be5ca;
  --accent-strong: #c2f3df;
  --surface: #1c2026;
  --surface-raised: #22272e;
  --line: #303740;
  --muted: #858d98;
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 22px 24px 28px;
  display: flex;
  flex-direction: column;
  gap: 16px;
  align-items: stretch;
  background:
    radial-gradient(ellipse at 92% 0%, rgba(94, 147, 126, 0.08), transparent 32%),
    #17191e;
  color: #e4e7e9;
}

.settings-intro {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 20px;
  padding: 0 2px 2px;
}

.eyebrow {
  color: var(--accent);
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.16em;
}

.settings-intro h2 {
  margin: 5px 0 3px;
  color: #f1f2f1;
  font-size: 23px;
  font-weight: 600;
  letter-spacing: -0.035em;
}

.settings-intro p {
  margin: 0;
  color: var(--muted);
  font-size: 12px;
}

.current-theme {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 34px;
  padding: 0 11px;
  border: 1px solid #303b39;
  border-radius: 999px;
  background: rgba(32, 43, 41, 0.62);
  color: #9aa6a3;
  font-size: 11px;
  white-space: nowrap;
}

.current-theme strong {
  color: #d8eee5;
  font-size: 11px;
  font-weight: 600;
}

.live-dot {
  width: 7px;
  height: 7px;
  flex: 0 0 auto;
  border-radius: 50%;
  background: var(--accent);
  box-shadow: 0 0 10px rgba(155, 229, 202, 0.45);
}

.panel {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-width: 0;
  padding: 18px;
  border: 1px solid var(--line);
  border-radius: 13px;
  background: linear-gradient(145deg, rgba(31, 35, 42, 0.98), rgba(27, 30, 36, 0.98));
  box-shadow: 0 8px 20px rgba(0, 0, 0, 0.12);
}

.section-heading {
  display: flex;
  align-items: center;
  gap: 11px;
  min-width: 0;
}

.section-icon {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  flex: 0 0 36px;
  border: 1px solid #34433f;
  border-radius: 10px;
  background: #222e2c;
  color: var(--accent);
  font-size: 13px;
  font-weight: 650;
}

.section-title {
  min-width: 0;
}

.section-title h3 {
  margin: 0;
  color: #e8ebea;
  font-size: 14px;
  font-weight: 650;
}

.section-title p {
  margin: 3px 0 0;
  color: var(--muted);
  font-size: 11px;
  line-height: 1.45;
}

.theme-count {
  margin-left: auto;
  padding: 5px 9px;
  border: 1px solid #343b42;
  border-radius: 999px;
  color: #9aa1a8;
  font-size: 10px;
  white-space: nowrap;
}

.themes {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.theme-tile {
  position: relative;
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 170px;
  max-width: 230px;
  min-height: 60px;
  flex: 1 1 175px;
  padding: 8px 30px 8px 9px;
  border: 1px solid #343a42;
  border-radius: 10px;
  background: #20242a;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: border-color 140ms ease, background 140ms ease, transform 140ms ease;
}

.theme-tile:hover {
  border-color: #53635f;
  background: #252b30;
  transform: translateY(-1px);
}

.theme-tile.on {
  border-color: #668e7e;
  background: linear-gradient(135deg, #26332f, #222a2b);
  box-shadow: inset 0 0 0 1px rgba(155, 229, 202, 0.13);
}

.tile-swatch {
  display: grid;
  place-items: center;
  width: 40px;
  height: 42px;
  flex: 0 0 40px;
  border: 1px solid rgba(255, 255, 255, 0.16);
  border-radius: 7px;
  font-size: 17px;
  line-height: 1;
}

.tile-copy {
  display: flex;
  flex-direction: column;
  min-width: 0;
  gap: 4px;
}

.tile-copy strong {
  overflow: hidden;
  color: #dce0df;
  font-size: 12px;
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tile-copy small {
  overflow: hidden;
  color: #858d92;
  font-size: 10px;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.theme-tile.on .tile-copy strong {
  color: #d5f2e5;
}

.selected-mark {
  position: absolute;
  top: 9px;
  right: 9px;
  display: grid;
  place-items: center;
  width: 16px;
  height: 16px;
  border-radius: 50%;
  background: var(--accent);
  color: #14221e;
  font-size: 10px;
  font-weight: 800;
}

.add-theme {
  border-style: dashed;
  background: rgba(31, 35, 41, 0.55);
}

.add-mark {
  display: grid;
  place-items: center;
  width: 40px;
  height: 42px;
  flex: 0 0 40px;
  border: 1px dashed #515b60;
  border-radius: 7px;
  color: #aab6b1;
  font-size: 20px;
}

.theme-workbench {
  display: grid;
  grid-template-columns: minmax(180px, 0.8fr) minmax(0, 1.7fr);
  gap: 15px;
  padding-top: 15px;
  border-top: 1px solid #2c3239;
}

.preview-card {
  display: flex;
  flex-direction: column;
  min-height: 194px;
  padding: 13px 15px 12px;
  overflow: hidden;
  border: 1px solid rgba(255, 255, 255, 0.1);
  border-radius: 10px;
}

.preview-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding-bottom: 11px;
  border-bottom: 1px solid currentColor;
  opacity: 0.66;
  font-family: inherit;
  font-size: 9px;
  letter-spacing: 0.09em;
  text-transform: uppercase;
}

.preview-copy {
  display: flex;
  align-items: center;
  flex: 1;
  margin: 11px 0 7px;
  overflow: hidden;
  overflow-wrap: anywhere;
}

.preview-caption {
  opacity: 0.56;
  font-size: 9px;
  letter-spacing: 0.04em;
}

.theme-form {
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  gap: 13px;
  min-width: 0;
}

.editor-top {
  display: flex;
  align-items: flex-end;
  gap: 10px;
}

.name-field {
  flex: 1;
  min-width: 0;
}

.delete-theme {
  height: 36px;
  flex: 0 0 auto;
  padding: 0 11px;
  border: 1px solid #493735;
  border-radius: 7px;
  background: #302422;
  color: #db9485;
  font: inherit;
  font-size: 11px;
  cursor: pointer;
}

.delete-theme:hover:not(:disabled) {
  border-color: #795248;
  background: #3a2825;
}

.delete-theme:disabled {
  opacity: 0.42;
  cursor: default;
}

.control-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px;
}

.font-field {
  grid-column: span 1;
}

.settings-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  align-items: start;
  gap: 14px;
}

.compact-panel {
  gap: 14px;
  min-height: 174px;
}

.field {
  display: flex;
  flex-direction: column;
  gap: 7px;
  width: 100%;
  min-width: 0;
  color: #cbd0d0;
  font-size: 11px;
  font-weight: 550;
}

.field code,
.help-copy code {
  padding: 2px 5px;
  border: 1px solid #343b42;
  border-radius: 4px;
  background: #252a30;
  color: #aeb9b5;
  font-family: ui-monospace, "SF Mono", Consolas, monospace;
  font-size: 10px;
  font-weight: 500;
}

.field input,
.field select {
  width: 100%;
  height: 36px;
  min-width: 0;
  padding: 0 10px;
  border: 1px solid #3b4249;
  border-radius: 7px;
  outline: none;
  background: #191d22;
  color: #e0e4e2;
  font: inherit;
  font-size: 12px;
  font-weight: 450;
  transition: border-color 120ms ease, box-shadow 120ms ease, background 120ms ease;
}

.field select {
  cursor: pointer;
}

.field input::placeholder {
  color: #646d74;
}

.field input:focus,
.field select:focus {
  border-color: #6d9b87;
  background: #1c2325;
  box-shadow: 0 0 0 3px rgba(117, 176, 151, 0.12);
}

.shortcut-list {
  display: flex;
  flex-direction: column;
  gap: 7px;
}

.shortcut-list .field {
  display: flex;
  flex-direction: row;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  min-height: 35px;
}

.capture {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  width: min(190px, 58%);
  min-width: 120px;
  height: 35px;
  padding: 0 8px 0 11px;
  border: 1px solid #394149;
  border-radius: 7px;
  background: #1a1e23;
  color: #d5dad8;
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: border-color 120ms ease, background 120ms ease;
}

.capture > span {
  overflow: hidden;
  font-family: ui-monospace, "SF Mono", Consolas, monospace;
  font-size: 11px;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.capture kbd,
.active-shortcut kbd {
  display: grid;
  place-items: center;
  min-width: 26px;
  height: 22px;
  padding: 0 5px;
  border: 1px solid #3d484a;
  border-radius: 5px;
  background: #242b2c;
  color: #96b5a7;
  font-family: inherit;
  font-size: 0;
  font-weight: 650;
  line-height: 1;
}

.capture kbd::after {
  content: "改";
  font-size: 9px;
}

.capture.on kbd::after {
  content: "●";
}

.capture:hover {
  border-color: #586c65;
  background: #202629;
}

.capture.on {
  border-color: #78ae95;
  background: #202d29;
  color: var(--accent-strong);
  box-shadow: 0 0 0 3px rgba(117, 176, 151, 0.1);
}

.capture.on kbd {
  border-color: transparent;
  background: transparent;
  color: var(--accent);
}

.global-capture {
  width: 100%;
  max-width: none;
}

.active-shortcut {
  display: flex;
  align-items: center;
  gap: 8px;
  color: #858e90;
  font-size: 10px;
}

.active-shortcut kbd {
  min-width: 0;
  height: 23px;
  margin-left: auto;
  padding: 0 8px;
  color: #b4d5c5;
  font-size: 10px;
}

.help-copy {
  margin: 0;
  color: #7f888d;
  font-size: 10px;
  line-height: 1.65;
}

.help-copy code {
  padding: 1px 4px;
  font-size: 9px;
}

.toggle-row {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 14px;
  min-height: 45px;
  cursor: pointer;
}

.toggle-copy {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.toggle-copy strong {
  color: #d4d9d7;
  font-size: 12px;
  font-weight: 550;
}

.toggle-copy small {
  color: #7f888d;
  font-size: 10px;
}

.toggle-row input {
  position: absolute;
  right: 0;
  z-index: 1;
  width: 42px;
  height: 24px;
  margin: 0;
  opacity: 0;
  cursor: pointer;
}

.toggle-switch {
  position: relative;
  width: 42px;
  height: 24px;
  flex: 0 0 42px;
  border: 1px solid #444b50;
  border-radius: 999px;
  background: #272c31;
  transition: border-color 140ms ease, background 140ms ease;
}

.toggle-switch::after {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 16px;
  height: 16px;
  border-radius: 50%;
  background: #90999c;
  content: "";
  transition: transform 140ms ease, background 140ms ease;
}

.toggle-row input:checked + .toggle-switch {
  border-color: #6a9b83;
  background: #315344;
}

.toggle-row input:checked + .toggle-switch::after {
  transform: translateX(18px);
  background: #c2f3df;
}

.toggle-row input:focus-visible + .toggle-switch {
  outline: 2px solid #9be5ca;
  outline-offset: 3px;
}

.capture-actions {
  position: sticky;
  bottom: 0;
  z-index: 2;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-top: -4px;
  padding: 10px 12px;
  border: 1px solid #3d5d4f;
  border-radius: 9px;
  background: rgba(31, 48, 41, 0.96);
  color: #add2c0;
  box-shadow: 0 7px 20px rgba(0, 0, 0, 0.28);
  font-size: 11px;
  backdrop-filter: blur(10px);
}

.cancel-capture {
  height: 29px;
  padding: 0 10px;
  border: 1px solid #48534e;
  border-radius: 6px;
  background: #28332f;
  color: #d1ded8;
  font: inherit;
  font-size: 10px;
  cursor: pointer;
}

.cancel-capture:hover {
  background: #33443c;
}

.error {
  margin: 0;
  padding: 10px 12px;
  border: 1px solid #6a3d3b;
  border-radius: 8px;
  background: #352321;
  color: #efa093;
  font-size: 11px;
  line-height: 1.5;
}

.mask {
  position: fixed;
  inset: 0;
  z-index: 10;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  background: rgba(5, 8, 9, 0.72);
  backdrop-filter: blur(8px);
}

.dialog {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 11px;
  width: min(350px, 100%);
  padding: 22px;
  border: 1px solid #41484d;
  border-radius: 14px;
  background: #20242a;
  box-shadow: 0 24px 64px rgba(0, 0, 0, 0.55);
}

.dialog-mark {
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
  border: 1px solid #63433b;
  border-radius: 9px;
  background: #362724;
  color: #efa093;
  font-size: 15px;
  font-weight: 700;
}

.dialog h3 {
  margin: 1px 0 0;
  color: #e9edeb;
  font-size: 15px;
}

.dialog p {
  margin: 0;
  color: #9ca5a6;
  font-size: 11px;
  line-height: 1.7;
}

.dialog-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  width: 100%;
  margin-top: 5px;
}

.confirm-delete {
  height: 30px;
  padding: 0 12px;
  border: 1px solid #89534a;
  border-radius: 6px;
  background: #633a34;
  color: #ffe2dc;
  font: inherit;
  font-size: 10px;
  cursor: pointer;
}

@media (max-width: 800px) {
  .settings {
    padding: 18px;
  }

  .theme-workbench {
    grid-template-columns: 1fr;
  }

  .preview-card {
    min-height: 145px;
  }
}

@media (max-width: 620px) {
  .settings-intro {
    align-items: flex-start;
    flex-direction: column;
    gap: 12px;
  }

  .settings-grid {
    grid-template-columns: 1fr;
  }

  .theme-tile {
    max-width: none;
  }
}
</style>
