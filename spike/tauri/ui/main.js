// SnapTrans Spike（Tauri 2）浮窗前端逻辑
// 无打包器方案：tauri.conf.json 开启 withGlobalTauri，前端只用 window.__TAURI__ 全局对象，
// 不 import 任何 npm 包。页面职责只有两件：渲染后端 "translation" 事件、处理关闭。

const { listen } = window.__TAURI__.event;
const appWindow = window.__TAURI__.window.getCurrentWindow();

const sourceEl = document.getElementById("source");
const targetEl = document.getElementById("target");
const errorEl = document.getElementById("error");

// 后端 payload: { source: string, target: string, error?: string }
listen("translation", (event) => {
  const { source, target, error } = event.payload || {};
  if (typeof source === "string" && source) sourceEl.textContent = source;
  if (typeof target === "string") targetEl.textContent = target;
  if (error) {
    errorEl.textContent = error;
    errorEl.hidden = false;
  } else {
    errorEl.hidden = true;
  }
});

function hide() {
  appWindow.hide();
}

document.getElementById("close").addEventListener("click", hide);

// Esc 关闭浮窗（浮窗 show 时不抢焦点，keydown 不一定能收到；
// 真正可靠的关闭路径是点击其他窗口后由后续逻辑处理，这里作为有焦点时的补充）
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") hide();
});
