//! 配置：%APPDATA%\SnapTrans\config.json（serde_json），启动加载、保存即生效。
//! DeepSeek API Key 不落明文：写入前用 Windows DPAPI（CryptProtectData，当前用户范围）
//! 加密，密文 base64 后存 deepseek_key_enc；解密失败/读不到一律按「未配置」处理。

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

/// Tauri 托管的全局状态
pub struct AppState {
    pub config: Arc<Mutex<Config>>,
}

impl AppState {
    /// 取配置锁；若锁被毒化（某线程持锁时 panic）也恢复数据而不是连锁 panic
    pub fn config(&self) -> MutexGuard<'_, Config> {
        self.config.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    /// 目标语言代码（zh-CN / en / ja / ko / fr / de / es / ru / zh-TW）
    pub target_lang: String,
    /// 学术模式（PDF 断行/连字符预处理），默认开
    #[serde(default = "default_true")]
    pub academic_mode: bool,
    /// 鼠标选词操作条开关，默认开（方案要求可单独关）
    #[serde(default = "default_true")]
    pub mouse_mode: bool,
    /// DeepSeek 开关，默认关；开启且配了 Key 时排服务商链首位
    #[serde(default)]
    pub deepseek_enabled: bool,
    /// DeepSeek Key 的 DPAPI 密文（base64），永不存明文
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deepseek_key_enc: Option<String>,
    /// 开机自启（HKCU Run），默认关
    #[serde(default)]
    pub autostart: bool,
}

fn default_true() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Config {
            target_lang: "zh-CN".into(),
            academic_mode: true,
            mouse_mode: true,
            deepseek_enabled: false,
            deepseek_key_enc: None,
            autostart: false,
        }
    }
}

/// 设置窗口用的视图模型：Key 以明文回填到密码框（仅本机 WebView 内展示），
/// 用户保存时再走 set_deepseek_key 重新加密；留空保存 = 清除 Key。
#[derive(Serialize)]
pub struct SettingsView {
    pub target_lang: String,
    pub academic_mode: bool,
    pub mouse_mode: bool,
    pub deepseek_enabled: bool,
    pub deepseek_key: String,
    pub autostart: bool,
}

impl Config {
    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("SnapTrans").join("config.json")
    }

    /// 启动加载；文件缺失/损坏都回落默认值，不阻塞启动
    pub fn load() -> Config {
        let path = Self::config_path();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<Config>(&text) {
                if cfg.target_lang.is_empty() {
                    cfg.target_lang = "zh-CN".into();
                }
                return cfg;
            }
        }
        Config::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| e.to_string())
    }

    /// 解密出 DeepSeek Key 明文；任何一步失败都返回 None（按未配置处理）
    pub fn deepseek_key(&self) -> Option<String> {
        let enc = self.deepseek_key_enc.as_ref()?;
        let cipher = base64_decode(enc)?;
        let plain = dpapi_unprotect(&cipher)?;
        String::from_utf8(plain).ok().filter(|s| !s.is_empty())
    }

    /// 设置/清除 DeepSeek Key（空串 = 清除）。DPAPI 不可用时不存，避免明文落盘
    pub fn set_deepseek_key(&mut self, plain: &str) {
        let plain = plain.trim();
        if plain.is_empty() {
            self.deepseek_key_enc = None;
            return;
        }
        self.deepseek_key_enc = dpapi_protect(plain.as_bytes()).map(|c| base64_encode(&c));
    }

    pub fn to_view(&self) -> SettingsView {
        SettingsView {
            target_lang: self.target_lang.clone(),
            academic_mode: self.academic_mode,
            mouse_mode: self.mouse_mode,
            deepseek_enabled: self.deepseek_enabled,
            deepseek_key: self.deepseek_key().unwrap_or_default(),
            autostart: self.autostart,
        }
    }
}

/// 开机自启：写/删 HKCU\Software\Microsoft\Windows\CurrentVersion\Run\SnapTrans
/// 用 windows crate 的注册表 API，不额外引 winreg
#[cfg(windows)]
pub fn apply_autostart(enable: bool) -> Result<(), String> {
    unsafe {
        use windows::core::w;
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows::Win32::System::Registry::{
            RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
            HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ,
        };
        let mut hkey = HKEY::default();
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if rc != ERROR_SUCCESS {
            return Err(format!("打开注册表 Run 键失败（{rc:?}）"));
        }
        let result = if enable {
            match std::env::current_exe() {
                Ok(exe) => {
                    let value = format!("\"{}\"", exe.display());
                    let wide: Vec<u16> =
                        value.encode_utf16().chain(std::iter::once(0)).collect();
                    let bytes = std::slice::from_raw_parts(
                        wide.as_ptr() as *const u8,
                        wide.len() * 2,
                    );
                    let rc = RegSetValueExW(hkey, w!("SnapTrans"), 0, REG_SZ, Some(bytes));
                    if rc == ERROR_SUCCESS {
                        Ok(())
                    } else {
                        Err(format!("写入自启项失败（{rc:?}）"))
                    }
                }
                Err(e) => Err(e.to_string()),
            }
        } else {
            let rc = RegDeleteValueW(hkey, w!("SnapTrans"));
            // 本来就没有这一项也算成功（幂等）
            if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(format!("删除自启项失败（{rc:?}）"))
            }
        };
        let _ = RegCloseKey(hkey);
        result
    }
}

#[cfg(not(windows))]
pub fn apply_autostart(_enable: bool) -> Result<(), String> {
    Ok(())
}

// ---------- DPAPI（当前用户范围加解密） ----------

#[cfg(windows)]
fn dpapi_protect(data: &[u8]) -> Option<Vec<u8>> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPTOAPI_BLOB};
    unsafe {
        let in_blob = CRYPTOAPI_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPTOAPI_BLOB::default();
        // dwFlags = 0x1 即 CRYPTPROTECT_UI_FORBIDDEN：禁止系统弹任何确认 UI
        CryptProtectData(
            &in_blob,
            PCWSTR::null(),
            None,
            None,
            None,
            1,
            &mut out_blob,
        )
        .ok()?;
        if out_blob.pbData.is_null() {
            return None;
        }
        let out =
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(out_blob.pbData as *mut std::ffi::c_void));
        Some(out)
    }
}

#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPTOAPI_BLOB};
    unsafe {
        let in_blob = CRYPTOAPI_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPTOAPI_BLOB::default();
        CryptUnprotectData(
            &in_blob,
            None, // pszdatadescr 输出指针，不需要
            None,
            None,
            None,
            1, // CRYPTPROTECT_UI_FORBIDDEN
            &mut out_blob,
        )
        .ok()?;
        if out_blob.pbData.is_null() {
            return None;
        }
        let out =
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(out_blob.pbData as *mut std::ffi::c_void));
        Some(out)
    }
}

#[cfg(not(windows))]
fn dpapi_protect(_data: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(not(windows))]
fn dpapi_unprotect(_data: &[u8]) -> Option<Vec<u8>> {
    None
}

// ---------- base64（标准字母表，带填充；手写以免多引依赖） ----------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a') as u32 + 26),
            b'0'..=b'9' => Some((c - b'0') as u32 + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().filter(|&&c| c == b'=').count();
        let mut n: u32 = 0;
        for (i, &c) in chunk.iter().enumerate() {
            let v = if c == b'=' { 0 } else { val(c)? };
            n |= v << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}
