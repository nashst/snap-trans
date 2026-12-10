//! 翻译服务商链：免 Key 默认，自动故障转移。
//! 顺序：DeepSeek（仅开启且配 Key 时，链首）→ Google 网页端点 → Lingva 公共实例
//! （依次轮换）→ MyMemory。单个请求超时 5s；链上每次尝试前检查总预算 8s。
//! 任一成功即返回并标注来源名；全失败把各家错误拼起来返回，浮窗展示。

use std::time::{Duration, Instant};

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

pub async fn translate_chain(text: &str, cfg: &Config) -> Result<Outcome, String> {
    let started = Instant::now();
    let client = reqwest::Client::builder()
        .timeout(PER_REQUEST_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())?;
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
