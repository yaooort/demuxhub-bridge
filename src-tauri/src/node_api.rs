use crate::config::AppConfig;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
struct Envelope<T> {
    success: bool,
    message: Option<String>,
    data: Option<T>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FrpSettings {
    pub enabled: bool,
    pub server_addr: String,
    pub quic_port: u16,
    pub tcp_port: u16,
    pub token: String,
    pub host: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LocalNodeInfo {
    pub suffix: String,
    pub channel_id: i64,
    pub bridge_token: String,
    pub models: Option<String>,
    pub api_base: Option<String>,
    pub online: Option<bool>,
    pub frp: Option<FrpSettings>,
}

fn explain_http_error(status: reqwest::StatusCode, text: &str) -> String {
    let lower = text.to_lowercase();
    if status.as_u16() == 401 || lower.contains("unauthorized") {
        return format!(
            "鉴权失败 HTTP {status}。请到控制台「安全与访问」复制【用户 Access Token】（不是 sk- API Key），粘贴后再上线。\n服务器返回: {text}"
        );
    }
    if status.as_u16() == 404 {
        return format!("接口不存在 HTTP 404，请确认 API Base 为 https://api.demuxhub.com（不要带 /u/.../v1）。\n{text}");
    }
    format!("开通节点失败 HTTP {status}: {text}")
}

pub fn fetch_or_create_node(cfg: &AppConfig) -> Result<LocalNodeInfo, String> {
    if cfg.access_token.trim().is_empty() {
        return Err("请填写 DemuxHUB 用户 Access Token，用于自动开通本地节点".into());
    }
    let token = cfg.access_token.trim();
    if token.starts_with("sk-") {
        return Err(
            "检测到 sk- 开头，这是 API Key，不能用来开通节点。请改用控制台「安全与访问」里的 Access Token。"
                .into(),
        );
    }
    let mut cfg = cfg.clone();
    cfg.normalize();
    let base = cfg.api_base.trim_end_matches('/');
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("{base}/api/local_node/me");
    let resp = client
        .get(&url)
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .map_err(|e| format!("请求节点失败 ({url}): {e}"))?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(explain_http_error(status, &text));
    }
    let env: Envelope<LocalNodeInfo> =
        serde_json::from_str(&text).map_err(|e| format!("解析节点响应失败: {e}; {text}"))?;
    if !env.success {
        return Err(env.message.unwrap_or_else(|| "开通节点失败".into()));
    }
    env.data.ok_or_else(|| "节点数据为空".into())
}

pub fn fetch_frp_bootstrap(cfg: &AppConfig) -> Result<Option<FrpSettings>, String> {
    let channel_id = match cfg.channel_id {
        Some(id) if id > 0 => id,
        _ => return Ok(None),
    };
    if cfg.bridge_token.trim().is_empty() {
        return Ok(None);
    }
    let mut cfg = cfg.clone();
    cfg.normalize();
    let base = cfg.api_base.trim_end_matches('/');
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!(
        "{base}/api/bridge/frp/bootstrap?channel_id={channel_id}&token={}",
        urlencoding::encode(cfg.bridge_token.trim())
    );
    let resp = client
        .get(url)
        .send()
        .map_err(|e| format!("读取 frp 配置失败: {e}"))?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(explain_http_error(status, &text));
    }
    let env: Envelope<FrpSettings> =
        serde_json::from_str(&text).map_err(|e| format!("解析 frp 配置失败: {e}"))?;
    if !env.success {
        return Err(env.message.unwrap_or_else(|| "读取 frp 配置失败".into()));
    }
    Ok(env.data)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EarningStats {
    pub total_provider_quota: i64,
    pub today_provider_quota: i64,
    pub total_calls: i64,
    pub today_calls: i64,
}

#[derive(Debug, Clone, Deserialize)]
struct EarningsPayload {
    pub stats: EarningStats,
}

pub fn fetch_earnings(cfg: &AppConfig) -> Result<EarningStats, String> {
    if cfg.access_token.trim().is_empty() {
        return Err("请填写 Access Token 后查看收益".into());
    }
    let mut cfg = cfg.clone();
    cfg.normalize();
    let base = cfg.api_base.trim_end_matches('/');
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(format!("{base}/api/local_node/earnings"))
        .header("Authorization", format!("Bearer {}", cfg.access_token.trim()))
        .send()
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if !status.is_success() {
        return Err(explain_http_error(status, &text));
    }
    let env: Envelope<EarningsPayload> =
        serde_json::from_str(&text).map_err(|e| format!("解析收益失败: {e}; {text}"))?;
    if !env.success {
        return Err(env.message.unwrap_or_else(|| "读取收益失败".into()));
    }
    Ok(env
        .data
        .map(|d| d.stats)
        .ok_or_else(|| "收益数据为空".to_string())?)
}

/// Ok("") is a reachable server with no models. Err means the probe failed
/// and the previous list must be kept.
pub fn fetch_local_models(cfg: &AppConfig) -> Result<String, String> {
    let url = format!(
        "http://{}:{}/v1/models",
        cfg.local_host.trim(),
        cfg.local_port
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_millis(1500))
        .build()
        .map_err(|e| format!("创建本机客户端失败: {e}"))?;
    let mut req = client.get(&url);
    if !cfg.local_api_key.trim().is_empty() {
        req = req.header(
            "Authorization",
            format!("Bearer {}", cfg.local_api_key.trim()),
        );
    }
    let resp = req
        .send()
        .map_err(|e| format!("探测本机模型失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("本机模型 HTTP {}", resp.status()));
    }
    let body = resp
        .text()
        .map_err(|e| format!("读取本机模型失败: {e}"))?;
    parse_openai_model_list(&body)
}

pub fn parse_openai_model_list(body: &str) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("解析模型列表失败: {e}"))?;
    let data = v
        .get("data")
        .and_then(|item| item.as_array())
        .ok_or_else(|| "模型列表缺少 data".to_string())?;
    let ids: Vec<String> = data
        .iter()
        .filter_map(|m| m.get("id").and_then(|x| x.as_str()).map(|s| s.to_string()))
        .collect();
    Ok(ids.join(","))
}

/// A successful probe replaces the list, including an empty one.
/// A failed probe keeps the list the node already had.
pub fn apply_model_probe(current: &str, probe: Result<String, String>) -> String {
    match probe {
        Ok(models) => models,
        Err(_) => current.to_string(),
    }
}

/// Rewrite /u/{suffix}/v1/... to the path the local server actually serves.
pub fn canonical_local_path(path_raw: &str) -> String {
    let (path, query) = match path_raw.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path_raw, None),
    };
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    let path = strip_user_suffix(&path).unwrap_or(path);
    match query {
        Some(query) if !query.is_empty() => format!("{path}?{query}"),
        _ => path,
    }
}

fn strip_user_suffix(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 4 || parts[0] != "" || parts[1] != "u" || parts[2].is_empty() {
        return None;
    }
    if parts[3].is_empty() && parts.len() == 4 {
        return None;
    }
    Some(format!("/{}", parts[3..].join("/")))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnoseReport {
    pub ok: bool,
    pub api_base: String,
    pub ws_url: String,
    pub steps: Vec<String>,
}

pub fn diagnose(cfg: &AppConfig) -> DiagnoseReport {
    let mut cfg = cfg.clone();
    cfg.normalize();
    let mut steps = Vec::new();
    let mut ok = true;

    steps.push(format!("API Base = {}", cfg.api_base));
    steps.push(format!("WS = {}", cfg.ws_url()));
    steps.push(format!("本机 = {}", cfg.local_endpoint()));

    // 1) API reachable
    let client = match reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return DiagnoseReport {
                ok: false,
                api_base: cfg.api_base.clone(),
                ws_url: cfg.ws_url(),
                steps: vec![format!("创建 HTTP 客户端失败: {e}")],
            };
        }
    };
    let status_url = format!("{}/api/status", cfg.api_base.trim_end_matches('/'));
    match client.get(&status_url).send() {
        Ok(r) if r.status().is_success() => steps.push("✓ 中转站 /api/status 可达".into()),
        Ok(r) => {
            ok = false;
            steps.push(format!("✗ /api/status HTTP {}", r.status()));
        }
        Err(e) => {
            ok = false;
            steps.push(format!("✗ 无法访问中转站: {e}"));
        }
    }

    // 2) Access token / node
    if cfg.access_token.trim().is_empty() {
        ok = false;
        steps.push("✗ 未填写 Access Token（控制台「安全与访问」）".into());
    } else if cfg.access_token.trim().starts_with("sk-") {
        ok = false;
        steps.push("✗ 填的是 API Key(sk-…)，请改用 Access Token".into());
    } else {
        match fetch_or_create_node(&cfg) {
            Ok(info) => steps.push(format!(
                "✓ 节点开通成功 suffix={} channel_id={}",
                info.suffix, info.channel_id
            )),
            Err(e) => {
                ok = false;
                steps.push(format!("✗ 开通/读取节点失败: {e}"));
            }
        }
    }

    // 3) Local models
    match fetch_local_models(&cfg) {
        Ok(m) if m.trim().is_empty() => {
            steps.push("✓ 本机可达，模型清单为空".into());
        }
        Ok(m) => steps.push(format!("✓ 本机模型可达: {m}")),
        Err(e) => {
            ok = false;
            steps.push(format!(
                "✗ 本机 {}:{} 探测失败: {e}",
                cfg.local_host, cfg.local_port
            ));
        }
    }

    // 4) channel+token presence
    if cfg.channel_id.is_none() || cfg.bridge_token.trim().is_empty() {
        if cfg.access_token.trim().is_empty() {
            ok = false;
            steps.push("✗ 缺少 channel_id / bridge_token".into());
        }
    } else {
        steps.push(format!(
            "· 当前 channel_id={} token 已配置",
            cfg.channel_id.unwrap_or_default()
        ));
    }

    DiagnoseReport {
        ok,
        api_base: cfg.api_base.clone(),
        ws_url: cfg.ws_url(),
        steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_model_list_is_success_and_failure_keeps_previous() {
        let empty = parse_openai_model_list(r#"{"data":[]}"#).unwrap();
        assert_eq!(empty, "");
        assert_eq!(apply_model_probe("old-model", Ok(empty)), "");
        assert_eq!(
            apply_model_probe("old-model", Err("down".into())),
            "old-model"
        );
        let listed = parse_openai_model_list(r#"{"data":[{"id":"qwen"},{"id":"llama"}]}"#).unwrap();
        assert_eq!(listed, "qwen,llama");
    }

    #[test]
    fn user_suffix_path_is_rewritten_and_query_kept() {
        assert_eq!(
            canonical_local_path("/u/abc/v1/chat/completions?x=1"),
            "/v1/chat/completions?x=1"
        );
        assert_eq!(
            canonical_local_path("/u/abc/v1/completions"),
            "/v1/completions"
        );
        assert_eq!(canonical_local_path("/v1/models"), "/v1/models");
    }

    #[test]
    fn slash_model_id_stays_in_the_list() {
        let listed = parse_openai_model_list(r#"{"data":[{"id":"org/model"}]}"#).unwrap();
        assert_eq!(listed, "org/model");
    }
}
