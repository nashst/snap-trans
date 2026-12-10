# SnapTrans v0.1（Tauri 2 正式版）

方案 v1.1 定案后的第一个正式版本：在 Spike（Tauri 版）代码基础上扩展，
不是重写 —— 快捷键处理、剪贴板取词、浮窗定位、Google gtx 调用、预处理规则
均沿用 Spike 已在 CI 编译通过的实现，新功能按模块新增：

```
app_src/
├─ ui/                      无打包器前端（withGlobalTauri，只用 window.__TAURI__）
│  ├─ index.html/main.js/style.css   翻译浮窗（popup）
│  ├─ actionbar.html/actionbar.js    鼠标选词操作条（actionbar，只有「译」按钮）
│  └─ settings.html/settings.js/settings.css   设置窗口（settings）
├─ src-tauri/
│  ├─ tauri.conf.json       productName=SnapTrans / identifier=com.nashst.snaptrans / 0.1.0
│  ├─ capabilities/         三窗口共用 core:default
│  ├─ icons/                占位图标（真实文件 + .b64 文本，沿用 Spike 的 CI 还原方式）
│  └─ src/
│     ├─ main.rs            入口：托盘、快捷键、命令、翻译主流程
│     ├─ config.rs          配置存取、DPAPI 加解密、注册表自启、base64
│     ├─ capture.rs         两级取词：UIA → 剪贴板
│     ├─ translate.rs       服务商链：DeepSeek? → Google → Lingva → MyMemory
│     ├─ mouse_hook.rs      WH_MOUSE_LL/WH_KEYBOARD_LL 钩子 + 处理线程 + 看门狗
│     └─ winutil.rs         坐标/定位钳制/前台窗口判定/预处理/URL 编码
└─ workflows/app.yml        CI 构建草案（主代理适配仓库路径用）
```

## 功能清单与实现状态

| # | 功能 | 状态 | 说明 |
|---|---|---|---|
| 1 | 托盘常驻（图标 + 右键菜单：设置/退出；左键无动作） | ✅ 已实现 | `show_menu_on_left_click(false)`；图标用 bundle 默认图标 |
| 2 | 快捷键 Ctrl+Alt+T / Ctrl+Alt+Q 退出 | ✅ 已实现 | 沿用 Spike 的 global-shortcut 插件接法 |
| 3 | 鼠标选词操作条（拖选/双击 → 「译」小条 → 点击才翻译） | ✅ 已实现 | 34x26 目标尺寸落为 40x30 窗口（按钮填满）；窗口 `focusable:false` 不抢焦点，取词时焦点仍在源应用 |
| 4 | 防误触守卫 | ✅ 已实现 | 忽略注入事件（LLMHF/LLKHF_INJECTED）；位移>8px 且 40ms–5s；终端/资源管理器/桌面黑名单；自家进程窗口不弹；钩子回调只写原子量+try_lock 发送，重活在处理线程；点别处/Esc（键盘钩子）/4 秒超时三种收起路径 |
| 5 | 钩子看门狗 | ✅ 已实现（简单方案） | 20 秒探活：线程存活标记 + 钩子句柄 + PostThreadMessageW(WM_NULL) 探活，异常重装。**已知局限**：系统因回调超时静默摘钩但线程仍活着时测不出来（回调已做到极轻来压概率），重启应用可恢复 |
| 6 | 取词一级：UI Automation | ✅ 已实现（代码级） | windows 0.58 真接口：CoCreateInstance(CUIAutomation) → GetFocusedElement → GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) → GetSelection → GetText(-1)。**未经真机/CI 编译验证**，是首编最可能需要微调的一处（见下方风险点 3/4） |
| 7 | 取词二级：剪贴板模拟 Ctrl+C | ✅ 已实现 | 沿用 Spike + 一处修正：发 Ctrl+C 前先释放 Alt（否则 Ctrl+Alt+T 未松手时变成 Ctrl+Alt+C，学 C# 版 Spike 的处理）；保存/恢复剪贴板、终端黑名单同 Spike |
| 8 | 服务商链（免 Key 默认，自动故障转移） | ✅ 已实现 | 单请求超时 5s、链预算 8s；任一成功即返回并在浮窗标注来源 |
| 8a | Google 网页端点（gtx） | ✅ 已实现 | 沿用 Spike 解析，tl 改为可配置目标语言 |
| 8b | Lingva 公共实例 ×3 | ✅ 已实现 | lingva.ml / lingva.lunar.icu / lingva.garudalinux.org 依次尝试；语言码做了 zh→zh、zh-TW→zh_Hant 映射 |
| 8c | MyMemory | ✅ 已实现（有限制） | langpair 先 autodetect、失败再 en 兜底（其 API 必须给源语言，autodetect 识别质量不稳定）；免费额度约 1000 词/天/IP，只放链尾 |
| 9 | DeepSeek 预留（默认关，链首） | ✅ 已实现 | OpenAI 兼容 chat/completions，model=deepseek-chat，system prompt 为翻译指令 |
| 10 | API Key 的 DPAPI 加密存储 | ✅ 已实现 | CryptProtectData（当前用户范围）+ base64 存 config.json；解密失败按未配置处理；配置里永不落明文 |
| 11 | 学术预处理（去连字符断行/合并换行/折叠空白） | ✅ 已实现 | 沿用 Spike 规则；设置可关，默认开；关时只做空白折叠 |
| 12 | 设置窗口 | ✅ 已实现 | 目标语言（9 种）、学术开关、鼠标模式开关、DeepSeek 开关+Key（密码框）、自启开关；存 %APPDATA%\SnapTrans\config.json，保存即生效 |
| 13 | 开机自启（HKCU Run） | ✅ 已实现 | windows crate 注册表 API 写/删 `SnapTrans` 值，保存设置时立即生效，不引 winreg |
| 14 | 翻译浮窗（原文/译文/来源/复制/关闭/Esc） | ✅ 已实现 | 定位沿用 Spike 的光标旁 + 工作区钳制；复制走后端 arboard 命令（浮窗无焦点时 WebView 的 navigator.clipboard 常被拒）；带请求代次校验防旧结果覆盖 |
| 15 | 产品元信息 | ✅ 已完成 | SnapTrans / com.nashst.snaptrans / 0.1.0，界面文案无 Spike 字样 |

没有「未完成」项；唯二需要如实标注的是 #6 UIA 与 #5 看门狗的验证程度（见上表说明）。

## 构建

在 Windows 或 GitHub Actions windows-latest 上：

```powershell
npm install
# 只出裸 exe（便携版）：
npx tauri build --no-bundle
# 出 NSIS 安装包（产物在 src-tauri/target/release/bundle/nsis/）：
npx tauri build --bundles nsis
```

预期产物：`src-tauri/target/release/SnapTrans.exe`（裸 exe）、
`src-tauri/target/release/bundle/nsis/SnapTrans_0.1.0_x64-setup.exe`（安装包）。
未签名，首次运行 SmartScreen 选「更多信息 → 仍要运行」。

## 已知风险点（CI 首编最可能报错处，按概率排序，附备选改法）

1. **`GetMessageW` 返回类型**（mouse_hook.rs 钩子线程消息循环）：
   按 `BOOL` 写了 `.as_bool()`。若 windows 0.58 实际签名是 `Result<BOOL>`，
   改为 `while GetMessageW(&mut msg, None, 0, 0).unwrap_or_default().as_bool()`。
   同类：`PostThreadMessageW` 按 `Result<()>` 写了 `.is_ok()`，若为 BOOL 则改 `.as_bool()`。
2. **DPAPI 函数返回类型**（config.rs）：`CryptProtectData/CryptUnprotectData`
   按 `Result<()>` 写（`.ok()?`）。若实际返回 BOOL，改为判 `.as_bool()`。
3. **`GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)`**（capture.rs）：
   若泛型版不存在或常量名不符，备选：`element.GetCurrentPattern(UIA_TextPatternId)?.cast::<IUIAutomationTextPattern>()?`
   （IUnknown 的 cast 来自 windows::core::Interface）。
4. **`BSTR::to_string()`**（capture.rs）：若 BSTR 未实现 Display，
   改 `String::from_utf16_lossy(text.as_wide())`。
5. **钩子安装的 HINSTANCE**（mouse_hook.rs）：`GetModuleHandleW(PCWSTR::null())`
   + `HINSTANCE(hmod.0)`。若签名/构造不符，低级钩子回调在本进程时 hMod 可传
   `None`（SetWindowsHookExW 的第三参改 None）作为兜底。
6. **tauri.conf.json 的 `focusable` 字段**：Tauri 2 窗口配置应支持；
   若构建报未知字段，删掉它并改为在 actionbar 首次 show 前用 windows crate
   给窗口加 WS_EX_NOACTIVATE 样式（体验等价，代码略多）。

## 其他已知限制（非缺陷，v0.1 范围内接受）

- 浮窗 `show()` 在个别系统上仍可能短暂激活（沿用 Spike 行为）；Esc 关闭在
  浮窗有焦点时走前端、无焦点时走后端键盘钩子，两条路兜底。
- Lingva 公共实例可用性波动大，链上 Google 在前、MyMemory 在后兜底；
  实例清单集中在 translate.rs 顶部常量，失效时替换即可。
- 剪贴板里若是图片/文件（非文本），取词后无法还原原内容（arboard 文本接口限制，Spike 同）。
- 单实例未做：重复启动会出现两个托盘图标，v0.2 再加 single-instance 插件。

## v0.1.1 变更（真机反馈定点修复）

背景：v0.1 真机三问题 —— ① 默认翻译不可用（用户网络下 Google 端点连接失败、
Lingva.ml 返回 403、另一 Lingva 实例连接失败，链上免 Key 家全部倒下）；
② 浮窗点 × 关不掉、不能拖、挡住其他操作；③ 没有 logo（图标已由主代理换新，
本版只核对配置，见第 3 项）。

### 1. 默认翻译：新增 Microsoft（Edge 免 Key）+ 代理支持

- **Microsoft 翻译进链，排免 Key 首位**：链顺序改为
  DeepSeek（开启时）→ **Microsoft** → Google → Lingva×3 → MyMemory。
  实现方式（translate.rs）：先 GET `https://edge.microsoft.com/translate/auth`
  取纯文本 JWT，进程内缓存（解析 JWT 的 exp 决定过期时刻，留 30 秒余量；
  解析不出按 8 分钟）；再 POST
  `api.cognitive.microsofttranslator.com/translate?api-version=3.0&to=<目标>`，
  Header 带 `Authorization: Bearer <JWT>`，body `[{"Text":"..."}]`，不传 from
  （服务端自动检测源语言），解析 `[0].translations[0].text`，来源标注 "Microsoft"。
  translate 返回 401 时清缓存、刷新 token 重试一次。语言代码映射：
  zh-CN→zh-Hans、zh-TW→zh-Hant，其余原样。auth+translate 两步合计计入
  单请求 5s 预算（每步按剩余预算给 reqwest 设 per-request timeout）。
- **代理支持**：config 新增 `proxy_url` 字段（默认空）。translate.rs 每次翻译
  按当前配置现建 Client（不缓存，改设置立即生效）：手动代理非空则用它
  （没带 scheme 自动补 http://）；为空则读 Windows 系统代理 ——
  config::system_proxy_url() 用 windows crate 注册表 API 读
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings` 的
  ProxyEnable（须 != 0）与 ProxyServer（单一地址直接用；`http=..;https=..`
  形态优先取 https、其次 http；统一补 http:// 前缀）。读不到/解析失败静默直连，
  任何一步都不报错。设置窗口新增「代理（可选）」文本框（placeholder
  http://127.0.0.1:7890），存取走现有 get_settings/save_settings 通路。
  PAC/WPAD 自动配置脚本不在处理范围。
- **浮窗错误文案改短**：全链失败时浮窗只显示「翻译失败：所有服务商暂时不可用」
  + 小字提示「请检查网络连接，或在「设置」中填写代理后重试」（payload 新增
  hint 字段，前端独立小字行渲染）；各服务商的原始错误（含端点 URL）改为
  eprintln 打日志，不再整段贴进浮窗。

### 2. 浮窗关不掉/不能拖：关闭与拖动改走后端命令

根因：前端用 Tauri JS 的 window API（getCurrentWindow().hide()），在权限/
焦点不满足时静默失败。本版一律改走后端命令，前端三个页面不再调用任何
JS window API（capabilities 仍只需 core:default）：

- main.rs 新增命令 `close_popup`（hide popup）与 `popup_drag`
  （对 popup 调 start_dragging）；前端 × 按钮与 Esc 改 invoke close_popup，
  标题区 mousedown（左键且不在按钮上）改 invoke popup_drag；
  index.html 同时移除了 data-tauri-drag-region 属性（避免与命令拖动重复触发）。
- tauri.conf.json：popup 窗口显式设 `focusable: true`（点击与 Esc 可达），
  decorations false / alwaysOnTop true 不变。
- **失焦自动收起：已做**。run_translate 在 show 后主动 set_focus（取词已在
  此前完成，不影响 UIA/剪贴板）；on_window_event 监听 popup 的
  Focused(false) → hide。焦点流转分析：操作条 focusable=false、点「译」不夺焦，
  浮窗 show 后焦点由源应用转入浮窗，Focused(false) 只在用户点到别的应用时
  触发；副作用是翻译等待期间用户点回源应用，浮窗会收起（结果仍写入浮窗，
  再次触发可见）—— 这是「点别处即关」的预期行为，如实记录。
- 既有路径复核：Ctrl+Alt+Q 退出快捷键 v0.1 已注册并调 app.exit(0)，本版未动；
  键盘钩子 Escape 本就同时 hide 操作条与 popup（mouse_hook 处理线程），未动。

### 3. Logo：只核对，未动图标文件

图标文件已由主代理换新（icons/icon.ico、icon.png 及 .b64 均为新图）。
核对结果：tauri.conf.json 的 bundle.icon 已指向 `icons/icon.ico` 与
`icons/icon.png`；托盘图标取 `app.default_window_icon()`（即 bundle 图标），
与浮窗/安装包同一文件，无需修正。

### 4. 版本

tauri.conf.json 与 Cargo.toml 版本均改为 0.1.1。
