# 自研轻量划词翻译工具 — 技术栈与产品形态方案

版本：v1.1（已纳入 2026-12-09 评审决议） · 日期：2026-12-09
背景：Pot 已归档停更，继任者 Manggo 核心功能付费；市面开源替代（Crow Translate、Glossa）各有短板。目标是自研一个**只做划词翻译、长期自用、开源轻量**的 Windows 小工具，由 Muse 在其 Linux 环境中完成开发，用户只接收成品 exe / 安装包。

修订记录：v1.1 — 触发方式定为“快捷键 + 鼠标选词”双模式且均入 v0.1；服务商定为首版默认免 Key 链、DeepSeek 接口预留默认关；主栈改为 Spike 三选一实测定案（Tauri 2 / .NET 10 / net48）；新增 GitHub 协作与云端构建发布流程（§10）。

---

## 1. 目标与非目标

**目标**
- Windows 10/11 上任意应用内划词翻译，响应快、常驻内存低、无运行时依赖
- 首要场景：读英文论文 / 文献（PDF 断行处理、学术翻译风格）
- 免费可用（免 Key 接口兜底），同时支持自备 Key 获得稳定质量
- 开源，结构简单到“一个人 + AI 能长期维护”

**非目标（明确不做，防止重蹈 Pot 变重覆辙）**
- 不做插件市场 / 插件系统（v1 阶段；用“服务商接口 + 配置”代替）
- 不做跨平台（先把 Windows 一个平台做透；架构上把系统层隔离，保留以后移植可能）
- 不做账号、云同步、付费墙
- 不做整页翻译、文档翻译（那是沉浸式翻译 / CAT 工具的地盘）

---

## 2. 竞品拆解（GitHub / 官网实查，2026-12-09）

| 产品 | 技术栈 | 产品形态要点 | 现状 | 对我们的启示 |
|---|---|---|---|---|
| Pot | Tauri（Rust + React） | 划词/输入/截图 OCR 三窗口形态；多引擎并行对比；插件系统 `.potext`；对外 HTTP 接口 `127.0.0.1:60828` 供其他软件调用 | 仓库已归档，最后版本 3.0.7（2025-05） | 形态最全，但功能膨胀 + 依赖免费接口失效是死因；“对外 HTTP 接口”是个好设计，v2 可借鉴 |
| Manggo | Qt 重写，闭源 | 选中后弹出**迷你操作条**（翻译/复制/替换/搜索），不打断阅读 | 活跃更新，Pro ¥49/年或 ¥68 买断 | 迷你操作条是比“纯快捷键”更顺手的形态；但闭源+付费正是我们要避开的路 |
| Crow Translate | C++ / Qt（KDE 旗下） | 主窗口 + 弹窗双形态；经 Mozhi 聚合多家免费接口；Tesseract OCR；NSIS 安装包 | 活跃，4.1.0（2026-08） | 证明 Qt 路线能做到极轻（内存约 20MB），但其 Windows 安装包实测约 88MB（Qt 库体积），且开发成本最高 |
| Glossa | Rust 原生（QTranslate 净室重写） | 光标旁弹窗 + 主窗口；**鼠标模式**（选中即出小按钮）；OCR 含 Windows OCR / Google Lens；模块可用 JS/Python/任意语言写 | 活跃更新，但仍 beta，未签名 | 功能形态最接近“理想版 Pot”；其取词、OCR、故障转移设计值得逐项参考 |
| QTranslate（重构版） | Java 运行时打包 | 多服务商同屏对比、系统 OCR、本地模型 | 小众 | 对比形态对查词有用；捆绑运行时导致体积大，反面教材 |
| Wisp | 轻量，MIT | 只有自备 LLM Key 一种路线，学术/演讲/日常三种风格 | 新项目 v0.1.x | “按场景切换翻译风格（学术模式）”值得直接学过来 |
| Translumo | 屏幕 OCR 专用 | 实时 OCR 游戏/视频字幕 | 小众专用 | 与日常划词是两个产品，不借鉴 |

**竞品层面的三个结论**
1. 形态收敛点已经很清楚：**托盘常驻 + 快捷键触发 + 光标旁无焦点浮窗**是所有存活产品的共同解；差异只在触发方式（快捷键 vs 鼠标操作条）和取词技术。
2. 死因高度一致：**免费翻译接口逐个失效** + 维护者精力耗尽。所以我们的服务商层必须“可替换 + 自动故障转移 + 自备 Key 优先”，而不是绑死某一家。
3. 没有一个产品把“读论文”当第一场景：PDF 复制文本的断行/连字符清理、学术风格、术语表，都是现成空白 — 这是我们唯一需要的差异化。

---

## 3. 技术栈横评（数据为 2026 年公开实测口径）

数据来源：Windows 应用运行时普查（16,663 个应用，2026-08 快照）与框架横评（见文末链接）。

| 方案 | 安装包中位/典型 | 空闲内存 | 运行时依赖 | 从 Linux 交叉打包 | 取词关键能力（UI Automation） | 结论 |
|---|---|---|---|---|---|---|
| Electron | 中位 391MB | 100–300MB | 自带 Chromium | 易 | 需另写原生模块，最别扭 | ❌ 用户已明确排除 |
| Python + PySide | 中位 180MB | 高、启动慢 | 自带解释器 | 不可交叉编译 | 可用但笨重 | ❌ |
| Qt（C++） | 20–90MB | 30–90MB | Qt DLL 随包 | 可行但工具链重 | 原生支持 | ❌ 开发成本与我们的人力（1 人+AI）不匹配 |
| Tauri 2（Rust） | 3–15MB | 30–80MB | WebView2（Win11 自带） | ✅ **经 GitHub Actions 的 Windows 云构建机打包**，无交叉编译问题（见 §10）；本地 Linux 直编仍不推荐 | windows-rs 支持，但 COM 胶水代码量大 | ✅ **Spike 候选 A**：本品类主流路线，UI 用 Web 技术最好做 |
| Go + 纯 Win32 | 单 exe 约 5–10MB | 10–20MB | 无 | **最易**：GOOS=windows 一条命令 | ⚠️ COM/UIA 在 Go 里要手写 vtable，脆弱 | ⚠️ 备选方案（见 §6），不进 Spike |
| C# WinForms（.NET Framework 4.8.1） | exe 本体 <2MB | 20–40MB | **无**：Win10/11 系统自带 4.8/4.8.1 | 可行：Roslyn + 引用程序集包在 Linux 上编译，或走 Actions | ✅ **一等支持**：UIAutomationClient 是框架自带库 | ✅ **Spike 候选 C**：极致轻量兜底；短板是生态冻结、无新特性（详见 §9.1 的事实核对） |
| **C# WinForms/WPF（.NET 10 LTS）** | 自包含单文件 30–60MB | 30–50MB | 无（自包含） | 可行：EnableWindowsTargeting 或走 Actions | ✅ 一等支持 | ✅ **Spike 候选 B**：现代 .NET 的当前 LTS（支持到 2028-11；注意 .NET 8 已于 2026-11 结束支持，不再选它） |

**选型方法（v1.1 修订）**：不再纸面定主栈。三个候选各做一个功能等价的 Spike 原型（全局热键 + 三级取词 + 光标旁浮窗），经 GitHub Actions 构建出 exe，用户在真机实测**安装包体积、任务管理器内存、浮窗手感、取词成功率**四项后拍板。核心逻辑（服务商链、文本预处理、配置模型）按与 UI 框架无关的方式设计，Spike 淘汰的栈不带走核心代码。

---

## 4. 产品形态设计

### 4.1 定位一句话
**“给读论文的人用的划词翻译”** — 不与 Pot/Manggo 拼功能全，只拼在 PDF/文献场景下比它们都顺手。

### 4.2 触发与浮窗（核心交互）
- **主触发：全局快捷键**（默认 `Ctrl+Alt+T`，可改）。理由：兼容性 100%，不依赖鼠标钩子，终端里也不会误触
- **浮窗**：在鼠标位置附近弹出，`WS_EX_NOACTIVATE` 不抢焦点（原应用选区不丢）；内容区 = 原文（可折叠）+ 译文 + 底部小工具条（复制译文 / 朗读 / 固定住 / 换引擎重译）；`Esc`、点浮窗外、鼠标移开三选一关闭（可配）；多屏 + DPI 100%/125%/150% 边界翻转定位
- **次触发（v0.1 即有，评审决议）：选中后迷你操作条**（学 Manggo/Glossa 鼠标模式）：鼠标拖选或双击选词结束 → 选区旁出现一个小图标，点开才是译文浮窗。设置里可单独关。实现必须带防误触守卫：低级鼠标钩子忽略注入事件与非客户区拖动（标题栏/滚动条/窗口边框），终端与资源管理器黑名单，睡眠/解锁后钩子自检重装
- **单词/段落双模式自动切换**：选区 ≤ 3 个词且无空格句 → **查词模式**（音标、词性、释义列表，数据源：离线 ECDICT + 有道兜底）；更长 → **翻译模式**。读论文时查词和翻句是两种需求，混在一个框里是 Pot 们的通病

### 4.3 学术模式（差异化，默认开）
翻译前对原文做预处理管线：
1. PDF 断行合并：行尾连字符 `-` + 小写开头 → 去连字符拼词；普通换行 → 空格
2. 多余空白/全角标点规整；保留段落分隔
3. （LLM 引擎时）注入学术风格提示词：保留术语英文原词、公式/引用编号原样保留
术语表：用户可维护一个 `术语,译法` 的本地 CSV，LLM 引擎翻译时注入、机翻时做译后替换（v0.3）

### 4.4 服务商层（决定生死的一层）
统一翻译服务接口，按优先级链**自动故障转移**，单家失败/超时（默认 5s）自动下一家，并缓存相同原文结果：
1. **免 Key 链（首版默认，评审决议）**：Google 网页接口、Lingva 公共实例、MyMemory、LibreTranslate 公共实例 — 明确标注“不保证可用”，失效自动跳过
2. **自备 Key（接口首版即留好，默认关闭）**：OpenAI 兼容（用户已有 DeepSeek Key，填入即启用；同接口兼容 OpenAI / Ollama 本地）、DeepL API — 质量与稳定性来源
设置里每个服务商独立开关与排序；Key 加密后存本地配置（Windows DPAPI 或等价方案，视最终技术栈），绝不明文

### 4.5 其他形态细节
- **托盘**：右键菜单 = 设置 / 暂停划词 / 历史（最近 50 条，本地）/ 退出；左键单击呼出“输入翻译”小窗（粘贴文本手翻）
- **设置**：单窗口分页（通用 / 快捷键 / 服务商 / 学术模式），配置存 `%APPDATA%\SnapTranslate\config.json`，便携版存 exe 同目录
- **分发双形态**：便携版 zip（单 exe，解压即用）+ NSIS 安装包（开始菜单、自启选项、卸载干净）；无代码签名，首次运行 SmartScreen 提示需点“仍要运行”（个人开源工具通例，无法绕过）
- **名字（已定）**：snap-trans（产品显示名 SnapTrans）
- **开源**：MIT 协议，GitHub 仓库，Release 附便携版+安装包+SHA256

---

## 5. 目标架构（与技术栈无关的核心 + 栈相关外壳）

核心分层对三个 Spike 候选通用：取词、预处理、服务商链、配置四层与 UI 框架解耦，Spike 只替换外壳（热键/钩子/浮窗/托盘的实现方式）。以下以 C# 形态描述，Tauri 形态下对应 Rust 后端 + Web 前端浮窗，模块一一对应。

```
SnapTranslate.exe
├─ Capture 取词层（本产品技术核心）
│   ├─ ① UI Automation：FocusedElement → TextPattern.GetSelection()
│   │     不碰剪贴板、不发按键；浏览器/Office/多数 PDF 阅读器可用
│   ├─ ② WM_COPY 消息 → 目标控件自处理复制
│   └─ ③ 兜底 SendInput Ctrl+C：先存剪贴板全格式快照，取词后按
│         序列号校验还原；终端类窗口（Windows Terminal/cmd/PowerShell/
│         mintty）黑名单跳过③，防止打断进程
├─ Hotkey 全局热键（RegisterHotKey）+ 低级鼠标钩子（v0.2 操作条用）
├─ Popup 浮窗（无激活置顶窗）/ 查词浮窗 / 输入翻译窗 / 设置窗
├─ Pipeline 文本预处理（PDF 拼行、去连字符、规整）
├─ Translators 服务商链（接口 + 故障转移 + LRU 缓存）
├─ Config 配置（JSON + DPAPI 加密 Key）
└─ Tray 托盘 + 单实例 + 开机自启（注册表 Run 键）
```

取词三级策略是本次调研最重要的发现：Lexeri 等商业产品与开源项目（AutoCopySelection、Prism）都用同一套“UIA 优先、剪贴板兜底”的分级方案；只做剪贴板模拟（我上一版口头方案）会在终端误杀进程、污染剪贴板，是明确要避开的坑。

---

## 6. 备选方案（Go + 纯 Win32）与切换条件

若评审更看重“极致体积与内存、且能接受取词只有剪贴板一路”，可切换 Go 方案：单 exe 约 5–10MB、内存 10–20MB、我这边交叉编译最稳。代价：UIA 取词需手写 COM 绑定（脆弱、工期 +50%）、设置界面只能做到很朴素。**切换触发条件**：Spike 阶段 C# 4.8.1 在 Linux 上的编译链验证失败，或用户明确表示不用 .NET Framework。

---

## 7. 实施计划

| 阶段 | 内容 | 产出 |
|---|---|---|
| 0. 仓库与流水线 | 建 GitHub 仓库（MIT、README、.gitignore），配 GitHub Actions：Windows 云构建 + 产物上传；三个 Spike 共用一套发布动作 | 仓库 + 可用的 Actions |
| Spike（选型验证） | 三候选（Tauri 2 / .NET 10 / net48）各做等价原型：全局热键 + 三级取词 + 光标旁浮窗 + 调一次免 Key 翻译；Actions 构建出 exe | 三份实测数据（体积/内存/手感/取词成功率），用户拍板主栈 |
| v0.1 MVP | 定稿栈上实现：取词三级策略、**快捷键 + 鼠标选词双触发**、浮窗、查词/翻译双模式、服务商链（免 Key 链默认 + DeepSeek 接口预留）、学术预处理、托盘+设置、便携版 | 可日常使用的 exe |
| v0.2 打磨 | 历史记录、朗读（系统 TTS）、多屏/DPI 边界修复、NSIS 安装包、自动更新检查（GitHub Releases） | 安装包 |
| v0.3 扩展 | 截图 OCR 翻译（Windows.Media.OCR 系统离线引擎）、术语表注入、对外 HTTP 接口（学 Pot） | 功能完整版 |
| v1.0 | 在真实使用反馈下修完兼容矩阵（Chrome/Edge/Acrobat/福昕/Word/VS Code/微信）后打 1.0 | GitHub 正式发布 |

测试说明：开发环境为 Linux，无法真机运行 Windows 程序；每版交付后需用户在真机反馈（尤其是浮窗定位、个别软件取词成功率），按反馈迭代 — 兼容矩阵靠真实反馈收敛，这是此类工具的固有开发方式。

---

## 8. 待评审决策点

1. **主栈**：C# / .NET Framework 4.8.1（主推）还是 Go 备选？或先做完 Spike 再定？
2. **触发优先级**：v0.1 只做快捷键（推荐），还是鼠标操作条必须首版就有？
3. **默认服务商**：你手头是否已有 DeepL 或 DeepSeek/OpenAI 的 Key？有的话首版就以它为默认主力；没有则首版以免 Key 链为主、Key 设置留好入口。
4. **名字与开源**：名字有没有想法？是否同意 MIT 开源到 GitHub（也可以先私有自用，代码结构不变）。

---

## 9. 评审决议记录（2026-12-09 用户反馈后修订）

1. **主栈 — 暂缓拍板，改为 Spike 实测三选一**（用户质疑 net48 已少见、新项目多用 Rust，质疑成立）：
   - 事实核对：.NET Framework 4.8.1 **没有终止支持日期**，它是 Windows 组件、随系统生命周期受支持、且微软称会继续随未来 Windows 分发，所以“能用很多年”没问题；但它**生态冻结**（无新特性、C# 7.3 世代），新开源项目确实罕见，社区心智在 Rust/Tauri 与现代 .NET 两边。
   - 关键变量：仓库将托管 GitHub，**GitHub Actions 的 Windows 云构建机可以构建任意技术栈**（含 Tauri/Rust 的 Windows 安装包），消除了“Muse 在 Linux 上交叉打包难”这一原先排除 Tauri 的主要理由，用户本地依然零工具链。
   - Spike 候选：A) Rust + Tauri 2（本品类主流、UI 好做、依赖 WebView2）；B) C# + .NET 10（现行 LTS，支持到 2028-11；UIA 一等支持；自包含单文件约 30–60MB）；C) C# / .NET Framework 4.8.1（极致轻量兜底）。三者各做“热键+取词+浮窗”原型，用户在真机实测体积/内存/手感后拍板。
2. **触发方式 — 快捷键 + 鼠标选词都要，且都进 v0.1**：鼠标模式由 v0.2 提前。实现要点沿用 §5 取词层，另加鼠标钩子守卫：忽略非客户区拖动、忽略注入事件、终端/资源管理器黑名单、双击选词与拖选都要支持。
3. **服务商 — 首版默认免 Key 链**：用户已有 DeepSeek Key，但首版不依赖它；服务商接口与设置项（含 DeepSeek/OpenAI 兼容）首版即留好，Key 填入即可启用，默认关闭。
4. **开源 — 同意 MIT 开源并同步 GitHub**：用户 GitHub 账号 `nashst`。连接方式：用户点 Muse 的 GitHub 连接链接完成 OAuth 授权，再在仓库选择步骤授权 Muse GitHub App 访问目标仓库；之后 Muse 可读写仓库、推送代码，并用 GitHub Actions 云端构建 Windows 安装包。

---

## 参考来源

- Pot 架构与功能：https://gitdiagram.com/pot-app/pot-desktop ；体验评测：https://blog.shuochen.me/en/articles/pot/
- Glossa 功能全表（OpenDeer 整理）：https://opendeer.net/en/repo/bropines/glossa ；仓库：https://github.com/bropines/glossa
- Crow Translate（KDE）：https://invent.kde.org/office/crow-translate ；4.1.0 安装包实测：https://addremoveprograms.com/application/crowtranslate/
- Windows 应用运行时普查（体积数据）：https://desktopinsights.com/blog/windows-app-runtimes-2026
- 框架横评（体积/内存）：https://entalogics.com/blog/desktop-app-development-2026-electron-vs-tauri-vs-qt-vs-native ；https://prod0.dev/compare/desktop-frameworks
- 取词分级策略：Lexeri 官方文档 https://developer.lexeri.com/en/apps/windows/ ；AutoCopySelection https://github.com/Mikhas-Rahulia/AutoCopySelection/ ；Prism 全局快捷键与取词设计 https://deepwiki.com/qyzhg/prism/4.3-global-shortcuts-system
- .NET Framework 支持政策（4.8.1 无终止日期、随 Windows 分发）：https://dotnet.microsoft.com/en-us/platform/support/policy/dotnet-framework

---

## 10. GitHub 协作与云端构建发布流程（v1.1 新增）

- **仓库**：用户账号 `nashst` 下新建仓库（名字见 §11 待定），MIT 协议；`main` 分支受保护意识开发：功能走分支 + PR 自审合并，Spike 代码放 `spike/` 目录互不污染
- **连接方式**：用户已通过 Muse 的 GitHub 连接完成 OAuth 授权，并需在仓库选择步骤授权 Muse GitHub App 访问该仓库；此后 Muse 以用户身份读写仓库、提 PR、发 Release（每步写操作仍按用户指令执行）
- **构建**：GitHub Actions 的 `windows-latest` 构建机负责一切 Windows 产物 — Tauri 的 NSIS 安装包、.NET 的单文件发布、net48 的 Roslyn 编译都在云端完成；用户本地零工具链，Muse 的 Linux 环境只写代码与配置
- **发布**：打 `v*` 标签自动触发 Release 流水线，产物 = 便携版 zip + NSIS 安装包 + SHA256 校验文件，附中文更新说明；v0.2 起应用内做“检查更新”只读比对 Releases
- **回滚与签名**：无代码签名证书，SmartScreen 首次运行提示为已知事项，写进 README 的 FAQ；每版产物保留在 Releases，可随时回退

## 11. 命名与可见性（2026-12-09 已定）

1. **项目名 / 仓库名：`snap-trans`**（用户定名），仓库 `nashst/snap-trans`，产品显示名 SnapTrans
2. **仓库可见性：直接公开**（用户定，MIT 开源）
3. **项目空间**：已在 Muse 内创建同名空间 `snap-trans` 作为项目主页（方案、决议、Spike 进度与仓库链接的汇总处）
4. Spike 实测后若三项数据接近，默认优先级建议：取词成功率 > 内存 > 体积 > UI 精细度
