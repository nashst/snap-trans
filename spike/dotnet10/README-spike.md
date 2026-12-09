# SnapTrans Spike — .NET 10 变体

选型原型：验证 .NET 10（WinForms）路线的体积、内存与取词/浮窗手感。
与 `../net48/` 共用同一份 `Program.cs`（C# 7.3 语法子集），差别只在工程文件。

## 构建（在 Windows + .NET 10 SDK 上，或 GitHub Actions windows-latest）

开发构建：

```powershell
dotnet build -c Release
```

产物：`bin/Release/net10.0-windows/SnapTrans.exe`（框架依赖，体积不具代表性，仅调试用）

发布单文件（自包含，目标机无需预装运行时；Spike 实测体积以这个为准）：

```powershell
dotnet publish -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true
```

产物：`bin/Release/net10.0-windows/win-x64/publish/SnapTrans.exe`

框架依赖版（更小，但目标机需装 .NET 10 Desktop Runtime）：

```powershell
dotnet publish -c Release -r win-x64 --self-contained false -p:PublishSingleFile=true
```

## 使用

- 启动后无主窗口，托盘出现图标，右键菜单只有“退出”
- 任意应用选中文字 → `Ctrl+Alt+T` → 光标旁浮窗显示译文
- `Ctrl+Alt+Q` 退出；浮窗内按 `Esc`、点回原应用、或点 × 关闭浮窗

## 已知简化（Spike 范围内有意为之）

- 浮窗用“显示后 Activate 一次”换取 Esc/失焦关闭，未做真·无激活窗口（WS_EX_NOACTIVATE 与激活方案冲突，见 Program.cs 中 CreateParams 的注释）
- 翻译只有 Google 免 Key 接口一条链，无故障转移与缓存
- 剪贴板兜底取词在 UI 线程 Sleep 120ms 等待复制完成
