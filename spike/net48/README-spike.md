# SnapTrans Spike — .NET Framework 4.8 变体

选型原型：验证 net48 路线的体积（exe 本体应为 MB 级以下）与“系统自带运行时、零安装依赖”的分发体验。
与 `../dotnet10/` 共用同一份 `Program.cs`（C# 7.3），差别只在工程文件。

## 构建（Windows + .NET SDK，或 GitHub Actions windows-latest）

```powershell
dotnet build -c Release
```

产物：`bin/Release/net48/SnapTrans.exe`（另有同名 `.exe.config`，随 exe 一起分发即可）

说明：

- 工程通过 `Microsoft.NETFramework.ReferenceAssemblies` 包引用框架程序集，构建机不需要安装 Visual Studio 或 .NET Framework 目标包，`dotnet build` 即可
- net48 没有 PublishSingleFile：产物就是裸 exe，这正是本路线“极小体积”的来源
- 目标机要求：.NET Framework 4.8+。Windows 10 自带 4.8、Windows 11 自带 4.8.1，无需用户另装运行时

## 使用

- 启动后无主窗口，托盘出现图标，右键菜单只有“退出”
- 任意应用选中文字 → `Ctrl+Alt+T` → 光标旁浮窗显示译文
- `Ctrl+Alt+Q` 退出；浮窗内按 `Esc`、点回原应用、或点 × 关闭浮窗

## 已知简化（Spike 范围内有意为之）

- 浮窗用“显示后 Activate 一次”换取 Esc/失焦关闭，未做真·无激活窗口（WS_EX_NOACTIVATE 与激活方案冲突，见 Program.cs 中 CreateParams 的注释）
- 翻译只有 Google 免 Key 接口一条链，无故障转移与缓存
- 剪贴板兜底取词在 UI 线程 Sleep 120ms 等待复制完成
