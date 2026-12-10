// SnapTrans 设置页逻辑：打开时（及后端每次发 refresh-settings 时）拉当前配置填表；
// 保存时把整个表单提交给后端命令 save_settings（落盘 + 自启 + 钩子启停都由后端即时处理）。

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const el = (id) => document.getElementById(id);
const statusEl = el("status");

async function load() {
  try {
    const s = await invoke("get_settings");
    el("target-lang").value = s.target_lang;
    el("academic-mode").checked = !!s.academic_mode;
    el("mouse-mode").checked = !!s.mouse_mode;
    el("autostart").checked = !!s.autostart;
    el("proxy-url").value = s.proxy_url || "";
    el("deepseek-enabled").checked = !!s.deepseek_enabled;
    el("deepseek-key").value = s.deepseek_key || "";
  } catch (e) {
    statusEl.textContent = "读取设置失败：" + e;
  }
}

el("save").addEventListener("click", async () => {
  statusEl.textContent = "保存中…";
  try {
    await invoke("save_settings", {
      targetLang: el("target-lang").value,
      academicMode: el("academic-mode").checked,
      mouseMode: el("mouse-mode").checked,
      deepseekEnabled: el("deepseek-enabled").checked,
      deepseekKey: el("deepseek-key").value,
      autostart: el("autostart").checked,
      proxyUrl: el("proxy-url").value,
    });
    statusEl.textContent = "已保存，立即生效";
  } catch (e) {
    statusEl.textContent = "保存失败：" + e;
  }
});

listen("refresh-settings", load);
window.addEventListener("DOMContentLoaded", load);
