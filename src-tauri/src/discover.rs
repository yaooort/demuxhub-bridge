use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct LocalEndpoint {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub kind: String,
    pub channel_type: i32,
    pub reachable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Local upstream API key (oMLX etc.)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

const CANDIDATES: &[(&str, u16, &str, i32)] = &[
    ("Ollama", 11434, "ollama", 4),
    ("LM Studio", 1234, "openai", 1),
    ("llama.cpp / LocalAI", 8080, "openai", 1),
    ("vLLM", 8000, "openai", 1),
];

#[derive(Clone)]
struct OmlxInfo {
    host: String,
    port: u16,
    api_key: Option<String>,
    settings_exists: bool,
}

fn probe_tcp(host: &str, port: u16) -> bool {
    let Some(addr) = format!("{host}:{port}")
        .to_socket_addrs()
        .ok()
        .and_then(|mut it| it.next())
    else {
        return false;
    };
    TcpStream::connect_timeout(&SocketAddr::from(addr), Duration::from_millis(250)).is_ok()
}

fn omlx_settings_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".omlx")
        .join("settings.json")
}

fn read_omlx_info() -> OmlxInfo {
    let path = omlx_settings_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return OmlxInfo {
            host: "127.0.0.1".into(),
            port: 8000,
            api_key: None,
            settings_exists: false,
        };
    };
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        return OmlxInfo {
            host: "127.0.0.1".into(),
            port: 8000,
            api_key: None,
            settings_exists: true,
        };
    };
    let server = v.get("server").cloned().unwrap_or(Value::Null);
    let host = match server.get("host").and_then(|x| x.as_str()).unwrap_or("127.0.0.1") {
        "0.0.0.0" | "::" | "" => "127.0.0.1",
        other => other,
    }
    .to_string();
    let port = server
        .get("port")
        .and_then(|x| x.as_u64())
        .unwrap_or(8000) as u16;
    let api_key = v
        .pointer("/auth/api_key")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    OmlxInfo {
        host,
        port,
        api_key,
        settings_exists: true,
    }
}

fn http_get_text(url: &str, api_key: Option<&str>) -> Option<String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(900))
        .build()
        .ok()?;
    let mut req = client.get(url);
    if let Some(key) = api_key {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let resp = req.send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.text().ok()
}

fn is_omlx_health(body: &str) -> bool {
    let lower = body.to_lowercase();
    lower.contains("omlx")
        || lower.contains("engine_pool")
        || (lower.contains("\"status\"") && lower.contains("healthy"))
}

fn fetch_model_ids(host: &str, port: u16, api_key: Option<&str>) -> Option<String> {
    let body = http_get_text(&format!("http://{host}:{port}/v1/models"), api_key)?;
    let v: Value = serde_json::from_str(&body).ok()?;
    let data = v.get("data")?.as_array()?;
    let ids: Vec<String> = data
        .iter()
        .filter_map(|m| m.get("id").and_then(|x| x.as_str()).map(|s| s.to_string()))
        .take(12)
        .collect();
    if ids.is_empty() {
        None
    } else {
        Some(ids.join(","))
    }
}

fn endpoint(
    name: &str,
    host: &str,
    port: u16,
    kind: &str,
    channel_type: i32,
    reachable: bool,
    models: Option<String>,
    note: Option<String>,
    api_key: Option<String>,
) -> LocalEndpoint {
    LocalEndpoint {
        name: name.into(),
        host: host.into(),
        port,
        kind: kind.into(),
        channel_type,
        reachable,
        models,
        note,
        api_key,
    }
}

pub fn scan_local_endpoints() -> Vec<LocalEndpoint> {
    let mut out = Vec::new();
    let mut used_ports = HashSet::new();
    let omlx = read_omlx_info();

    let up = probe_tcp(&omlx.host, omlx.port);
    let healthy = up
        && http_get_text(
            &format!("http://{}:{}/health", omlx.host, omlx.port),
            None,
        )
        .map(|b| is_omlx_health(&b))
        .unwrap_or(false);
    let reachable = up && (omlx.settings_exists || healthy);
    let models = if reachable {
        fetch_model_ids(&omlx.host, omlx.port, omlx.api_key.as_deref())
    } else {
        None
    };

    out.push(endpoint(
        "oMLX",
        &omlx.host,
        omlx.port,
        "openai",
        1,
        reachable,
        models,
        Some(if omlx.settings_exists {
            format!("端口来自 ~/.omlx/settings.json（可自行修改）· 当前 {}", omlx.port)
        } else {
            "未找到 settings，默认探测 8000；也可在下方手动改端口".into()
        }),
        omlx.api_key.clone(),
    ));
    used_ports.insert(omlx.port);

    for (name, port, kind, channel_type) in CANDIDATES {
        if used_ports.contains(port) {
            continue;
        }
        out.push(endpoint(
            name,
            "127.0.0.1",
            *port,
            kind,
            *channel_type,
            probe_tcp("127.0.0.1", *port),
            None,
            None,
            None,
        ));
    }

    out
}
