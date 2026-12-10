// 鼠标选词操作条：只有一个「译」按钮。
// 点击 → 后端命令 translate_from_actionbar（收条 + 取词 + 翻译 + 弹浮窗）。
// 收起逻辑（点别处 / Esc / 4 秒超时）全在后端钩子处理线程里，本页不做判定。

const { invoke } = window.__TAURI__.core;

document.getElementById("translate-btn").addEventListener("click", () => {
  invoke("translate_from_actionbar").catch(() => {});
});

// 操作条窗口 focusable=false，keydown 基本收不到；保留作补充，真正的 Esc 处理在后端键盘钩子
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") invoke("dismiss_actionbar").catch(() => {});
});
