// SnapTrans Spike 原型（Tauri 2）— 仅用于技术选型验证，非正式产品代码。
//
// 验证目标：全局快捷键 + 剪贴板取词 + 光标旁无焦点浮窗 + 免 Key 翻译，
// 并实测 Tauri 路线的产物大小与常驻内存，与 .NET 10 / net48 两版 Spike 对比。
//
// 取词说明（重要）：
//   正式方案是三级取词（UIA → WM_COPY → 剪贴板兜底），本 Spike 只实现第三级剪贴板：
//   保存剪贴板 → SendInput 模拟 Ctrl+C → 读取 → 还原。
//   UIA 一级的接入点就在 capture_selection() 之前：需启用 windows crate 的
//   Win32_UI_Accessibility feature，用 IUIAutomation 取 FocusedElement 的
//   TextPattern.GetSelection()。COM 胶水代码量明显大于 C# 的 UIAutomationClient，
//   这正是 Tauri/Rust 路线要评估的成本，本 Spike 有意留空并在此注明。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::Duration;

use arboard::Clipboard;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{
    Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState,
};

#[cfg(windows)]
use windows::Win32::Foundation::POINT;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_CONTROL,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, GetForegroundWindow,
};

/// 发给前端浮窗的事件 payload（事件名 "translation"）
#[derive(Clone, Serialize)]
struct TranslationPayload {
    source: String,
    target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn main() {
    let translate_shortcut = Shortcut::new(
        Some(Modifiers::CONTROL | Modifiers::ALT),
        Code::KeyT,
    );
    let exit_shortcut = Shortcut::new(
        Some(Modifiers::CONTROL | Modifiers::ALT),
        Code::KeyQ,
    );

    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    if shortcut == &translate_shortcut {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            run_translate(app).await;
                        });
                    } else if shortcut == &exit_shortcut {
                        app.exit(0);
                    }
                })
                .build(),
        )
        .setup(move |app| {
            app.global_shortcut().register(translate_shortcut)?;
            app.global_shortcut().register(exit_shortcut)?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("SnapTrans Spike (Tauri) 启动失败");
}

/// 一次完整的划词翻译流程：取词 → 预处理 → 定位并显示浮窗 → 翻译 → 更新浮窗
async fn run_translate(app: AppHandle) {
    // 取词含 120ms 阻塞等待，放阻塞线程池执行
    let raw = tauri::async_runtime::spawn_blocking(capture_selection)
        .await
        .unwrap_or_default();
    let text = preprocess(&raw);

    let Some(win) = app.get_webview_window("popup") else {
        return;
    };
    position_popup(&win);
    // 只 show 不 set_focus：保持原应用焦点与选区不丢（skipTaskbar + alwaysOnTop 已在配置中）
    let _ = win.show();

    if text.is_empty() {
        let _ = app.emit(
            "translation",
            TranslationPayload {
                source: String::new(),
                target: String::new(),
                error: Some(
                    "未取到选中文本（剪贴板为空，或当前是终端窗口已按黑名单跳过）".into(),
                ),
            },
        );
        return;
    }

    let _ = app.emit(
        "translation",
        TranslationPayload {
            source: text.clone(),
            target: "翻译中…".into(),
            error: None,
        },
    );

    match translate(&text).await {
        Ok(done) => {
            let _ = app.emit(
                "translation",
                TranslationPayload {
                    source: text,
                    target: done,
                    error: None,
                },
            );
        }
        Err(e) => {
            let _ = app.emit(
                "translation",
                TranslationPayload {
                    source: text,
                    target: String::new(),
                    error: Some(format!("翻译失败：{e}")),
                },
            );
        }
    }
}

/// 剪贴板一级取词：保存 → 清空 → 模拟 Ctrl+C → 等 120ms → 读取 → 还原
fn capture_selection() -> String {
    if is_terminal_foreground() {
        return String::new();
    }
    let Ok(mut cb) = Clipboard::new() else {
        return String::new();
    };
    // 只保存文本：原剪贴板若是图片/文件，arboard 文本接口取不到，也就无法还原（Spike 已知限制）
    let saved = cb.get_text().ok();
    let _ = cb.set_text(String::new());
    send_ctrl_c();
    std::thread::sleep(Duration::from_millis(120));
    let got = cb.get_text().unwrap_or_default();
    if let Some(old) = saved {
        let _ = cb.set_text(old);
    }
    got
}

/// 终端黑名单：前台窗口为控制台类时，模拟 Ctrl+C 会打断正在运行的命令，必须跳过
fn is_terminal_foreground() -> bool {
    #[cfg(windows)]
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 256];
        let len = GetClassNameW(hwnd, &mut buf);
        if len <= 0 {
            return false;
        }
        let class = String::from_utf16_lossy(&buf[..len as usize]);
        class == "ConsoleWindowClass" || class == "CASCADIA_HOSTING_WINDOW_CLASS"
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// SendInput 模拟一次 Ctrl+C（Ctrl 按下 → C 按下 → C 释放 → Ctrl 释放）
fn send_ctrl_c() {
    #[cfg(windows)]
    unsafe {
        fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: if up {
                            KEYEVENTF_KEYUP
                        } else {
                            KEYBD_EVENT_FLAGS(0)
                        },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }
        }
        let vk_c = VIRTUAL_KEY(0x43); // 'C'
        let inputs = [
            key(VK_CONTROL, false),
            key(vk_c, false),
            key(vk_c, true),
            key(VK_CONTROL, true),
        ];
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// 文本预处理（与 C# 版 Spike 同规则）：
/// "-\n"+小写字母 → 去连字符拼词；其余换行转空格；压缩连续空白
fn preprocess(s: &str) -> String {
    let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
    let chars: Vec<char> = normalized.chars().collect();
    let mut out = String::with_capacity(normalized.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '-'
            && i + 2 < chars.len()
            && chars[i + 1] == '\n'
            && chars[i + 2].is_ascii_lowercase()
        {
            i += 2; // 跳过 "-\n"，保留后面的小写字母直接拼接
            continue;
        }
        if chars[i] == '\n' {
            out.push(' ');
        } else {
            out.push(chars[i]);
        }
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 免 Key 翻译：Google 网页接口（gtx），超时 5s
/// 返回 JSON 形如 [[["译文","原文",...],...],...]，取 [0] 各段 [0] 拼接
async fn translate(text: &str) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=zh-CN&dt=t&q={}",
        percent_encode(text)
    );
    let value: serde_json::Value = client
        .get(url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let mut out = String::new();
    if let Some(segments) = value.get(0).and_then(|v| v.as_array()) {
        for seg in segments {
            if let Some(s) = seg.get(0).and_then(|v| v.as_str()) {
                out.push_str(s);
            }
        }
    }
    if out.is_empty() {
        Err("接口返回为空".into())
    } else {
        Ok(out)
    }
}

/// 最小 URL 查询参数百分号编码（避免为 Spike 多引一个依赖）
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 把浮窗移动到鼠标附近（右下偏移），并用当前显示器工作区钳制防出界
fn position_popup(win: &tauri::WebviewWindow) {
    #[cfg(windows)]
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return;
        }
        let size = win.outer_size().unwrap_or(tauri::PhysicalSize {
            width: 380,
            height: 220,
        });
        let (mut x, mut y) = (pt.x + 12, pt.y + 16);

        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let work = info.rcWork;
            if x + size.width as i32 > work.right {
                x = work.right - size.width as i32;
            }
            if y + size.height as i32 > work.bottom {
                y = pt.y - size.height as i32 - 8; // 下方放不下则移到鼠标上方
            }
            x = x.max(work.left);
            y = y.max(work.top);
        }
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
    }
    #[cfg(not(windows))]
    {
        let _ = win;
    }
}
