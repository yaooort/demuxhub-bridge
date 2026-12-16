use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Mid-station API root, e.g. https://api.demuxhub.com
    pub api_base: String,
    /// User access token — used to auto-provision / refresh local node
    pub access_token: String,
    pub channel_id: Option<i64>,
    pub bridge_token: String,
    pub suffix: String,
    pub local_host: String,
    pub local_port: u16,
    pub models: String,
    pub local_api_key: String,
    pub auto_connect: bool,
    /// If true, unexpected tunnel drops will reconnect with backoff.
    pub auto_reconnect: bool,
    /// "quic" or "wss".
    pub preferred_transport: String,
    /// Auto-reconnect attempts. 0 means unlimited.
    pub reconnect_limit: u32,
    /// When auto-reconnect fails, try the other transport.
    pub reconnect_switch_protocol: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            api_base: "https://api.demuxhub.com".into(),
            access_token: String::new(),
            channel_id: None,
            bridge_token: String::new(),
            suffix: String::new(),
            local_host: "127.0.0.1".into(),
            local_port: 8000,
            models: String::new(),
            local_api_key: String::new(),
            auto_connect: true,
            auto_reconnect: true,
            preferred_transport: "quic".into(),
            reconnect_limit: 0,
            reconnect_switch_protocol: false,
        }
    }
}

impl AppConfig {
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("demuxhub-bridge")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.json")
    }

    pub fn load() -> Self {
        let mut cfg = match fs::read_to_string(Self::config_path()) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        };
        cfg.normalize();
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let mut cfg = self.clone();
        cfg.normalize();
        fs::create_dir_all(Self::config_dir()).map_err(|e| e.to_string())?;
        let raw = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
        // Write via a private file (0600 on Unix) and replace atomically.
        let mut file = tempfile::NamedTempFile::new_in(Self::config_dir()).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut file, raw.as_bytes()).map_err(|e| e.to_string())?;
        file.persist(Self::config_path()).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Strip accidental OpenAI-style suffixes users paste as API Base.
    pub fn normalize(&mut self) {
        let mut base = self.api_base.trim().to_string();
        if base.is_empty() {
            base = "https://api.demuxhub.com".into();
        }
        // https://api.demuxhub.com/u/xxxx/v1  → https://api.demuxhub.com
        if let Some(idx) = base.find("/u/") {
            base = base[..idx].trim_end_matches('/').to_string();
        }
        // https://api.demuxhub.com/v1 → https://api.demuxhub.com
        while base.ends_with("/v1") {
            base = base.trim_end_matches("/v1").trim_end_matches('/').to_string();
        }
        base = base.trim_end_matches('/').to_string();
        if base.is_empty() {
            base = "https://api.demuxhub.com".into();
        }
        self.api_base = base;
        self.access_token = self.access_token.trim().to_string();
        self.bridge_token = self.bridge_token.trim().to_string();
        self.suffix = self.suffix.trim().to_lowercase();
        self.local_host = {
            let h = self.local_host.trim();
            if h.is_empty() {
                "127.0.0.1".into()
            } else {
                h.to_string()
            }
        };
        if self.local_port == 0 {
            self.local_port = 8000;
        }
        let transport = self.preferred_transport.trim().to_ascii_lowercase();
        self.preferred_transport = if transport == "wss" || transport == "ws" {
            "wss".into()
        } else {
            "quic".into()
        };
        if self.reconnect_limit > 100 {
            self.reconnect_limit = 100;
        }
    }

    pub fn ws_url(&self) -> String {
        let base = self.api_base.trim_end_matches('/');
        if let Some(rest) = base.strip_prefix("https://") {
            format!("wss://{rest}/api/bridge/ws")
        } else if let Some(rest) = base.strip_prefix("http://") {
            format!("ws://{rest}/api/bridge/ws")
        } else {
            format!("wss://{base}/api/bridge/ws")
        }
    }

    pub fn public_api_base(&self) -> String {
        let base = self.api_base.trim_end_matches('/');
        if self.suffix.is_empty() {
            format!("{base}/v1")
        } else {
            format!("{base}/u/{}/v1", self.suffix)
        }
    }

    pub fn local_endpoint(&self) -> String {
        format!("{}:{}", self.local_host, self.local_port)
    }
}
