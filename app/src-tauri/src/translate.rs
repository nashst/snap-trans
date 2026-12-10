//! 翻译服务商链：免 Key 默认，自动故障转移。
//! 顺序：DeepSeek（仅开启且配 Key 时，链首）→ Microsoft（Edge 免 Key）→
//! Google 网页端点 → Lingva 公共实例（依次轮换）→ MyMemory。
//! 单个请求超时 5s；链上每次尝试前检查总预算 8s。
//! 任一成功即返回并标注来源名；全失败把各家错误拼起来返回，
//! 只由主流程打日志，浮窗只显示简短提示（v0.1.1 起）。
//!
//! 网络出口：每次调用按当前配置现建 reqwest Client —— 配置了手动代理就用它，
//! 否则尝试读 Windows 系统代理（见 config::system_proxy_url），再没有就直连。

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::Config;
use crate::winutil::percent_encode;

pub struct Outcome {
    pub text: String,
    /// 来源服务商名，显示在浮窗上（如 "Google"、"Lingva (lingva.ml)"、"DeepSeek"）
    pub provider: String,
}

const PER_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const CHAIN_BUDGET: Duration = Duration::from_secs(8);

/// Lingva 公共实例（开源 Google 翻译前端）。公共实例可用性波动大，所以列多个依次试；
/// 某个实例长期失效时改这份清单即可。
const LINGVA_INSTANCES: [&str; 3] = [
    "lingva.ml",
    "lingva.lunar.icu",
    "lingva.garudalinux.org",
];

/// 按当前配置现建 Client（不缓存：设置里改了代理，下一次翻译立即生效）。
/// 代理优先级：设置里的手动代理 > Windows 系统代理 > 直连；全程静默降级。
fn build_client(cfg: &Config) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder().timeout(PER_REQUEST_TIMEOUT);
    if let Some(proxy_url) = resolve_proxy(cfg) {
        match reqwest::Proxy::all(proxy_url.as_str()) {
            Ok(proxy) => builder = builder.proxy(proxy),
            Err(e) => eprintln!("代理地址无效，已忽略（{proxy_url}）：{e}"),
        }
    }
    builder.build().map_err(|e| e.to_string())
}

fn resolve_proxy(cfg: &Config) -> Option<String> {
    let manual = cfg.proxy_url.trim();
    if !manual.is_empty() {
        // 用户可能只填了 127.0.0.1:7890，补上 scheme 再交给 reqwest
        if manual.contains("://") {
            return Some(manual.to_string());
        }
        return Some(format!("http://{manual}"));
    }
    crate::config::system_proxy_url()
}

pub async fn translate_chain(text: &str, cfg: &Config) -> Result<Outcome, String> {
    let started = Instant::now();
    let client = build_client(cfg)?;
    let target = cfg.target_lang.as_str();
    let mut errors: Vec<String> = Vec::new();

    // DeepSeek：开启且有 Key 才进链，排首位（质量最好，但消耗用户自己的额度）
    if cfg.deepseek_enabled {
        if let Some(key) = cfg.deepseek_key() {
            match deepseek(&client, &key, text, target).await {
                Ok(t) => {
                    return Ok(Outcome {
                        text: t,
                        provider: "DeepSeek".into(),
                    })
                }
                Err(e) => errors.push(format!("DeepSeek: {e}")),
            }
        }
    }

    // Microsoft（Edge 免 Key）：国内网络下通常比 Google 端点可达性好，排免 Key 链首位
    match microsoft(&client, text, target).await {
        Ok(t) => {
            return Ok(Outcome {
                text: t,
                provider: "Microsoft".into(),
            })
        }
        Err(e) => errors.push(format!("Microsoft: {e}")),
    }

    if started.elapsed() > CHAIN_BUDGET {
        return Err(errors.join("；"));
    }

    match google(&client, text, target).await {
        Ok(t) => {
            return Ok(Outcome {
                text: t,
                provider: "Google".into(),
            })
        }
        Err(e) => errors.push(format!("Google: {e}")),
    }

    for instance in LINGVA_INSTANCES {
        if started.elapsed() > CHAIN_BUDGET {
            break;
        }
        match lingva(&client, instance, text, target).await {
            Ok(t) => {
                return Ok(Outcome {
                    text: t,
                    provider: format!("Lingva ({instance})"),
                })
            }
            Err(e) => errors.push(format!("Lingva {instance}: {e}")),
        }
    }

    if started.elapsed() <= CHAIN_BUDGET {
        match mymemory(&client, text, target).await {
            Ok(t) => {
                return Ok(Outcome {
                    text: t,
                    provider: "MyMemory".into(),
                })
            }
            Err(e) => errors.push(format!("MyMemory: {e}")),
        }
    }

    Err(errors.join("；"))
}

/// Microsoft 翻译（Edge 免 Key 流程，与 Edge 浏览器内置翻译同一通道）：
///   1. GET https://edge.microsoft.com/translate/auth → 纯文本 JWT（进程内缓存）
///   2. POST https://api.cognitive.microsofttranslator.com/translate?api-version=3.0&to=<目标>
///      Header Authorization: Bearer <JWT>，body [{"Text":"..."}]，不传 from（自动检测）
/// 返回 [{"translations":[{"text":"..."}]}]，取 [0].translations[0].text。
/// auth + translate 两步合计计入单请求预算（5s）：每一步都按剩余预算设超时；
/// translate 返回 401 时清缓存、刷新 token 重试一次。
async fn microsoft(
    client: &reqwest::Client,
    text: &str,
    target: &str,
) -> Result<String, String> {
    let started = Instant::now();
    // 剩余预算；耗尽即按超时失败处理
    let remaining = |started: Instant| -> Result<Duration, String> {
        PER_REQUEST_TIMEOUT
            .checked_sub(started.elapsed())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| "Microsoft 请求超时".to_string())
    };

    let mut token = microsoft_token(client, remaining(started)?).await?;
    for attempt in 0..2 {
        let (status, body) =
            microsoft_post(client, &token, text, target, remaining(started)?).await?;
        if status == reqwest::StatusCode::UNAUTHORIZED {
            if attempt == 0 {
                // token 被服务端提前失效：清缓存、换新 token 再试一次
                invalidate_ms_token();
                token = microsoft_token(client, remaining(started)?).await?;
                continue;
            }
            return Err("Microsoft 鉴权失败（401）".into());
        }
        if !status.is_success() {
            return Err(format!("Microsoft HTTP {status}"));
        }
        let value: serde_json::Value =
            serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let out = value
            .get(0)
            .and_then(|v| v.get("translations"))
            .and_then(|t| t.get(0))
            .and_then(|t| t.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .trim()
            .to_string();
        if out.is_empty() {
            return Err("Microsoft 返回为空".into());
        }
        return Ok(out);
    }
    Err("Microsoft 鉴权失败".into())
}

/// 发一次 translate 请求，返回（状态码, 响应正文）；401 的判断留给调用方
async fn microsoft_post(
    client: &reqwest::Client,
    token: &str,
    text: &str,
    target: &str,
    budget: Duration,
) -> Result<(reqwest::StatusCode, String), String> {
    let url = format!(
        "https://api.cognitive.microsofttranslator.com/translate?api-version=3.0&to={}",
        microsoft_lang(target)
    );
    let body = serde_json::json!([{ "Text": text }]);
    let resp = client
        .post(url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .timeout(budget)
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    let body = resp.text().await.map_err(|e| e.to_string())?;
    Ok((status, body))
}

/// Microsoft 的语言代码：简体 zh-Hans、繁体 zh-Hant，其余与配置代码一致
fn microsoft_lang(target: &str) -> &str {
    match target {
        "zh-CN" => "zh-Hans",
        "zh-TW" => "zh-Hant",
        other => other,
    }
}

// ---------- Microsoft JWT 缓存 ----------

struct CachedToken {
    token: String,
    /// 过期时刻（Unix 秒，取自 JWT 的 exp 声明）
    expires_at: u64,
}

static MS_TOKEN: OnceLock<Mutex<Option<CachedToken>>> = OnceLock::new();

fn token_cache() -> &'static Mutex<Option<CachedToken>> {
    MS_TOKEN.get_or_init(|| Mutex::new(None))
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn invalidate_ms_token() {
    let mut cache = token_cache().lock().unwrap_or_else(|e| e.into_inner());
    *cache = None;
}

/// 取 token：缓存未过期（留 30 秒余量）直接用，否则去 Edge auth 端点换新的
async fn microsoft_token(
    client: &reqwest::Client,
    budget: Duration,
) -> Result<String, String> {
    {
        let cache = token_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = cache.as_ref() {
            if c.expires_at > now_unix() + 30 {
                return Ok(c.token.clone());
            }
        }
    }
    let token = client
        .get("https://edge.microsoft.com/translate/auth")
        .timeout(budget)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();
    if token.is_empty() {
        return Err("Microsoft auth 返回空 token".into());
    }
    // exp 解析不出就按 8 分钟缓存（Edge token 名义有效期约 10 分钟）
    let expires_at = jwt_exp(&token).unwrap_or_else(|| now_unix() + 480);
    let mut cache = token_cache().lock().unwrap_or_else(|e| e.into_inner());
    *cache = Some(CachedToken {
        token: token.clone(),
        expires_at,
    });
    Ok(token)
}

/// 从 JWT 的 payload 段解析 exp（Unix 秒）；解析不出返回 None
fn jwt_exp(token: &str) -> Option<u64> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64url_decode(payload)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.get("exp").and_then(|v| v.as_u64())
}

/// 无填充 base64url 解码（JWT 专用；手写以免为小功能引依赖）
fn base64url_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a') as u32 + 26),
            b'0'..=b'9' => Some((c - b'0') as u32 + 52),
            b'-' => Some(62),
            b'_' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = s.bytes().filter(|&c| c != b'=').collect();
    if bytes.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n: u32 = 0;
        let mut count = 0usize;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
            count += 1;
        }
        if count >= 2 {
            out.push((n >> 16) as u8);
        }
        if count >= 3 {
            out.push((n >> 8) as u8);
        }
        if count >= 4 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// Google 网页端点（gtx）：与 Spike 同一接口，tl 改为配置的目标语言。
/// 返回 JSON 形如 [[["译文","原文",...],...],...]，取 [0] 各段 [0] 拼接。
async fn google(
    client: &reqwest::Client,
    text: &str,
    target: &str,
) -> Result<String, String> {
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={target}&dt=t&q={}",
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

/// Lingva：GET https://<instance>/api/v1/<源语言>/<目标语言>/<URL 编码文本>
/// 源语言用 auto 自动检测；返回 {"translation": "..."}
async fn lingva(
    client: &reqwest::Client,
    instance: &str,
    text: &str,
    target: &str,
) -> Result<String, String> {
    let url = format!(
        "https://{instance}/api/v1/auto/{}/{}",
        lingva_lang(target),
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
    let out = value
        .get("translation")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    if out.is_empty() {
        Err("接口返回为空".into())
    } else {
        Ok(out)
    }
}

/// Lingva 的语言代码与 Google 略有差异：简体中文是 zh、繁中是 zh_Hant
fn lingva_lang(target: &str) -> &str {
    match target {
        "zh-CN" => "zh",
        "zh-TW" => "zh_Hant",
        other => other,
    }
}

/// MyMemory：GET https://api.mymemory.translated.net/get?q=..&langpair=<源>|<目标>
/// 限制（实测/文档）：langpair 必须给源语言；autodetect 是其支持的特殊值，
/// 但识别质量不稳定，所以先 autodetect、失败再用 en 兜底
/// （本工具主要场景是英→中，en 兜底命中率可接受）。免费额度有限（约 1000 词/天/IP），只放链尾。
async fn mymemory(
    client: &reqwest::Client,
    text: &str,
    target: &str,
) -> Result<String, String> {
    let mut last_err = String::new();
    for pair in [format!("autodetect|{target}"), format!("en|{target}")] {
        let url = format!(
            "https://api.mymemory.translated.net/get?q={}&langpair={pair}",
            percent_encode(text)
        );
        let result: Result<serde_json::Value, String> = async {
            client
                .get(url)
                .send()
                .await
                .map_err(|e| e.to_string())?
                .error_for_status()
                .map_err(|e| e.to_string())?
                .json()
                .await
                .map_err(|e| e.to_string())
        }
        .await;
        match result {
            Ok(value) => {
                // responseStatus 为 "200" 才算成功（无效语言对会回 403 文案在 translatedText 里）
                let status = value
                    .get("responseStatus")
                    .and_then(|v| v.as_str().map(|s| s.to_string()).or_else(|| v.as_i64().map(|n| n.to_string())))
                    .unwrap_or_default();
                let out = value
                    .get("responseData")
                    .and_then(|d| d.get("translatedText"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if status == "200" && !out.is_empty() {
                    return Ok(out);
                }
                last_err = format!("状态 {status}");
            }
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

/// DeepSeek（OpenAI 兼容）：POST https://api.deepseek.com/chat/completions
/// model = deepseek-chat，system prompt 给翻译指令、只输出译文
async fn deepseek(
    client: &reqwest::Client,
    key: &str,
    text: &str,
    target: &str,
) -> Result<String, String> {
    let body = serde_json::json!({
        "model": "deepseek-chat",
        "messages": [
            {
                "role": "system",
                "content": format!(
                    "You are a professional translator. Translate the user's text into {}. Output only the translation, without any explanation or quotation marks.",
                    language_name(target)
                )
            },
            { "role": "user", "content": text }
        ],
        "stream": false
    });
    let value: serde_json::Value = client
        .post("https://api.deepseek.com/chat/completions")
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let out = value
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    if out.is_empty() {
        Err("DeepSeek 返回为空".into())
    } else {
        Ok(out)
    }
}

/// 目标语言的人类可读名（给 DeepSeek 的 prompt 用；未知代码原样返回）
fn language_name(code: &str) -> &str {
    match code {
        "zh-CN" => "Simplified Chinese",
        "zh-TW" => "Traditional Chinese",
        "en" => "English",
        "ja" => "Japanese",
        "ko" => "Korean",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "ru" => "Russian",
        other => other,
    }
}
