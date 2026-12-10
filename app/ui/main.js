// SnapTrans 翻译浮窗前端逻辑
// 无打包器方案：tauri.conf.json 开启 withGlobalTauri，只用 window.__TAURI__ 全局对象。
// 职责：渲染后端 "translation" 事件、复制译文（走后端命令，绕开 WebView 剪贴板策略）、关闭浮窗。
// v0.1.1：关闭/拖动一律走后端命令（close_popup / popup_drag），不再用 JS 的 window API ——
// 它的 hide() 在权限/焦点不满足时静默失败，是 v0.1 浮窗关不掉、拖不动的根因。

const { listen } = window.__TAURI__.event;
const { invoke } = window.__TAURI__.core;

const sourceEl = document.getElementById("source");
const targetEl = document.getElementById("target");
const providerEl = document.getElementById("provider");
const errorEl = document.getElementById("error");
const hintEl = document.getElementById("error-hint");
const copyBtn = document.getElementById("copy");

let currentTarget = "";

// 后端 payload: { source, target, provider?: string, error?: string, hint?: string }
listen("translation", (event) => {
  const { source, target, provider, error, hint } = event.payload || {};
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
  if (hint) {
    hintEl.textContent = hint;
    hintEl.hidden = false;
  } else {
    hintEl.hidden = true;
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
  invoke("close_popup").catch(() => {});
}

document.getElementById("close").addEventListener("click", hide);

// 标题区拖动：左键按下且不在按钮上时，让后端 start_dragging 接管本次拖动
document.querySelector(".titlebar").addEventListener("mousedown", (e) => {
  if (e.button !== 0) return;
  if (e.target.closest("button")) return;
  invoke("popup_drag").catch(() => {});
});

// Esc 关闭浮窗（浮窗有焦点时）；无焦点时后端键盘钩子也会发收起指令兜底
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") hide();
});
