import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { createRenderer, nextTick, reactive } from "vue";
import { compileScript, parse } from "vue/compiler-sfc";

// 用 Vue 自己的编译器和轻量渲染器跑真实组件，不另加 DOM 测试依赖。
const source = await readFile(new URL("./components/SettingsPage.vue", import.meta.url), "utf8");
const { descriptor } = parse(source);
const compiled = compileScript(descriptor, { id: "settings-keys-test", inlineTemplate: true });
const code = compiled.content
  .replaceAll('from "vue"', `from ${JSON.stringify(import.meta.resolve("vue"))}`)
  .replace('from "../keys"', `from ${JSON.stringify(new URL("./keys.js", import.meta.url).href)}`)
  .replace('from "../theme"', `from ${JSON.stringify(new URL("./theme.js", import.meta.url).href)}`);
const { default: SettingsPage } = await import(`data:text/javascript;base64,${Buffer.from(code).toString("base64")}`);

function node(type, text = "") {
  const el = Object.assign(new EventTarget(), {
    type, text, tagName: type.toUpperCase(), children: [], props: {}, parent: null,
  });
  Object.defineProperty(el, "options", {
    get: () => el.children.filter((child) => child.type === "option"),
  });
  return el;
}

const renderer = createRenderer({
  createElement: (type) => node(type),
  createText: (text) => node("text", text),
  createComment: (text) => node("comment", text),
  setText: (el, text) => { el.text = text; },
  setElementText: (el, text) => { el.text = text; el.children = []; },
  patchProp: (el, key, previous, value) => { el.props[key] = value; },
  parentNode: (el) => el.parent,
  nextSibling: (el) => el.parent?.children[el.parent.children.indexOf(el) + 1] ?? null,
  insert(el, parent, anchor = null) {
    if (el.parent) el.parent.children.splice(el.parent.children.indexOf(el), 1);
    const at = anchor ? parent.children.indexOf(anchor) : parent.children.length;
    parent.children.splice(at, 0, el);
    el.parent = parent;
  },
  remove(el) {
    el.parent.children.splice(el.parent.children.indexOf(el), 1);
    el.parent = null;
  },
});

function find(root, predicate) {
  if (predicate(root)) return root;
  for (const child of root.children) {
    const found = find(child, predicate);
    if (found) return found;
  }
  return null;
}

function textOf(el) {
  return el.text + el.children.filter((child) => child.type !== "comment").map(textOf).join("");
}

function keyEvent(key, code = key, extra = {}) {
  return {
    key, code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false,
    defaultPrevented: false,
    preventDefault() { this.defaultPrevented = true; },
    ...extra,
  };
}

function mountSettings(t, config = {}, onSave = async () => {}) {
  const root = node("root");
  const dirty = [];
  const saved = [];
  const errors = [];
  const saving = [];
  const persisted = reactive({ ...config });
  const app = renderer.createApp(SettingsPage, {
    config: persisted,
    onSave: async (value) => {
      saved.push(value);
      const message = await onSave(value);
      if (!message) Object.assign(persisted, value);
      return message;
    },
    onDirty: (value) => dirty.push(value),
    onError: (value) => errors.push(value),
    onSaving: (value) => saving.push(value),
  });
  const vm = app.mount(root);
  t.after(() => app.unmount());
  return {
    root, vm, dirty, saved, errors, saving, persisted,
    button(label) {
      const field = find(root, (el) => el.props.class === "field" && el.children.some(
        (child) => child.type === "span" && textOf(child) === label,
      ));
      assert.ok(field, `找得到「${label}」设置项`);
      return find(field, (el) => el.type === "button");
    },
  };
}

async function record(button, event) {
  button.props.onClick();
  await nextTick();
  assert.equal(textOf(button).trim(), "请按下按键…");
  await button.props.onKeydown(event);
  await nextTick();
}

test("三个阅读设置按下控制键立即结束并自动保存，后续主键不会覆盖", async (t) => {
  const page = mountSettings(t);
  for (const [label, key, code, expected, flag] of [
    ["隐藏窗口", "Control", "ControlLeft", "Ctrl", "ctrlKey"],
    ["上一页", "Shift", "ShiftRight", "Shift", "shiftKey"],
    ["下一页", "Alt", "AltRight", "Alt", "altKey"],
  ]) {
    const button = page.button(label);
    const event = keyEvent(key, code, { [flag]: true });
    await record(button, event);
    assert.equal(event.defaultPrevented, true);
    assert.equal(textOf(button).trim(), expected);
    assert.equal(find(page.root, (el) => el.type === "button" && textOf(el) === "取消录制"), null);
    button.props.onKeydown(keyEvent("p", "KeyP", { [flag]: true }));
    await nextTick();
    assert.equal(textOf(button).trim(), expected);
    assert.equal(page.dirty.at(-1), false);
    assert.equal(page.saved.at(-1)[{ 隐藏窗口: "keyHide", 上一页: "keyPrev", 下一页: "keyNext" }[label]], expected);
    button.props.onKeyup(keyEvent(key, code));
  }
  assert.equal(page.saved.length, 3);
  assert.deepEqual(page.saved.at(-1), { keyHide: "Ctrl", keyPrev: "Shift", keyNext: "Alt" });
  assert.equal(page.dirty.at(-1), false);
  const reopened = mountSettings(t, page.persisted);
  assert.equal(textOf(reopened.button("隐藏窗口")).trim(), "Ctrl");
  assert.equal(textOf(reopened.button("上一页")).trim(), "Shift");
  assert.equal(textOf(reopened.button("下一页")).trim(), "Alt");
});

test("Esc、Tab、Enter、空格和符号只录一键，长按和松键抑制默认行为", async (t) => {
  const page = mountSettings(t);
  const button = page.button("隐藏窗口");
  for (const [key, code, expected] of [
    ["Escape", "Escape", "Esc"],
    ["Tab", "Tab", "Tab"],
    ["Enter", "Enter", "Enter"],
    [" ", "Space", "Space"],
    ["+", "NumpadAdd", "+"],
    ["Meta", "MetaLeft", "Super"],
    ["AltGraph", "AltRight", "AltGraph"],
  ]) {
    const event = keyEvent(key, code);
    await record(button, event);
    assert.equal(event.defaultPrevented, true);
    assert.equal(textOf(button).trim(), expected);
    const repeat = keyEvent(key, code, { repeat: true });
    button.props.onKeydown(repeat);
    assert.equal(repeat.defaultPrevented, true);
    const release = keyEvent(key, code);
    button.props.onKeyup(release);
    assert.equal(release.defaultPrevented, true);
    await nextTick();
    assert.equal(textOf(button).trim(), expected);
  }
  button.props.onClick();
  button.props.onKeydown(keyEvent("Enter", "Enter", { repeat: true }));
  await nextTick();
  assert.equal(textOf(button).trim(), "请按下按键…");
  button.props.onKeydown(keyEvent("Enter"));
  await nextTick();
  assert.equal(textOf(button).trim(), "Enter");
});

test("全局快捷键等待主键，组合录制完成后自动保存", async (t) => {
  const page = mountSettings(t);
  const button = page.button("呼出 / 收起阅读窗口（自动保存并生效）");
  button.props.onClick();
  button.props.onKeydown(keyEvent("Control", "ControlLeft", { ctrlKey: true }));
  await nextTick();
  assert.equal(textOf(button).trim(), "请按下组合键…");
  assert.equal(page.saved.length, 0);
  await button.props.onKeydown(keyEvent("p", "KeyP", { ctrlKey: true }));
  await nextTick();
  assert.equal(textOf(button).trim(), "Ctrl+P");
  assert.deepEqual(page.saved, [{ hotkey: "Ctrl+P" }]);
  assert.equal(page.dirty.at(-1), false);
  assert.match(textOf(find(page.root, (el) => el.props.class === "active-shortcut")), /Ctrl\+P/);
});

test("新增主题挑选未占用的名称", async (t) => {
  const page = mountSettings(t, {
    themes: [
      { id: "one", name: "主题 1" },
      { id: "three", name: "主题 3" },
    ],
    readThemeId: "three",
  });
  const add = find(page.root, (el) => el.type === "button" && textOf(el).includes("新增主题"));
  assert.ok(add);
  add.props.onClick();
  await nextTick();
  assert.match(textOf(page.root), /主题 2/);
  await page.vm.submit();
  assert.deepEqual(page.saved[0].themes.map((theme) => theme.name), ["主题 1", "主题 3", "主题 2"]);
});

test("保存前检查服务地址和主题数值范围", async (t) => {
  const noAddress = mountSettings(t, { baseUrl: " " });
  await noAddress.vm.submit();
  assert.equal(noAddress.saved.length, 0);
  assert.ok(textOf(noAddress.root).includes("请填写书源服务地址"));

  const invalidSize = mountSettings(t, {
    baseUrl: "http://127.0.0.1:1122",
    themes: [{ id: "wide", name: "大字号", fontSize: 80 }],
    readThemeId: "wide",
  });
  await invalidSize.vm.submit();
  assert.equal(invalidSize.saved.length, 0);
  assert.ok(textOf(invalidSize.root).includes("字号需在 8 至 72 之间"));
});

test("保存规范化后检查重键，旧组合键提示重新录制且不静默改写", async (t) => {
  for (const config of [
    { keyHide: "Escape", keyNext: "Esc" },
    { keyHide: "Control", keyNext: "Ctrl" },
    { keyHide: "Meta", keyNext: "Super" },
    { keyHide: "a", keyNext: "A" },
  ]) {
    const page = mountSettings(t, config);
    await page.vm.submit();
    await nextTick();
    assert.equal(page.saved.length, 0);
    assert.ok(find(page.root, (el) => el.props.class === "error" && textOf(el).includes("不能设成同一个键")));
  }
  const page = mountSettings(t, { keyHide: "Shift+A" });
  await page.vm.submit();
  await nextTick();
  assert.equal(page.saved.length, 0);
  assert.equal(textOf(page.button("隐藏窗口")).trim(), "Shift+A");
  assert.ok(find(page.root, (el) => el.props.class === "error" && textOf(el).includes("请重新录制")));
  await record(page.button("隐藏窗口"), keyEvent("+", "NumpadAdd"));
  await page.vm.submit();
  assert.equal(page.saved[0].keyHide, "+");
});


test("服务地址修改后标记未保存，还原后清除标记", async (t) => {
  const page = mountSettings(t, { baseUrl: "http://127.0.0.1:1122", closeOnBlur: false });
  const address = find(page.root, (el) => el.type === "input" && el.props.placeholder === "http://127.0.0.1:1122");
  assert.ok(address);
  address.value = "http://localhost:8000";
  address.dispatchEvent(new Event("input"));
  await nextTick();
  assert.equal(page.dirty.at(-1), true);
  address.value = "http://127.0.0.1:1122";
  address.dispatchEvent(new Event("input"));
  await nextTick();
  assert.equal(page.dirty.at(-1), false);
  assert.equal(page.saved.length, 0);
});

test("失去焦点后自动收起开关切换后自动保存", async (t) => {
  const page = mountSettings(t, { closeOnBlur: false });
  const toggle = find(page.root, (el) => el.type === "input" && el.props.type === "checkbox");
  assert.ok(toggle);
  for (const enabled of [true, false]) {
    toggle.checked = enabled;
    toggle.dispatchEvent(new Event("change"));
    await toggle.props.onChange();
    assert.deepEqual(page.saved.at(-1), { closeOnBlur: enabled });
    assert.equal(page.persisted.closeOnBlur, enabled);
    assert.equal(page.dirty.at(-1), false);
  }
  assert.equal(page.saved.length, 2);
});

test("自动保存不提交或覆盖服务地址和主题草稿，也不受这些草稿的校验阻挡", async (t) => {
  const page = mountSettings(t, {
    baseUrl: "http://127.0.0.1:1122",
    themes: [{ id: "one", name: "原主题" }],
    readThemeId: "one",
  });
  const address = find(page.root, (el) => el.type === "input" && el.props.placeholder === "http://127.0.0.1:1122");
  address.value = "";
  address.dispatchEvent(new Event("input"));
  const name = find(page.root, (el) => el.props.class === "field name-field").children.find((el) => el.type === "input");
  name.props.onInput({ target: { value: "草稿主题" } });

  await record(page.button("隐藏窗口"), keyEvent("a", "KeyA"));
  const global = page.button("呼出 / 收起阅读窗口（自动保存并生效）");
  global.props.onClick();
  await global.props.onKeydown(keyEvent("p", "KeyP", { ctrlKey: true }));
  const toggle = find(page.root, (el) => el.type === "input" && el.props.type === "checkbox");
  toggle.checked = true;
  toggle.dispatchEvent(new Event("change"));
  await toggle.props.onChange();

  assert.equal(page.saved.length, 3);
  for (const patch of page.saved) {
    assert.equal("baseUrl" in patch, false);
    assert.equal("themes" in patch, false);
  }
  assert.equal(page.persisted.baseUrl, "http://127.0.0.1:1122");
  assert.equal(page.persisted.themes[0].name, "原主题");
  assert.equal(address.value, "");
  assert.equal(name.props.value, "草稿主题");
  assert.equal(page.dirty.at(-1), true);
  assert.equal(await page.vm.submit(), "请填写书源服务地址");

  address.value = "http://127.0.0.1:1122";
  address.dispatchEvent(new Event("input"));
  name.props.onInput({ target: { value: "原主题" } });
  await nextTick();
  assert.equal(page.dirty.at(-1), false);
});

test("自动保存校验快捷键冲突和全局修饰键，错误发给通知层且可修改后重试", async (t) => {
  const page = mountSettings(t);
  await record(page.button("隐藏窗口"), keyEvent("PageDown"));
  assert.equal(page.saved.length, 0);
  assert.match(page.errors.at(-1), /不能设成同一个键/);
  assert.equal(page.dirty.at(-1), true);
  await record(page.button("下一页"), keyEvent("a", "KeyA"));
  assert.deepEqual(page.saved.at(-1), { keyHide: "PgDn", keyNext: "A", keyPrev: "PgUp" });
  assert.equal(page.dirty.at(-1), false);

  const global = page.button("呼出 / 收起阅读窗口（自动保存并生效）");
  global.props.onClick();
  await global.props.onKeydown(keyEvent("p", "KeyP"));
  assert.equal(page.saved.length, 1);
  assert.match(page.errors.at(-1), /至少一个修饰键/);
  global.props.onClick();
  await global.props.onKeydown(keyEvent("p", "KeyP", { ctrlKey: true }));
  assert.equal(page.saved.length, 2);
  assert.equal(page.dirty.at(-1), false);
  assert.equal(find(page.root, (el) => el.props.class === "error"), null);
});

test("自动保存期间禁用重复操作，失败弹出错误并保留未保存状态供重试", async (t) => {
  let finish;
  const page = mountSettings(t, { hotkey: "Alt+PgDn" }, () => new Promise((resolve) => { finish = resolve; }));
  const global = page.button("呼出 / 收起阅读窗口（自动保存并生效）");
  global.props.onClick();
  const pending = global.props.onKeydown(keyEvent("p", "KeyP", { ctrlKey: true }));
  await nextTick();
  assert.equal(global.props.disabled, true);
  assert.equal(page.button("隐藏窗口").props.disabled, true);
  assert.equal(find(page.root, (el) => el.type === "input" && el.props.type === "checkbox").props.disabled, true);
  assert.equal(page.saving.at(-1), true);
  await page.vm.submit();
  assert.equal(page.saved.length, 1);
  finish("快捷键已被占用");
  await pending;
  await nextTick();
  assert.equal(page.errors.at(-1), "快捷键已被占用");
  assert.equal(page.persisted.hotkey, "Alt+PgDn");
  assert.equal(page.dirty.at(-1), true);
  assert.equal(global.props.disabled, false);

  global.props.onClick();
  const retry = global.props.onKeydown(keyEvent("p", "KeyP", { ctrlKey: true }));
  finish("");
  await retry;
  assert.equal(page.persisted.hotkey, "Ctrl+P");
  assert.equal(page.dirty.at(-1), false);
  assert.deepEqual(page.saving, [true, false, true, false]);
});

test("自动保存抛出异常时通知错误并结束保存状态", async (t) => {
  const page = mountSettings(t, { closeOnBlur: false }, async () => { throw new Error("写入失败"); });
  const toggle = find(page.root, (el) => el.type === "input" && el.props.type === "checkbox");
  toggle.checked = true;
  toggle.dispatchEvent(new Event("change"));
  await toggle.props.onChange();
  assert.match(page.errors.at(-1), /写入失败/);
  assert.equal(page.persisted.closeOnBlur, false);
  assert.equal(page.dirty.at(-1), true);
  assert.deepEqual(page.saving, [true, false]);
});

test("服务地址、完整颜色格式和整数字号的错误回传给顶栏", async (t) => {
  for (const [config, expected] of [
    [{ baseUrl: " " }, "请填写书源服务地址"],
    [{ baseUrl: "file:///tmp" }, "http://"],
    [{ themes: [{ id: "bad", name: "坏颜色", bg: "prefix#181818" }] }, "颜色"],
    [{ themes: [{ id: "bad", name: "小数字号", fontSize: 20.5 }] }, "字号"],
  ]) {
    const page = mountSettings(t, config);
    const message = await page.vm.submit();
    assert.equal(page.saved.length, 0);
    assert.ok(message.includes(expected), message);
  }
});

test("快捷键录制在失焦后取消", async (t) => {
  const page = mountSettings(t);
  const button = page.button("隐藏窗口");
  button.props.onClick();
  await nextTick();
  assert.equal(textOf(button).trim(), "请按下按键…");
  button.props.onBlur();
  await nextTick();
  assert.equal(textOf(button).trim(), "Esc");
  assert.equal(find(page.root, (el) => el.type === "button" && textOf(el) === "取消录制"), null);
});
