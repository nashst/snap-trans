//! 鼠标选词：WH_MOUSE_LL 低级钩子检测「拖动选区 / 双击选词」，
//! 命中后在抬起位置旁显示迷你操作条（只有「译」按钮），点它才真正取词翻译。
//!
//! 架构（三条线程，钩子回调保持极轻）：
//!   1. 钩子线程：装 WH_MOUSE_LL + WH_KEYBOARD_LL（只为 Esc 关操作条），
//!      跑自己的消息循环。回调只做三件事：过滤注入事件、记录按下坐标/时刻、
//!      把判定结果发进 channel —— 任何重活（查窗口类名、动窗口）都不在回调里做，
//!      因为低级钩子回调超时（约 300ms）会被系统静默摘除。
//!   2. 处理线程：收 channel 事件，做黑名单/自家进程判定、操作条的显隐与定位、
//!      4 秒无操作自动收起、「点别处收起」的判定都在这里。
//!   3. 看门狗线程：每 20 秒探活钩子线程（线程存活标记 + PostThreadMessageW(WM_NULL)
//!      是否成功）；发现线程已死或钩子句柄丢失就重装。
//!      已知局限：若系统因回调超时静默摘钩但线程仍活着，探活测不出来 ——
//!      对策是回调本身足够轻（只写原子变量 + try_lock 发送），把超时概率压到极低；
//!      真遇到了重启应用即恢复。此局限在 README-v01.md 有记录。
//!
//! 防误触守卫（方案 §4.2 / §9）：
//!   - flags 带 LLMHF_INJECTED / LLKHF_INJECTED 的注入事件一律忽略
//!     （这也避免我们自己剪贴板取词时的 SendInput 自我触发）；
//!   - 拖动位移阈值 8px、时长 40ms–5s，双击选词单独识别（WM_LBUTTONDBLCLK）；
//!   - 目标窗口黑名单：终端（ConsoleWindowClass / CASCADIA_HOSTING_WINDOW_CLASS）、
//!     资源管理器（CabinetWClass）、桌面（Progman）；
//!   - 前台是本进程窗口（设置/浮窗）时不弹条。

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::config::AppState;
use crate::winutil::{self, Pt};

/// 拖选判定阈值：位移 > 8px 且时长在 [40ms, 5s] 内
const DRAG_MIN_PX: i32 = 8;
const DRAG_MIN_MS: u32 = 40;
const DRAG_MAX_MS: u32 = 5000;
/// 操作条无操作自动收起
const BAR_AUTOHIDE: Duration = Duration::from_secs(4);
/// 看门狗探活间隔
const WATCHDOG_INTERVAL: Duration = Duration::from_secs(20);

static APP: OnceLock<AppHandle> = OnceLock::new();
static SENDER: OnceLock<Mutex<Option<mpsc::Sender<MouseEvt>>>> = OnceLock::new();
static RUNNING: AtomicBool = AtomicBool::new(false);
static THREAD_ALIVE: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static MOUSE_HOOK: AtomicUsize = AtomicUsize::new(0);
static KB_HOOK: AtomicUsize = AtomicUsize::new(0);

// 钩子回调记录的左键按下点（回调写、回调读，无锁）
static DOWN_X: AtomicI32 = AtomicI32::new(0);
static DOWN_Y: AtomicI32 = AtomicI32::new(0);
static DOWN_TICK: AtomicU32 = AtomicU32::new(0);

// 操作条状态（处理线程维护；hide_actionbar 也会写 VISIBLE）
static BAR_VISIBLE: AtomicBool = AtomicBool::new(false);
static BAR_X: AtomicI32 = AtomicI32::new(0);
static BAR_Y: AtomicI32 = AtomicI32::new(0);
static BAR_W: AtomicI32 = AtomicI32::new(0);
static BAR_H: AtomicI32 = AtomicI32::new(0);

#[derive(Clone, Copy)]
enum MouseEvt {
    /// 拖动选区完成（值为抬起点）
    DragSelect(Pt),
    /// 双击选词（值为双击点）
    DoubleClick(Pt),
    /// 任意真实左键按下（用于「点别处收起操作条」判定）
    ButtonDown(Pt),
    /// Esc 按下（关操作条/浮窗）
    Escape,
}

/// 启动钩子全套（幂等：已在跑则直接返回）。设置里关→开也走这里。
pub fn start(app: AppHandle) {
    if APP.get().is_none() {
        let _ = APP.set(app.clone());
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (tx, rx) = mpsc::channel::<MouseEvt>();
    let cell = SENDER.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = cell.lock() {
        *guard = Some(tx);
    }
    install_hook_thread();
    let app2 = app.clone();
    std::thread::spawn(move || processing_loop(app2, rx));
    std::thread::spawn(watchdog_loop);
}

/// 停止：摘钩子、给钩子线程发 WM_QUIT、断开 channel（处理线程随之退出）、收操作条
pub fn stop() {
    RUNNING.store(false, Ordering::SeqCst);
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::HHOOK;
        use windows::Win32::UI::WindowsAndMessaging::{
            PostThreadMessageW, UnhookWindowsHookEx, WM_QUIT,
        };
        for slot in [&MOUSE_HOOK, &KB_HOOK] {
            let h = slot.swap(0, Ordering::SeqCst);
            if h != 0 {
                let _ = UnhookWindowsHookEx(HHOOK(h as *mut std::ffi::c_void));
            }
        }
        let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
        if tid != 0 {
            let _ = PostThreadMessageW(
                tid,
                WM_QUIT,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    }
    if let Some(cell) = SENDER.get() {
        if let Ok(mut guard) = cell.lock() {
            *guard = None; // Sender drop → 处理线程 recv 返回 Disconnected 后退出
        }
    }
    if let Some(app) = APP.get() {
        hide_actionbar(app);
    }
}

/// 收起操作条（所有收起路径的唯一出口，保证状态一致）
pub fn hide_actionbar(app: &AppHandle) {
    if BAR_VISIBLE.swap(false, Ordering::SeqCst) {
        if let Some(win) = app.get_webview_window("actionbar") {
            let _ = win.hide();
        }
    }
}

fn send_event(evt: MouseEvt) {
    // 钩子回调里调用：只能 try_lock，拿不到就丢事件，绝不阻塞回调
    if let Some(cell) = SENDER.get() {
        if let Ok(guard) = cell.try_lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(evt);
            }
        }
    }
}

// ---------- 钩子线程 ----------

fn install_hook_thread() {
    if THREAD_ALIVE.load(Ordering::SeqCst) {
        return; // 防重复安装（start 与看门狗共用此入口）
    }
    std::thread::spawn(hook_thread_main);
}

#[cfg(windows)]
fn hook_thread_main() {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage, MSG,
        WH_KEYBOARD_LL, WH_MOUSE_LL,
    };
    unsafe {
        HOOK_THREAD_ID.store(GetCurrentThreadId(), Ordering::SeqCst);
        // 低级钩子的回调在本进程内，hMod 给本 exe 的模块句柄
        let hmod = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
        let hinst = HINSTANCE(hmod.0);
        match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(hinst), 0) {
            Ok(h) => MOUSE_HOOK.store(h.0 as usize, Ordering::SeqCst),
            Err(_) => return, // 装不上就退出，看门狗会重试
        }
        match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(hinst), 0) {
            Ok(h) => KB_HOOK.store(h.0 as usize, Ordering::SeqCst),
            Err(_) => {} // 键盘钩子只是 Esc 补充，失败不影响主功能
        }
        THREAD_ALIVE.store(true, Ordering::SeqCst);
        // 低级钩子必须有消息循环才能收到回调
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        THREAD_ALIVE.store(false, Ordering::SeqCst);
        MOUSE_HOOK.store(0, Ordering::SeqCst);
        KB_HOOK.store(0, Ordering::SeqCst);
    }
}

#[cfg(not(windows))]
fn hook_thread_main() {}

/// 鼠标钩子回调：只记录与转发，不做任何重活（见模块头注释）
#[cfg(windows)]
unsafe extern "system" fn mouse_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, LLMHF_INJECTED, MSLLHOOKSTRUCT, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
        WM_LBUTTONUP,
    };
    if code >= 0 {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        if info.flags & LLMHF_INJECTED == 0 {
            let pt = Pt {
                x: info.pt.x,
                y: info.pt.y,
            };
            match wparam.0 as u32 {
                WM_LBUTTONDOWN => {
                    DOWN_X.store(pt.x, Ordering::SeqCst);
                    DOWN_Y.store(pt.y, Ordering::SeqCst);
                    DOWN_TICK.store(info.time, Ordering::SeqCst);
                    send_event(MouseEvt::ButtonDown(pt));
                }
                WM_LBUTTONDBLCLK => {
                    send_event(MouseEvt::DoubleClick(pt));
                }
                WM_LBUTTONUP => {
                    let dx = (pt.x - DOWN_X.load(Ordering::SeqCst)).abs();
                    let dy = (pt.y - DOWN_Y.load(Ordering::SeqCst)).abs();
                    let dt = info
                        .time
                        .wrapping_sub(DOWN_TICK.load(Ordering::SeqCst));
                    if dx.max(dy) > DRAG_MIN_PX
                        && dt >= DRAG_MIN_MS
                        && dt <= DRAG_MAX_MS
                    {
                        send_event(MouseEvt::DragSelect(pt));
                    }
                }
                _ => {}
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 键盘钩子回调：只看 Esc（关操作条/浮窗），其余一律放行不记录
#[cfg(windows)]
unsafe extern "system" fn keyboard_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED, WM_KEYDOWN, WM_SYSKEYDOWN,
    };
    if code >= 0 {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let msg = wparam.0 as u32;
        if info.flags & LLKHF_INJECTED == 0
            && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN)
            && info.vkCode == VK_ESCAPE.0 as u32
        {
            send_event(MouseEvt::Escape);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

// ---------- 看门狗 ----------

fn watchdog_loop() {
    loop {
        std::thread::sleep(WATCHDOG_INTERVAL);
        if !RUNNING.load(Ordering::SeqCst) {
            return;
        }
        let alive = THREAD_ALIVE.load(Ordering::SeqCst)
            && MOUSE_HOOK.load(Ordering::SeqCst) != 0;
        if alive && hook_thread_reachable() {
            continue;
        }
        // 线程已死或消息循环无响应：清状态后重装
        THREAD_ALIVE.store(false, Ordering::SeqCst);
        install_hook_thread();
    }
}

#[cfg(windows)]
fn hook_thread_reachable() -> bool {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_NULL};
    let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
    if tid == 0 {
        return false;
    }
    unsafe { PostThreadMessageW(tid, WM_NULL, WPARAM(0), LPARAM(0)).is_ok() }
}

#[cfg(not(windows))]
fn hook_thread_reachable() -> bool {
    true
}

// ---------- 处理线程 ----------

fn processing_loop(app: AppHandle, rx: mpsc::Receiver<MouseEvt>) {
    let mut bar_shown_at: Option<Instant> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(400)) {
            Ok(MouseEvt::DragSelect(pt)) | Ok(MouseEvt::DoubleClick(pt)) => {
                if maybe_show_actionbar(&app, pt) {
                    bar_shown_at = Some(Instant::now());
                }
            }
            Ok(MouseEvt::ButtonDown(pt)) => {
                // 点在操作条外 → 收起；点在条上不处理（按钮 click 事件会接手）
                if BAR_VISIBLE.load(Ordering::SeqCst) && !point_in_bar(pt) {
                    hide_actionbar(&app);
                    bar_shown_at = None;
                }
            }
            Ok(MouseEvt::Escape) => {
                hide_actionbar(&app);
                bar_shown_at = None;
                if let Some(popup) = app.get_webview_window("popup") {
                    let _ = popup.hide();
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if BAR_VISIBLE.load(Ordering::SeqCst)
                    && bar_shown_at.map_or(false, |t| t.elapsed() > BAR_AUTOHIDE)
                {
                    hide_actionbar(&app);
                    bar_shown_at = None;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn point_in_bar(pt: Pt) -> bool {
    let (x, y, w, h) = (
        BAR_X.load(Ordering::SeqCst),
        BAR_Y.load(Ordering::SeqCst),
        BAR_W.load(Ordering::SeqCst),
        BAR_H.load(Ordering::SeqCst),
    );
    w > 0 && pt.x >= x && pt.x < x + w && pt.y >= y && pt.y < y + h
}

/// 判定守卫全过才显示操作条；返回是否真的显示了
fn maybe_show_actionbar(app: &AppHandle, pt: Pt) -> bool {
    {
        let state = app.state::<AppState>();
        if !state.config().mouse_mode {
            return false;
        }
    }
    if winutil::foreground_is_own_process() {
        return false;
    }
    if let Some(class) = winutil::foreground_class() {
        if winutil::is_actionbar_blacklisted(&class) {
            return false;
        }
    }
    let Some(win) = app.get_webview_window("actionbar") else {
        return false;
    };
    winutil::position_near(&win, pt, 10, 14);
    let _ = win.show();
    // 记录实际位置/尺寸供「点别处」判定；取不到时用请求值兜底（40x30 逻辑尺寸近似）
    match (win.outer_position(), win.outer_size()) {
        (Ok(pos), Ok(size)) => {
            BAR_X.store(pos.x, Ordering::SeqCst);
            BAR_Y.store(pos.y, Ordering::SeqCst);
            BAR_W.store(size.width as i32, Ordering::SeqCst);
            BAR_H.store(size.height as i32, Ordering::SeqCst);
        }
        _ => {
            BAR_X.store(pt.x + 10, Ordering::SeqCst);
            BAR_Y.store(pt.y + 14, Ordering::SeqCst);
            BAR_W.store(48, Ordering::SeqCst);
            BAR_H.store(36, Ordering::SeqCst);
        }
    }
    BAR_VISIBLE.store(true, Ordering::SeqCst);
    true
}
