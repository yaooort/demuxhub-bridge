use crate::config::AppConfig;
use crate::metrics::MetricsHub;
use crate::node_api;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;
type WsWrite = futures_util::stream::SplitSink<WsStream, Message>;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Frame {
    #[serde(rename = "type")]
    typ: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    header: Option<HashMap<String, String>>,
    #[serde(default)]
    body_b64: Option<String>,
    #[serde(default)]
    data_b64: Option<String>,
    #[serde(default)]
    status: Option<u16>,
    #[serde(default)]
    error: Option<String>,
}

pub struct WsTunnel {
    running: AtomicBool,
    stop: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    metrics: Arc<MetricsHub>,
}

impl WsTunnel {
    pub fn new(metrics: Arc<MetricsHub>) -> Self {
        Self {
            running: AtomicBool::new(false),
            stop: Mutex::new(None),
            metrics,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub async fn start(
        self: &Arc<Self>,
        cfg: AppConfig,
        on_disconnect: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> Result<(), String> {
        // Always restart for a clean session
        if self.is_running() {
            self.stop().await;
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }

        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        *self.stop.lock().await = Some(tx);
        self.running.store(true, Ordering::SeqCst);

        let this = Arc::clone(self);
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
        tokio::spawn(async move {
            let result = this.run_loop(cfg, rx, ready_tx).await;
            this.running.store(false, Ordering::SeqCst);
            if let Err(e) = &result {
                eprintln!("[bridge] ws loop ended: {e}");
                if let Some(cb) = on_disconnect {
                    cb(format!("连接已断开: {e}"));
                }
            } else if let Some(cb) = on_disconnect {
                cb("连接已断开".into());
            }
        });

        match tokio::time::timeout(std::time::Duration::from_secs(20), ready_rx).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(e))) => {
                self.running.store(false, Ordering::SeqCst);
                Err(e)
            }
            Ok(Err(_)) => {
                self.running.store(false, Ordering::SeqCst);
                Err("WebSocket 启动失败".into())
            }
            Err(_) => {
                self.stop().await;
                Err("连接超时（20s），请检查网络或 API Base".into())
            }
        }
    }

    pub async fn stop(&self) {
        if let Some(tx) = self.stop.lock().await.take() {
            let _ = tx.send(());
        }
        self.running.store(false, Ordering::SeqCst);
    }

    async fn run_loop(
        &self,
        mut cfg: AppConfig,
        mut stop: tokio::sync::oneshot::Receiver<()>,
        ready: tokio::sync::oneshot::Sender<Result<(), String>>,
    ) -> Result<(), String> {
        let channel_id = match cfg.channel_id {
            Some(id) if id > 0 => id,
            _ => {
                let msg = "缺少 channel_id，请填写 Access Token 后重新上线".to_string();
                let _ = ready.send(Err(msg.clone()));
                return Err(msg);
            }
        };
        let token = cfg.bridge_token.trim();
        if token.is_empty() {
            let msg = "缺少 bridge token，请填写 Access Token 后重新上线".to_string();
            let _ = ready.send(Err(msg.clone()));
            return Err(msg);
        }

        let local_base = format!("http://{}:{}", cfg.local_host.trim(), cfg.local_port);
        let local_api_key = cfg.local_api_key.trim().to_string();
        let url = format!(
            "{}?channel_id={}&token={}&local_base={}&models={}",
            cfg.ws_url(),
            channel_id,
            urlencoding::encode(token),
            urlencoding::encode(&local_base),
            urlencoding::encode(&cfg.models),
        );

        let connect = tokio_tungstenite::connect_async(&url).await;
        let (ws, _) = match connect {
            Ok(v) => v,
            Err(e) => {
                let msg = format!(
                    "连接 WebSocket 失败: {e}\n目标: {}\n请确认 Access Token / Bridge Token 正确，且本机网络可访问 api.demuxhub.com",
                    cfg.ws_url()
                );
                let _ = ready.send(Err(msg.clone()));
                return Err(msg);
            }
        };
        let (write, mut read) = ws.split();
        let write = Arc::new(Mutex::new(write));
        let http = reqwest::Client::new();
        let metrics = Arc::clone(&self.metrics);

        // Wait for server hello_ok (auth already done server-side, but confirms tunnel)
        let hello_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut hello_ok = false;
        while tokio::time::Instant::now() < hello_deadline {
            tokio::select! {
                _ = &mut stop => {
                    let _ = ready.send(Err("连接被取消".into()));
                    return Err("连接被取消".into());
                }
                msg = read.next() => {
                    let Some(msg) = msg else {
                        let msg = "WebSocket 在握手后立即关闭（token 可能无效）".to_string();
                        let _ = ready.send(Err(msg.clone()));
                        return Err(msg);
                    };
                    let msg = match msg {
                        Ok(m) => m,
                        Err(e) => {
                            let msg = format!("WebSocket 读取失败: {e}");
                            let _ = ready.send(Err(msg.clone()));
                            return Err(msg);
                        }
                    };
                    match msg {
                        Message::Text(text) => {
                            let frame: Frame = match serde_json::from_str(&text) {
                                Ok(f) => f,
                                Err(_) => continue,
                            };
                            match frame.typ.as_str() {
                                "hello_ok" => {
                                    hello_ok = true;
                                    break;
                                }
                                "hello_error" => {
                                    let msg = frame.error.unwrap_or_else(|| "hello rejected".into());
                                    let _ = ready.send(Err(msg.clone()));
                                    return Err(msg);
                                }
                                "proxy" => {
                                    spawn_proxy(
                                        http.clone(),
                                        Arc::clone(&write),
                                        local_base.clone(),
                                        local_api_key.clone(),
                                        Arc::clone(&metrics),
                                        frame,
                                    );
                                }
                                _ => {}
                            }
                        }
                        Message::Ping(payload) => {
                            let mut guard = write.lock().await;
                            let _ = guard.send(Message::Pong(payload)).await;
                        }
                        _ => {}
                    }
                }
            }
        }
        if !hello_ok {
            let msg = "未收到服务器 hello_ok，连接未真正建立".to_string();
            let _ = ready.send(Err(msg.clone()));
            return Err(msg);
        }
        let _ = ready.send(Ok(()));

        // Report the probed list, including an empty success. A failed probe
        // left the previous list in cfg.models.
        let _ = send_json(
            &write,
            &serde_json::json!({"type":"models_report","models": cfg.models}),
        )
        .await;

        // First probes right after connect
        probe_local_rtt(Arc::clone(&metrics), local_base.clone(), local_api_key.clone()).await;
        let mut ping_sent_at: Option<Instant> = None;
        if send_ws_ping(&write).await.is_ok() {
            ping_sent_at = Some(Instant::now());
        }

        let mut report_tick = tokio::time::interval(std::time::Duration::from_secs(60));
        report_tick.tick().await; // skip immediate
        let mut rtt_tick = tokio::time::interval(std::time::Duration::from_secs(8));
        rtt_tick.tick().await;
        let mut local_tick = tokio::time::interval(std::time::Duration::from_secs(15));
        local_tick.tick().await;

        loop {
            tokio::select! {
                _ = &mut stop => break,
                _ = report_tick.tick() => {
                    let probe_cfg = cfg.clone();
                    if let Ok(result) = tokio::task::spawn_blocking(move || node_api::fetch_local_models(&probe_cfg)).await {
                        cfg.models = node_api::apply_model_probe(&cfg.models, result);
                    }
                    let _ = send_json(
                        &write,
                        &serde_json::json!({"type":"models_report","models": cfg.models}),
                    ).await;
                }
                _ = rtt_tick.tick() => {
                    if ping_sent_at.is_none() {
                        if send_ws_ping(&write).await.is_ok() {
                            ping_sent_at = Some(Instant::now());
                        }
                    }
                }
                _ = local_tick.tick() => {
                    let metrics = Arc::clone(&metrics);
                    let base = local_base.clone();
                    let key = local_api_key.clone();
                    tokio::spawn(async move {
                        probe_local_rtt(metrics, base, key).await;
                    });
                }
                msg = read.next() => {
                    let Some(msg) = msg else { break; };
                    let msg = msg.map_err(|e| e.to_string())?;
                    match msg {
                        Message::Text(text) => {
                            let frame: Frame = match serde_json::from_str(&text) {
                                Ok(f) => f,
                                Err(_) => continue,
                            };
                            match frame.typ.as_str() {
                                "hello_error" => {
                                    return Err(frame.error.unwrap_or_else(|| "hello rejected".into()));
                                }
                                "proxy" => {
                                    spawn_proxy(
                                        http.clone(),
                                        Arc::clone(&write),
                                        local_base.clone(),
                                        local_api_key.clone(),
                                        Arc::clone(&metrics),
                                        frame,
                                    );
                                }
                                _ => {}
                            }
                        }
                        Message::Ping(payload) => {
                            let mut guard = write.lock().await;
                            let _ = guard.send(Message::Pong(payload)).await;
                        }
                        Message::Pong(_) => {
                            if let Some(sent) = ping_sent_at.take() {
                                let ms = sent.elapsed().as_millis() as u64;
                                metrics.set_tunnel_rtt(ms);
                            }
                        }
                        Message::Close(_) => break,
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }
}

fn spawn_proxy(
    http: reqwest::Client,
    write: Arc<Mutex<WsWrite>>,
    local_base: String,
    local_api_key: String,
    metrics: Arc<MetricsHub>,
    frame: Frame,
) {
    tokio::spawn(async move {
        if let Err(e) = handle_proxy(http, write, local_base, local_api_key, metrics, frame).await
        {
            eprintln!("[bridge] proxy error: {e}");
        }
    });
}

async fn handle_proxy(
    http: reqwest::Client,
    write: Arc<Mutex<WsWrite>>,
    local_base: String,
    local_api_key: String,
    metrics: Arc<MetricsHub>,
    frame: Frame,
) -> Result<(), String> {
    let id = frame.id.clone().unwrap_or_default();
    let method = frame.method.clone().unwrap_or_else(|| "POST".into());
    let path_raw = frame.path.clone().unwrap_or_else(|| "/".into());
    let path = node_api::canonical_local_path(&path_raw);
    let url = format!("{}{path}", local_base.trim_end_matches('/'));

    metrics.begin_proxy();
    let started = Instant::now();
    let finish = |metrics: &MetricsHub, status: u16, ok: bool, error: String| {
        metrics.end_proxy(
            method.clone(),
            path.clone(),
            status,
            ok,
            started.elapsed().as_millis() as u64,
            error,
        );
    };

    let body = match frame.body_b64.as_deref() {
        Some(b) if !b.is_empty() => B64.decode(b).unwrap_or_default(),
        _ => Vec::new(),
    };

    // Local models (esp. Qwen) may take minutes to load before first byte.
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(600))
        .connect_timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap_or(http);

    let mut builder = http.request(
        reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::POST),
        &url,
    );
    if let Some(headers) = &frame.header {
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("host")
                || k.eq_ignore_ascii_case("content-length")
                || k.eq_ignore_ascii_case("authorization")
                || k.eq_ignore_ascii_case("x-api-key")
            {
                continue;
            }
            builder = builder.header(k, v);
        }
    }
    if !local_api_key.is_empty() {
        builder = builder.header("Authorization", format!("Bearer {local_api_key}"));
    }
    if !body.is_empty() {
        builder = builder.body(body);
    }

    let resp = match builder.send().await {
        Ok(r) => r,
        Err(e) => {
            let err = e.to_string();
            let _ = send_json(
                &write,
                &serde_json::json!({"type":"proxy_error","id":id,"error":err}),
            )
            .await;
            finish(&metrics, 0, false, err);
            return Ok(());
        }
    };

    let status = resp.status().as_u16();
    let mut header_map = HashMap::new();
    for (k, v) in resp.headers().iter() {
        if let Ok(val) = v.to_str() {
            header_map.insert(k.to_string(), val.to_string());
        }
    }
    if let Err(e) = send_json(
        &write,
        &serde_json::json!({"type":"proxy_start","id":id,"status":status,"header":header_map}),
    )
    .await
    {
        finish(&metrics, status, false, e.clone());
        return Err(e);
    }

    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(bytes) => {
                if let Err(e) = send_json(
                    &write,
                    &serde_json::json!({
                        "type":"proxy_chunk",
                        "id":id,
                        "data_b64": B64.encode(bytes),
                    }),
                )
                .await
                {
                    finish(&metrics, status, false, e.clone());
                    return Err(e);
                }
            }
            Err(e) => {
                let err = e.to_string();
                let _ = send_json(
                    &write,
                    &serde_json::json!({"type":"proxy_error","id":id,"error":err}),
                )
                .await;
                finish(&metrics, status, false, err);
                return Ok(());
            }
        }
    }
    if let Err(e) = send_json(&write, &serde_json::json!({"type":"proxy_end","id":id})).await {
        finish(&metrics, status, false, e.clone());
        return Err(e);
    }
    let ok = (200..400).contains(&status);
    finish(
        &metrics,
        status,
        ok,
        if ok {
            String::new()
        } else {
            format!("HTTP {status}")
        },
    );
    Ok(())
}

async fn send_ws_ping(write: &Mutex<WsWrite>) -> Result<(), String> {
    let mut guard = write.lock().await;
    guard
        .send(Message::Ping(vec![b'd', b'h'].into()))
        .await
        .map_err(|e| e.to_string())
}

async fn probe_local_rtt(metrics: Arc<MetricsHub>, local_base: String, local_api_key: String) {
    let url = format!("{}/v1/models", local_base.trim_end_matches('/'));
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .connect_timeout(std::time::Duration::from_secs(2))
        .build()
    {
        Ok(c) => c,
        Err(_) => {
            metrics.set_local_rtt(None);
            return;
        }
    };
    let mut req = client.get(&url);
    if !local_api_key.is_empty() {
        req = req.header("Authorization", format!("Bearer {local_api_key}"));
    }
    let started = Instant::now();
    match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            metrics.set_local_rtt(Some(started.elapsed().as_millis() as u64));
        }
        _ => metrics.set_local_rtt(None),
    }
}

async fn send_json(write: &Mutex<WsWrite>, value: &serde_json::Value) -> Result<(), String> {
    let text = serde_json::to_string(value).map_err(|e| e.to_string())?;
    let mut guard = write.lock().await;
    guard
        .send(Message::Text(text.into()))
        .await
        .map_err(|e| e.to_string())
}
