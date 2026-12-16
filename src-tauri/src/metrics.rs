use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const RECENT_LIMIT: usize = 20;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentRequest {
    pub time_ms: u64,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub elapsed_ms: u64,
    pub ok: bool,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BridgeMetrics {
    pub active_connections: u32,
    pub today_requests: u64,
    pub today_errors: u64,
    pub total_requests: u64,
    pub tunnel_rtt_ms: Option<u64>,
    pub local_rtt_ms: Option<u64>,
    pub last_proxy_ms: Option<u64>,
    pub last_error: String,
    pub recent: Vec<RecentRequest>,
    pub day_key: String,
}

struct Inner {
    day_key: String,
    today_requests: u64,
    today_errors: u64,
    total_requests: u64,
    tunnel_rtt_ms: Option<u64>,
    local_rtt_ms: Option<u64>,
    last_proxy_ms: Option<u64>,
    last_error: String,
    recent: VecDeque<RecentRequest>,
}

pub struct MetricsHub {
    active: AtomicU32,
    inner: Mutex<Inner>,
}

impl Default for MetricsHub {
    fn default() -> Self {
        Self::new()
    }
}

impl MetricsHub {
    pub fn new() -> Self {
        Self {
            active: AtomicU32::new(0),
            inner: Mutex::new(Inner {
                day_key: today_key(),
                today_requests: 0,
                today_errors: 0,
                total_requests: 0,
                tunnel_rtt_ms: None,
                local_rtt_ms: None,
                last_proxy_ms: None,
                last_error: String::new(),
                recent: VecDeque::with_capacity(RECENT_LIMIT),
            }),
        }
    }

    pub fn begin_proxy(&self) {
        self.active.fetch_add(1, Ordering::SeqCst);
    }

    pub fn end_proxy(
        &self,
        method: impl Into<String>,
        path: impl Into<String>,
        status: u16,
        ok: bool,
        elapsed_ms: u64,
        error: impl Into<String>,
    ) {
        let prev = self.active.fetch_sub(1, Ordering::SeqCst);
        if prev == 0 {
            self.active.store(0, Ordering::SeqCst);
        }
        let method = method.into();
        let path = shorten_path(path.into());
        let error = error.into();
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::roll_day_locked(&mut g);
        g.total_requests = g.total_requests.saturating_add(1);
        g.today_requests = g.today_requests.saturating_add(1);
        if !ok {
            g.today_errors = g.today_errors.saturating_add(1);
            if !error.is_empty() {
                g.last_error = error.clone();
            } else {
                g.last_error = format!("HTTP {status} {method} {path}");
            }
        }
        g.last_proxy_ms = Some(elapsed_ms);
        g.recent.push_front(RecentRequest {
            time_ms: now_ms(),
            method,
            path,
            status,
            elapsed_ms,
            ok,
            error,
        });
        while g.recent.len() > RECENT_LIMIT {
            g.recent.pop_back();
        }
    }

    pub fn set_tunnel_rtt(&self, ms: u64) {
        if let Ok(mut g) = self.inner.lock() {
            g.tunnel_rtt_ms = Some(ms);
        }
    }

    pub fn set_local_rtt(&self, ms: Option<u64>) {
        if let Ok(mut g) = self.inner.lock() {
            g.local_rtt_ms = ms;
        }
    }

    pub fn snapshot(&self) -> BridgeMetrics {
        let active = self.active.load(Ordering::SeqCst);
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::roll_day_locked(&mut g);
        BridgeMetrics {
            active_connections: active,
            today_requests: g.today_requests,
            today_errors: g.today_errors,
            total_requests: g.total_requests,
            tunnel_rtt_ms: g.tunnel_rtt_ms,
            local_rtt_ms: g.local_rtt_ms,
            last_proxy_ms: g.last_proxy_ms,
            last_error: g.last_error.clone(),
            recent: g.recent.iter().cloned().collect(),
            day_key: g.day_key.clone(),
        }
    }

    pub fn tray_summary(&self, online: bool) -> String {
        let m = self.snapshot();
        let state = if online { "在线" } else { "离线" };
        let tunnel = m
            .tunnel_rtt_ms
            .map(|v| format!("{v}ms"))
            .unwrap_or_else(|| "—".into());
        format!(
            "DemuxHUB Bridge · {state} · 活跃{} · 今日{} · 隧道{}",
            m.active_connections, m.today_requests, tunnel
        )
    }

    fn roll_day_locked(g: &mut Inner) {
        let today = today_key();
        if g.day_key != today {
            g.day_key = today;
            g.today_requests = 0;
            g.today_errors = 0;
        }
    }
}

fn today_key() -> String {
    // Asia/Shanghai (UTC+8) day bucket — enough for daily counter reset.
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let local_days = (secs + 8 * 3600) / 86400;
    format!("day-{local_days}")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn shorten_path(path: String) -> String {
    if path.len() <= 64 {
        path
    } else {
        format!("{}…", &path[..61])
    }
}
