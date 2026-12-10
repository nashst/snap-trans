// SnapTrans v0.1 — 轻量划词翻译（Tauri 2）
//
// 功能全景（方案 v1.1 的 v0.1 范围）：
//   托盘常驻（右键菜单：设置/退出，左键无动作）
//   双触发：快捷键 Ctrl+Alt+T + 鼠标选词操作条（mouse_hook 模块）
//   两级取词：UI Automation → 剪贴板兜底（capture 模块）
//   服务商链：DeepSeek（可选，默认关）→ Microsoft → Google → Lingva → MyMemory（translate 模块）
//   学术预处理、设置窗口、开机自启（config 模块）
//   Ctrl+Alt+Q 快速退出（沿用 Spike 的习惯）
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod config;
mod mouse_hook;
mod translate;
mod winutil;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_global_shortcut::{
    Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState,
};

use config::{AppState, Config, SettingsView};

/// 单次翻译请求序号：连续触发时旧结果不得覆盖新结果（借鉴 C# 版 Spike 的代次校验）
static REQUEST_SEQ: AtomicU64 = AtomicU64::new(0);

/// 一次翻译的文本上限（字符数）：超长选区多半是误选整页，截断保护各服务商的 URL/额度
const MAX_TEXT_CHARS: usize = 2000;

/// 发给前端浮窗的事件 payload（事件名 "translation"，只发 popup 窗口）
#[derive(Clone, Serialize)]
struct TranslationPayload {
    source: String,
    target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    /// 错误下方的小字提示（如检查网络/填代理）；仅翻译失败时带
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
}

fn main() {
    let translate_shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyT);
    let exit_shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyQ);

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
        .invoke_handler(tauri::generate_handler![
            copy_text,
            close_popup,
            popup_drag,
            get_settings,
            save_settings,
            translate_from_actionbar,
            dismiss_actionbar
        ])
        .on_window_event(|window, event| {
            match window.label() {
                // 设置窗口点 × 只是隐藏（应用是托盘常驻形态，没有「主窗口关闭即退出」）
                "settings" => {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
                // 浮窗失焦自动收起（v0.1.1）：浮窗 show 后会主动 set_focus，
                // 因此 Focused(false) 只会在用户点到别的应用时触发，不会误关
                "popup" => {
                    if let WindowEvent::Focused(false) = event {
                        let _ = window.hide();
                    }
                }
                _ => {}
            }
        })
        .setup(move |app| {
            let cfg = Config::load();
            let mouse_mode = cfg.mouse_mode;
            app.manage(AppState {
                config: Arc::new(Mutex::new(cfg)),
            });
            app.global_shortcut().register(translate_shortcut)?;
            app.global_shortcut().register(exit_shortcut)?;
            build_tray(app.handle())?;
            if mouse_mode {
                mouse_hook::start(app.handle().clone());
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("SnapTrans 启动失败");
}

/// 托盘：图标 + 右键菜单（设置 / 退出）；左键单击无动作
/// （show_menu_on_left_click(false)：菜单只在右键时出，左键点击不触发任何行为）
fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let settings_item = MenuItem::with_id(app, "settings", "设置", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &settings_item,
            &PredefinedMenuItem::separator(app)?,
            &quit_item,
        ],
    )?;
    let mut builder = TrayIconBuilder::with_id("main")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("SnapTrans")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "settings" => open_settings(app),
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn open_settings(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        // 通知设置页按当前配置刷新表单（窗口是隐藏复用，不重新加载页面）
        let _ = app.emit_to("settings", "refresh-settings", ());
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/// 一次完整的划词翻译流程（快捷键与操作条共用）：
/// 取词 → 预处理 → 定位并显示浮窗 → 翻译 → 更新浮窗
pub(crate) async fn run_translate(app: AppHandle) {
    let seq = REQUEST_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let cfg = app.state::<AppState>().config().clone();

    mouse_hook::hide_actionbar(&app);

    // 取词含 COM 调用与 120ms 阻塞等待，放阻塞线程池执行
    let raw = tauri::async_runtime::spawn_blocking(capture::capture_selection)
        .await
        .unwrap_or_default();
    let cleaned = if cfg.academic_mode {
        winutil::preprocess(&raw)
    } else {
        winutil::collapse_ws(&raw)
    };
    let text: String = cleaned.chars().take(MAX_TEXT_CHARS).collect();

    let Some(win) = app.get_webview_window("popup") else {
        return;
    };
    if let Some(pt) = winutil::cursor_pos() {
        winutil::position_near(&win, pt, 12, 16);
    }
    // v0.1.1：show 后主动 set_focus —— 取词已在前面完成，不影响 UIA/剪贴板；
    // 浮窗拿到焦点后 Esc（前端 keydown）与失焦自动收起（on_window_event）才可靠生效
    let _ = win.show();
    let _ = win.set_focus();

    if text.is_empty() {
        emit_payload(
            &app,
            seq,
            TranslationPayload {
                source: String::new(),
                target: String::new(),
                provider: None,
                error: Some(
                    "未取到选中文本（选区为空，或当前是终端窗口、剪贴板兜底已按黑名单跳过）"
                        .into(),
                ),
                hint: None,
            },
        );
        return;
    }

    emit_payload(
        &app,
        seq,
        TranslationPayload {
            source: text.clone(),
            target: "翻译中…".into(),
            provider: None,
            error: None,
            hint: None,
        },
    );

    match translate::translate_chain(&text, &cfg).await {
        Ok(out) => emit_payload(
            &app,
            seq,
            TranslationPayload {
                source: text,
                target: out.text,
                provider: Some(out.provider),
                error: None,
                hint: None,
            },
        ),
        Err(e) => {
            // 各服务商的原始错误（含端点 URL）只打日志，不再整段贴到浮窗上
            eprintln!("翻译失败，各服务商错误详情：{e}");
            emit_payload(
                &app,
                seq,
                TranslationPayload {
                    source: text,
                    target: String::new(),
                    provider: None,
                    error: Some("翻译失败：所有服务商暂时不可用".into()),
                    hint: Some("请检查网络连接，或在「设置」中填写代理后重试".into()),
                },
            );
        }
    }
}

/// 发送浮窗事件，带代次校验：已被更新的请求取代时直接丢弃
fn emit_payload(app: &AppHandle, seq: u64, payload: TranslationPayload) {
    if REQUEST_SEQ.load(Ordering::SeqCst) != seq {
        return;
    }
    let _ = app.emit_to("popup", "translation", payload);
}

// ---------- 前端命令 ----------

/// 复制译文（走 arboard 而不是 WebView 的 navigator.clipboard：
/// 浮窗不抢焦点时后者常被浏览器策略拒绝）
#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_text(text).map_err(|e| e.to_string())
}

/// 关闭浮窗（前端 × 按钮 / Esc 走这里）：前端不再直接用 Tauri JS 的 window API，
/// 其 hide() 在权限/焦点不满足时静默失败，正是 v0.1 浮窗「关不掉」的根因
#[tauri::command]
fn close_popup(app: AppHandle) {
    if let Some(win) = app.get_webview_window("popup") {
        let _ = win.hide();
    }
}

/// 拖动浮窗（前端标题区 mousedown 时调用；同样绕开 JS window API 的 startDragging）
#[tauri::command]
fn popup_drag(app: AppHandle) {
    if let Some(win) = app.get_webview_window("popup") {
        let _ = win.start_dragging();
    }
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> SettingsView {
    state.config().to_view()
}

/// 保存设置：落盘 + 自启注册表立即生效 + 鼠标模式开关变化时启停钩子
#[tauri::command]
fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    target_lang: String,
    academic_mode: bool,
    mouse_mode: bool,
    deepseek_enabled: bool,
    deepseek_key: String,
    autostart: bool,
    proxy_url: String,
) -> Result<(), String> {
    let prev_mouse;
    {
        let mut cfg = state.config();
        prev_mouse = cfg.mouse_mode;
        cfg.target_lang = target_lang;
        cfg.academic_mode = academic_mode;
        cfg.mouse_mode = mouse_mode;
        cfg.deepseek_enabled = deepseek_enabled;
        cfg.set_deepseek_key(&deepseek_key);
        cfg.autostart = autostart;
        cfg.proxy_url = proxy_url.trim().to_string();
        cfg.save()?;
    }
    config::apply_autostart(autostart)?;
    if mouse_mode != prev_mouse {
        if mouse_mode {
            mouse_hook::start(app);
        } else {
            mouse_hook::stop();
        }
    }
    Ok(())
}

/// 操作条「译」按钮：收起操作条并走统一翻译流程
/// （此刻焦点仍在源应用 —— 操作条窗口设了 focusable=false —— UIA/剪贴板取词都有效）
#[tauri::command]
fn translate_from_actionbar(app: AppHandle) {
    mouse_hook::hide_actionbar(&app);
    tauri::async_runtime::spawn(async move {
        run_translate(app).await;
    });
}

#[tauri::command]
fn dismiss_actionbar(app: AppHandle) {
    mouse_hook::hide_actionbar(&app);
}
