//! 两级取词（方案 §5）：
//!   ① UI Automation 优先：IUIAutomation 取焦点元素的 TextPattern 选区文本，
//!      不碰剪贴板、不发按键，对 PDF/浏览器/Office 最稳；
//!   ② 剪贴板兜底：保存 → 模拟 Ctrl+C → 读取 → 还原（终端窗口黑名单跳过）。
//! 任一级拿到非空文本即返回；都失败返回空串，由调用方提示用户。
//!
//! 本模块在 spawn_blocking 的工作线程上运行：UIA 每次调用都做一次 COM
//! 初始化/反初始化，避免依赖 Tauri 主线程的 COM 状态。所有错误路径只返回
//! None/空串，绝不 panic（钩子与取词是常驻功能，崩一次就等于功能消失）。

use std::time::Duration;

use arboard::Clipboard;

use crate::winutil;

pub fn capture_selection() -> String {
    if let Some(text) = uia_capture() {
        if !text.trim().is_empty() {
            return text;
        }
    }
    clipboard_capture()
}

// ---------- ① UI Automation ----------

#[cfg(windows)]
fn uia_capture() -> Option<String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_TextPatternId,
    };
    unsafe {
        // 当前线程初始化 COM（MTA）。若线程已被初始化为 STA 会返回
        // RPC_E_CHANGED_MODE，这类错误忽略、继续尝试创建 UIA 对象。
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = (|| -> Option<String> {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let element = automation.GetFocusedElement().ok()?;
            // 焦点元素不支持 TextPattern（如桌面、纯图形界面）→ None，走剪贴板兜底
            let pattern = element
                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                .ok()?;
            let ranges = pattern.GetSelection().ok()?;
            let count = ranges.Length().ok()?;
            let mut out = String::new();
            for i in 0..count {
                let range = ranges.GetElement(i).ok()?;
                // -1 = 不限制长度，取整个选区文本
                let text = range.GetText(-1).ok()?;
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&text.to_string());
            }
            Some(out)
        })();
        CoUninitialize();
        result
    }
}

#[cfg(not(windows))]
fn uia_capture() -> Option<String> {
    None
}

// ---------- ② 剪贴板兜底（沿用 Spike 实现 + 一处修正） ----------

/// 保存 → 清空 → 模拟 Ctrl+C → 等 120ms → 读取 → 还原
fn clipboard_capture() -> String {
    // 终端黑名单：模拟 Ctrl+C 会打断正在运行的命令，必须跳过
    if let Some(class) = winutil::foreground_class() {
        if winutil::is_terminal_class(&class) {
            return String::new();
        }
    }
    let Ok(mut cb) = Clipboard::new() else {
        return String::new();
    };
    // 只保存文本：原剪贴板若是图片/文件，arboard 文本接口取不到，也就无法还原（已知限制）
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

/// SendInput 模拟一次 Ctrl+C。
/// 修正（对比 Spike）：先释放 Alt 再发 Ctrl+C —— 快捷键是 Ctrl+Alt+T，
/// 用户按键未完全松开时直接发会变成 Ctrl+Alt+C，目标应用收不到复制命令
/// （与 C# 版 Spike 的处理一致）。
fn send_ctrl_c() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
            KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_MENU,
        };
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
            key(VK_MENU, true), // 先松 Alt（没按着时发 keyup 无副作用）
            key(VK_CONTROL, false),
            key(vk_c, false),
            key(vk_c, true),
            key(VK_CONTROL, true),
        ];
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}
