# SnapTrans Spike — Tauri 2 版

技术选型 Spike 原型（与 .NET 10 版、C# net48 版做等价对比），**非正式产品代码**。

验证范围：全局快捷键 `Ctrl+Alt+T` 触发 → 剪贴板取词（保存/模拟 Ctrl+C/读取/还原，
终端窗口黑名单）→ 文本预处理 → Google 免 Key 翻译 → 光标旁无焦点浮窗；
`Ctrl+Alt+Q` 退出。

未做（有意）：UI Automation 一级取词（Rust 下接入点与成本已注释在
`src-tauri/src/main.rs` 的 `capture_selection` 上方）、鼠标选词、设置界面、多服务商。

## 前端方案

无打包器：`src-tauri/tauri.conf.json` 中 `frontendDist` 指向 `../ui`，
`app.withGlobalTauri = true`，`ui/main.js` 全部使用 `window.__TAURI__` 全局 API，
不依赖任何前端 npm 包。`package.json` 只有一个 devDependency `@tauri-apps/cli`。

## 构建（在 Windows 或 GitHub Actions windows-latest 上）

```powershell
npm install
npx tauri build --no-bundle
```

## 预期产物

```
src-tauri/target/release/SnapTrans-Spike-Tauri.exe
```

（`--no-bundle` 只出裸 exe，不生成 NSIS/MSI 安装包，正适合 Spike 阶段量体积与内存。）

实测记录请回填到项目空间的 Spike 对比区：exe 体积、任务管理器常驻内存、
取词成功率（浏览器/PDF/Office 各试几次）、浮窗手感。
