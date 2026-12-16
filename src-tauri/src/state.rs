use crate::config::AppConfig;
use crate::frp_tunnel::FrpTunnel;
use crate::metrics::{BridgeMetrics, MetricsHub};
use crate::node_api::FrpSettings;
use crate::ws_tunnel::WsTunnel;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub online: bool,
    pub channel_id: Option<i64>,
    pub suffix: String,
    pub public_api_base: String,
    pub local_endpoint: String,
    pub ws_url: String,
    pub message: String,
    pub models: String,
    pub metrics: BridgeMetrics,
    pub want_online: bool,
    pub reconnecting: bool,
    pub auto_reconnect: bool,
    /// quic / tcp / ws, empty when fully offline.
    pub transport: String,
}

#[derive(Clone)]
pub struct MessageHandle {
    inner: Arc<Mutex<String>>,
}

impl MessageHandle {
    pub async fn set(&self, msg: impl Into<String>) {
        *self.inner.lock().await = msg.into();
    }
}

pub struct BridgeState {
    pub config: Mutex<AppConfig>,
    pub tunnel: Arc<WsTunnel>,
    pub frp: Arc<FrpTunnel>,
    pub frp_cfg: Mutex<Option<FrpSettings>>,
    pub metrics: Arc<MetricsHub>,
    pub last_message: Arc<Mutex<String>>,
    /// User intends to stay online (set by 上线, cleared by 下线/退出).
    pub want_online: AtomicBool,
    /// Bumped on intentional stop to cancel in-flight reconnect loops.
    pub reconnect_gen: AtomicU64,
    pub reconnecting: AtomicBool,
}

impl BridgeState {
    pub fn new() -> Self {
        let metrics = Arc::new(MetricsHub::new());
        Self {
            config: Mutex::new(AppConfig::load()),
            tunnel: Arc::new(WsTunnel::new(Arc::clone(&metrics))),
            frp: Arc::new(FrpTunnel::new(Arc::clone(&metrics))),
            frp_cfg: Mutex::new(None),
            metrics,
            last_message: Arc::new(Mutex::new(
                "填写 Access Token 后点「上线」，或先点「诊断」".into(),
            )),
            want_online: AtomicBool::new(false),
            reconnect_gen: AtomicU64::new(0),
            reconnecting: AtomicBool::new(false),
        }
    }

    pub fn clone_message_handle(&self) -> MessageHandle {
        MessageHandle {
            inner: Arc::clone(&self.last_message),
        }
    }

    pub fn is_linked(&self) -> bool {
        self.tunnel.is_running() || self.frp.is_running()
    }

    pub async fn status(&self) -> BridgeStatus {
        let mut cfg = self.config.lock().await.clone();
        cfg.normalize();
        let frp_up = self.frp.is_running();
        let ws_up = self.tunnel.is_running();
        let transport = if frp_up {
            let mode = self.frp.mode_label();
            if mode.is_empty() { "quic".into() } else { mode }
        } else if ws_up {
            "ws".into()
        } else {
            String::new()
        };
        BridgeStatus {
            online: frp_up || ws_up,
            channel_id: cfg.channel_id,
            suffix: cfg.suffix.clone(),
            public_api_base: cfg.public_api_base(),
            local_endpoint: cfg.local_endpoint(),
            ws_url: cfg.ws_url(),
            message: self.last_message.lock().await.clone(),
            models: cfg.models.clone(),
            metrics: self.metrics.snapshot(),
            want_online: self.want_online.load(Ordering::SeqCst),
            reconnecting: self.reconnecting.load(Ordering::SeqCst),
            auto_reconnect: cfg.auto_reconnect,
            transport,
        }
    }

    pub async fn set_message(&self, msg: impl Into<String>) {
        *self.last_message.lock().await = msg.into();
    }

    pub fn cancel_reconnect(&self) {
        self.want_online.store(false, Ordering::SeqCst);
        self.reconnect_gen.fetch_add(1, Ordering::SeqCst);
        self.reconnecting.store(false, Ordering::SeqCst);
    }

    pub fn tray_tooltip(&self) -> String {
        let online = self.is_linked();
        let mode = self.frp.mode_label();
        let mut tip = self.metrics.tray_summary(online);
        if !mode.is_empty() {
            let label = if mode == "quic" { "QUIC" } else { "TCP" };
            tip = format!("{tip} · {label}");
        } else if self.tunnel.is_running() {
            tip = format!("{tip} · WebSocket");
        }
        if self.reconnecting.load(Ordering::SeqCst) {
            tip = format!("{tip} · 重连中");
        } else if self.want_online.load(Ordering::SeqCst) && !online {
            tip = format!("{tip} · 待重连");
        }
        tip
    }
}
