# SnapTrans (snap-trans)

轻量、开源的 Windows 划词翻译工具 — 为读英文论文而做。

A lightweight, open-source selection translator for Windows, built for reading academic papers.

## 状态 / Status

🚧 设计阶段。技术方案已完成评审，正在进行技术选型 Spike（Tauri 2 / .NET 10 / .NET Framework 4.8.1 三个原型实测对比后定案）。

完整方案见 [docs/PLAN.md](docs/PLAN.md)。

## 计划特性 / Planned features

- 快捷键 + 鼠标选词双触发，光标旁无焦点浮窗
- 三级取词：UI Automation 读选区 → WM_COPY → 剪贴板兜底（自动还原剪贴板，终端窗口黑名单防误触）
- 查词 / 翻句双模式自动切换
- 学术模式：PDF 复制文本自动拼断行、去连字符，学术翻译风格
- 免 Key 翻译链开箱即用（自动故障转移）；DeepSeek / OpenAI 兼容接口预留，填 Key 即启用
- 单 exe、托盘常驻、低内存；GitHub Actions 云端构建发布

## 下载 / Downloads

尚无发布版本。Spike 完成后将在 Releases 提供便携版与安装包。
注：无代码签名证书，Windows 首次运行可能出现 SmartScreen 提示，选择“仍要运行”即可。

## License

MIT
