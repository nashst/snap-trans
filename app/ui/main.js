// SnapTrans 翻译浮窗前端逻辑
// 无打包器方案：tauri.conf.json 开启 withGlobalTauri，只用 window.__TAURI__ 全局对象。
// 职责：渲染后端 "translation" 事件、复制译文（走后端命令，绕开 WebView 剪贴板策略）、关闭浮窗。

const { listen } = window.__TAURI__.event;
const { invoke } = window.__TAURI__.core;
const appWindow = window.__TAURI__.window.getCurrentWindow();

const sourceEl = document.getElementById("source");
const targetEl = document.getElementById("target");
const providerEl = document.getElementById("provider");
const errorEl = document.getElementById("error");
const copyBtn = document.getElementById("copy");

let currentTarget = "";

// 后端 payload: { source, target, provider?: string, error?: string }
listen("translation", (event) => {
  const { source, target, provider, error } = event.payload || {};
  if (typeof source === "string" && source) sourceEl.textContent = source;
  if (typeof target === "string") {
    targetEl.textContent = target;
    currentTarget = target;
  }
  providerEl.textContent = provider ? "来源：" + provider : "";
  const usable = !!currentTarget && currentTarget !== "翻译中…" && !error;
  copyBtn.disabled = !usable;
  if (error) {
    errorEl.textContent = error;
    errorEl.hidden = false;
  } else {
    errorEl.hidden = true;
  }
});

copyBtn.addEventListener("click", async () => {
  if (!currentTarget) return;
  try {
    await invoke("copy_text", { text: currentTarget });
    copyBtn.textContent = "已复制";
    setTimeout(() => (copyBtn.textContent = "复制"), 1200);
  } catch (_) {
    copyBtn.textContent = "复制失败";
    setTimeout(() => (copyBtn.textContent = "复制"), 1200);
  }
});

function hide() {
  appWindow.hide();
}

document.getElementById("close").addEventListener("click", hide);

// Esc 关闭浮窗（浮窗有焦点时）；无焦点时后端键盘钩子也会发收起指令兜底
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") hide();
});
