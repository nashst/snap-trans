//! Win32 小工具集合：坐标、窗口定位钳制、前台窗口类名判定、文本预处理、URL 编码。
//! 与 Spike 的同名逻辑保持一致（定位算法、预处理规则、百分号编码均沿用已验证版本）。

use tauri::WebviewWindow;

/// 跨模块统一的屏幕坐标（物理像素），避免各模块都依赖 windows crate 的 POINT
#[derive(Clone, Copy, Debug, Default)]
pub struct Pt {
    pub x: i32,
    pub y: i32,
}

/// 当前鼠标位置
#[allow(unreachable_code)]
pub fn cursor_pos() -> Option<Pt> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut pt = POINT::default();
        let ok = unsafe { GetCursorPos(&mut pt) }.is_ok();
        return if ok {
            Some(Pt { x: pt.x, y: pt.y })
        } else {
            None
        };
    }
    None
}

/// 把窗口移动到 anchor 附近（右下偏移 dx/dy），并用 anchor 所在显示器的工作区钳制防出界；
/// 下方放不下时翻到 anchor 上方（与 Spike 的 position_popup 同算法，参数化后供浮窗与操作条共用）
pub fn position_near(win: &WebviewWindow, anchor: Pt, dx: i32, dy: i32) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        };
        let size = win.outer_size().unwrap_or(tauri::PhysicalSize {
            width: 380,
            height: 240,
        });
        let (mut x, mut y) = (anchor.x + dx, anchor.y + dy);

        let pt = POINT {
            x: anchor.x,
            y: anchor.y,
        };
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
                y = anchor.y - size.height as i32 - 8; // 下方放不下则移到上方
            }
            x = x.max(work.left);
            y = y.max(work.top);
        }
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
    }
    #[cfg(not(windows))]
    {
        let _ = (win, anchor, dx, dy);
    }
}

/// 前台窗口的类名（取不到返回 None）
#[allow(unreachable_code)]
pub fn foreground_class() -> Option<String> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow,
        };
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return None;
            }
            let mut buf = [0u16; 256];
            let len = GetClassNameW(hwnd, &mut buf);
            if len <= 0 {
                return None;
            }
            return Some(String::from_utf16_lossy(&buf[..len as usize]));
        }
    }
    None
}

/// 前台窗口是否属于本进程（避免在自己的设置窗口/浮窗里触发取词）
#[allow(unreachable_code)]
pub fn foreground_is_own_process() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return false;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            return pid != 0 && pid == std::process::id();
        }
    }
    false
}

/// 终端类窗口：模拟 Ctrl+C 会打断正在运行的命令，剪贴板一级取词必须跳过
pub fn is_terminal_class(class: &str) -> bool {
    class == "ConsoleWindowClass" || class == "CASCADIA_HOSTING_WINDOW_CLASS"
}

/// 操作条黑名单：终端（选词多为看日志，弹条打扰且取词无意义）
/// + 资源管理器/桌面（拖选文件、拖图标会大量误触发）
pub fn is_actionbar_blacklisted(class: &str) -> bool {
    is_terminal_class(class) || class == "CabinetWClass" || class == "Progman"
}

/// 学术预处理（与 Spike 同规则，PDF 读论文场景）：
/// "-\n"+小写字母 → 去连字符拼词；其余换行转空格；压缩连续空白
pub fn preprocess(s: &str) -> String {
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

/// 非学术模式的轻量清理：只折叠空白，不动连字符断行
pub fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 最小 URL 百分号编码（沿用 Spike 实现，避免多引一个依赖）；
/// '/' 等路径敏感字符也会被编码，可直接用于 URL 路径段（如 Lingva）
pub fn percent_encode(s: &str) -> String {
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
