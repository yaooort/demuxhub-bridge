use crate::config::AppConfig;
use crate::metrics::MetricsHub;
use crate::node_api::FrpSettings;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

pub struct FrpTunnel {
    gen: AtomicU64,
    running: AtomicBool,
    child: Mutex<Option<Child>>,
    injector: Mutex<Option<tokio::task::JoinHandle<()>>>,
    mode: StdMutex<String>,
    metrics: Arc<MetricsHub>,
}

impl Default for FrpTunnel {
    fn default() -> Self {
        Self::new(Arc::new(MetricsHub::new()))
    }
}

impl FrpTunnel {
    pub fn new(metrics: Arc<MetricsHub>) -> Self {
        Self {
            gen: AtomicU64::new(0),
            running: AtomicBool::new(false),
            child: Mutex::new(None),
            injector: Mutex::new(None),
            mode: StdMutex::new(String::new()),
            metrics,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn mode_label(&self) -> String {
        self.mode.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub async fn mode(&self) -> String {
        self.mode_label()
    }

    pub async fn stop(&self) {
        self.gen.fetch_add(1, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
        if let Ok(mut mode) = self.mode.lock() {
            mode.clear();
        }
        self.kill_child().await;
        if let Some(task) = self.injector.lock().await.take() {
            task.abort();
        }
    }

    async fn kill_child(&self) {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// QUIC first, then TCP. Returns "quic" or "tcp".
pub async fn connect_frp(
    tunnel: &Arc<FrpTunnel>,
    cfg: &AppConfig,
    frp: &FrpSettings,
    on_exit: Option<Arc<dyn Fn(String) + Send + Sync>>,
    allow_tcp: bool,
) -> Result<String, String> {
    if !frp.enabled || frp.token.trim().is_empty() || frp.quic_port == 0 || frp.tcp_port == 0 {
        return Err("服务器未开启 frp".into());
    }
    tunnel.stop().await;
    let gen = tunnel.gen.fetch_add(1, Ordering::SeqCst) + 1;

    let bin = frpc_bin()?;
    let (listen_port, injector) = spawn_injector(
        cfg.local_host.clone(),
        cfg.local_port,
        cfg.local_api_key.clone(),
        Arc::clone(&tunnel.metrics),
    )
    .await?;
    *tunnel.injector.lock().await = Some(injector);

    let channel_id = cfg.channel_id.unwrap_or(0);
    let host = if frp.host.trim().is_empty() {
        format!("ch-{channel_id}.bridge.internal")
    } else {
        frp.host.trim().to_string()
    };

    let attempts: &[(&str, u16)] = if allow_tcp {
        &[("quic", frp.quic_port), ("tcp", frp.tcp_port)]
    } else {
        &[("quic", frp.quic_port)]
    };
    let mut last_err = String::from("frp 连接失败");
    for (mode, port) in attempts.iter().copied() {
        let path = write_frpc_toml(cfg, frp, mode, port, listen_port, &host)?;
        let mut stale_waits = 0u32;
        let result = loop {
            if tunnel.gen.load(Ordering::SeqCst) != gen {
                return Err("连接已取消".into());
            }
            match supervise(tunnel, &bin, &path, mode, gen, on_exit.clone()).await {
                Err(e) if is_stale_proxy(&e) && stale_waits < 18 => {
                    stale_waits += 1;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
                other => break other,
            }
        };
        match result {
            Ok(()) => {
                if let Ok(mut slot) = tunnel.mode.lock() {
                    *slot = mode.to_string();
                }
                tunnel.running.store(true, Ordering::SeqCst);
                let tunnel = Arc::clone(tunnel);
                let api = cfg.api_base.clone();
                let token = cfg.bridge_token.clone();
                let models = cfg.models.clone();
                let local_host = cfg.local_host.clone();
                let local_port = cfg.local_port;
                let local = format!("http://{}", cfg.local_endpoint());
                let local_key = cfg.local_api_key.clone();
                let server_addr = frp.server_addr.clone();
                let tcp_port = frp.tcp_port;
                let mode_owned = mode.to_string();
                tokio::spawn(async move {
                    heartbeat_loop(
                        tunnel,
                        gen,
                        api,
                        channel_id,
                        token,
                        models,
                        local_host,
                        local_port,
                        local,
                        local_key,
                        server_addr,
                        tcp_port,
                        mode_owned,
                    )
                    .await;
                });
                return Ok(mode.to_string());
            }
            Err(e) => last_err = e,
        }
    }
    tunnel.stop().await;
    Err(last_err)
}

async fn supervise(
    tunnel: &Arc<FrpTunnel>,
    bin: &Path,
    cfg_path: &Path,
    mode: &'static str,
    gen: u64,
    on_exit: Option<Arc<dyn Fn(String) + Send + Sync>>,
) -> Result<(), String> {
    let mut child = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        child.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = child.arg("-c")
        .arg(cfg_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("启动 frpc 失败: {e}"))?;
    let stdout = child.stdout.take();
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    std::thread::spawn(move || {
        let Some(out) = stdout else {
            let _ = tx.send(Err("frpc 无日志输出".into()));
            return;
        };
        let reader = BufReader::new(out);
        for line in reader.lines().map_while(Result::ok) {
            let lower = line.to_lowercase();
            if lower.contains("start proxy success") {
                let _ = tx.send(Ok(()));
                // Keep draining so frpc does not block on a full pipe.
                continue;
            }
            if lower.contains("start error")
                || lower.contains("login to the server failed")
                || lower.contains("start proxy error")
            {
                let _ = tx.send(Err(format!("{mode}: {}", trim_log(&line))));
                continue;
            }
        }
        let _ = tx.send(Err(format!("{mode}: frpc 退出")));
    });

    let ready = tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(12)))
        .await;
    match ready {
        Ok(Ok(Ok(()))) => {
            let mut active = tunnel.child.lock().await;
            if tunnel.gen.load(Ordering::SeqCst) != gen {
                let _ = child.kill();
                let _ = child.wait();
                return Err("连接已取消".into());
            }
            *active = Some(child);
            watch_exit(Arc::clone(tunnel), gen, mode, on_exit);
            Ok(())
        }
        Ok(Ok(Err(e))) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            Err(format!("{mode} 握手超时"))
        }
    }
}

fn watch_exit(
    tunnel: Arc<FrpTunnel>,
    gen: u64,
    mode: &'static str,
    on_exit: Option<Arc<dyn Fn(String) + Send + Sync>>,
) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if tunnel.gen.load(Ordering::SeqCst) != gen {
                return;
            }
            let mut guard = tunnel.child.lock().await;
            let Some(child) = guard.as_mut() else {
                return;
            };
            match child.try_wait() {
                Ok(Some(_)) => {
                    drop(guard);
                    tunnel.running.store(false, Ordering::SeqCst);
                    if tunnel.gen.load(Ordering::SeqCst) == gen {
                        if let Some(cb) = &on_exit {
                            cb(format!("{mode} 隧道已断开"));
                        }
                    }
                    return;
                }
                Ok(None) => {}
                Err(_) => return,
            }
        }
    });
}

fn trim_log(s: &str) -> String {
    let s = strip_ansi(s).replace('\n', " ");
    let s = s.trim().to_string();
    if let Some((at, _)) = s.char_indices().nth(180) {
        format!("{}…", &s[..at])
    } else {
        s
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for next in chars.by_ref() {
                if next == 'm' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn is_stale_proxy(err: &str) -> bool {
    let lower = err.to_lowercase();
    lower.contains("already exists")
}

/// Resolve only our packaged executable or an explicitly configured override.
fn frpc_bin() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("DEMUXHUB_FRPC") {
        let path = PathBuf::from(path);
        if path.is_absolute() && path.is_file() {
            return Ok(path);
        }
        return Err("DEMUXHUB_FRPC 应指向可执行文件的绝对路径".into());
    }
    let name = format!("demuxhub-frpc{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(name);
    if path.is_file() {
        Ok(path)
    } else {
        Err("缺少内置 frpc，请重新安装完整的 DemuxHUB Bridge，或选择 WSS。".into())
    }
}

pub fn check_install() -> Result<(), String> {
    let result = Command::new(frpc_bin()?).arg("-v").output().map_err(|e| e.to_string())?;
    if result.status.success() && String::from_utf8_lossy(&result.stdout).trim() == "0.61.1" {
        Ok(())
    } else {
        Err("frpc 自检失败".into())
    }
}

fn write_frpc_toml(
    cfg: &AppConfig,
    frp: &FrpSettings,
    mode: &str,
    server_port: u16,
    local_port: u16,
    host: &str,
) -> Result<tempfile::TempPath, String> {
    let channel_id = cfg.channel_id.unwrap_or(0);
    let dir = AppConfig::config_dir().join("frp");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // frpc reads this once during startup. Remove it when the handshake finishes.
    let path = tempfile::Builder::new().prefix("bridge-").suffix(".toml")
        .tempfile_in(dir).map_err(|e| e.to_string())?.into_temp_path();
    let quote = |s: &str| serde_json::to_string(s).expect("serialize string");
    let host = quote(host);
    let body = format!(
        r#"serverAddr = {addr}
serverPort = {server_port}
loginFailExit = true
log.to = "console"
log.level = "info"

auth.method = "token"
auth.token = {token}

transport.protocol = "{mode}"
# TCPMux is on by default, which disables Ping. Send one anyway so a
# positive frps heartbeatTimeout cannot drop a live tunnel.
transport.heartbeatInterval = 10

[[proxies]]
name = "ch-{channel_id}"
type = "http"
localIP = "127.0.0.1"
localPort = {local_port}
customDomains = [{host}]
metadatas.channel_id = "{channel_id}"
metadatas.bridge_token = {bridge_token}
"#,
        addr = quote(frp.server_addr.trim()),
        token = quote(frp.token.trim()),
        bridge_token = quote(cfg.bridge_token.trim()),
    );
    std::fs::write(&path, body).map_err(|e| e.to_string())?;
    Ok(path)
}

async fn spawn_injector(
    upstream_host: String,
    upstream_port: u16,
    api_key: String,
    metrics: Arc<MetricsHub>,
) -> Result<(u16, tokio::task::JoinHandle<()>), String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("本地转发端口失败: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                break;
            };
            let host = upstream_host.clone();
            let key = api_key.clone();
            let metrics = Arc::clone(&metrics);
            tokio::spawn(async move {
                let _ = inject_one(sock, &host, upstream_port, &key, metrics).await;
            });
        }
    });
    Ok((port, handle))
}

struct ProxyCount {
    metrics: Arc<MetricsHub>,
    started: Instant,
    method: String,
    path: String,
    finished: bool,
}

impl ProxyCount {
    fn new(metrics: Arc<MetricsHub>) -> Self {
        metrics.begin_proxy();
        Self {
            metrics,
            started: Instant::now(),
            method: "GET".into(),
            path: "/".into(),
            finished: false,
        }
    }

    fn finish(&mut self, ok: bool, error: impl Into<String>) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.metrics.end_proxy(
            self.method.clone(),
            self.path.clone(),
            if ok { 200 } else { 0 },
            ok,
            self.started.elapsed().as_millis() as u64,
            error.into(),
        );
    }
}

impl Drop for ProxyCount {
    fn drop(&mut self) {
        self.finish(true, "");
    }
}

async fn inject_one(
    mut inbound: TcpStream,
    upstream_host: &str,
    upstream_port: u16,
    api_key: &str,
    metrics: Arc<MetricsHub>,
) -> Result<(), ()> {
    let mut count = ProxyCount::new(metrics);
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = match inbound.read(&mut tmp).await {
            Ok(0) | Err(_) => {
                count.finish(false, "客户端提前断开");
                return Err(());
            }
            Ok(n) => n,
        };
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            count.finish(false, "请求头过大");
            return Err(());
        }
    };
    let (method, path) = request_line(&buf[..header_end]);
    count.method = method;
    count.path = path;
    let rest = buf[header_end..].to_vec();
    let head = rewrite_headers(&buf[..header_end], upstream_host, upstream_port, api_key);
    let plan = body_plan(&buf[..header_end]);
    let mut upstream = match TcpStream::connect((upstream_host, upstream_port)).await {
        Ok(stream) => stream,
        Err(e) => {
            count.finish(false, format!("本机模型不可达: {e}"));
            return Err(());
        }
    };
    if upstream.write_all(&head).await.is_err() {
        count.finish(false, "写入本机模型失败");
        return Err(());
    }
    // Finish the request body before reading the response. A long prompt makes
    // the client half-close as soon as the body is uploaded, while the model
    // is still thinking. Racing the two directions drops that response.
    if forward_body(&mut inbound, &mut upstream, &rest, plan)
        .await
        .is_err()
    {
        count.finish(false, "长上下文请求体没有传完");
        return Err(());
    }
    // Do not half-close the request. oMLX treats that FIN as an abort and
    // closes without a response, which the playground shows as openai_error.
    if tokio::io::copy(&mut upstream, &mut inbound).await.is_err() {
        count.finish(false, "读取模型响应失败");
        return Err(());
    }
    count.finish(true, "");
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum BodyPlan {
    Fixed(u64),
    Chunked,
    UntilClose,
}

fn body_plan(header: &[u8]) -> BodyPlan {
    let text = String::from_utf8_lossy(header);
    let mut lines = text.split("\r\n");
    let method = lines
        .next()
        .unwrap_or("")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let mut length = None;
    let mut chunked = false;
    for line in lines {
        let lower = line.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            if let Ok(n) = value.trim().parse::<u64>() {
                length = Some(n);
            }
        } else if lower.starts_with("transfer-encoding:") && lower.contains("chunked") {
            chunked = true;
        }
    }
    // Content-Length is the raw body. Some proxies also leave
    // Transfer-Encoding: chunked on the same request; waiting for a chunk
    // terminator then never forwards the prompt, so oMLX never starts.
    if let Some(n) = length {
        BodyPlan::Fixed(n)
    } else if chunked {
        BodyPlan::Chunked
    } else if method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD") {
        BodyPlan::Fixed(0)
    } else {
        BodyPlan::UntilClose
    }
}

async fn forward_body(
    inbound: &mut TcpStream,
    upstream: &mut TcpStream,
    rest: &[u8],
    plan: BodyPlan,
) -> Result<(), ()> {
    match plan {
        BodyPlan::Fixed(n) => write_exact(inbound, upstream, rest, n).await,
        BodyPlan::Chunked => write_chunked(inbound, upstream, rest).await,
        BodyPlan::UntilClose => {
            if !rest.is_empty() {
                upstream.write_all(rest).await.map_err(|_| ())?;
            }
            tokio::io::copy(inbound, upstream)
                .await
                .map(|_| ())
                .map_err(|_| ())
        }
    }
}

async fn write_exact(
    inbound: &mut TcpStream,
    upstream: &mut TcpStream,
    rest: &[u8],
    mut left: u64,
) -> Result<(), ()> {
    let take = std::cmp::min(rest.len() as u64, left) as usize;
    if take > 0 {
        upstream.write_all(&rest[..take]).await.map_err(|_| ())?;
        left -= take as u64;
    }
    let mut buf = [0u8; 32 * 1024];
    while left > 0 {
        let want = std::cmp::min(buf.len() as u64, left) as usize;
        let n = inbound.read(&mut buf[..want]).await.map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        upstream.write_all(&buf[..n]).await.map_err(|_| ())?;
        left -= n as u64;
    }
    Ok(())
}

async fn write_chunked(
    inbound: &mut TcpStream,
    upstream: &mut TcpStream,
    rest: &[u8],
) -> Result<(), ()> {
    let mut pending = rest.to_vec();
    loop {
        if let Some(done) = chunked_prefix_len(&pending) {
            upstream.write_all(&pending[..done]).await.map_err(|_| ())?;
            return Ok(());
        }
        if let Some(stable) = chunked_stable_len(&pending) {
            if stable > 0 {
                upstream.write_all(&pending[..stable]).await.map_err(|_| ())?;
                pending.drain(..stable);
            }
        }
        let mut buf = [0u8; 32 * 1024];
        let n = inbound.read(&mut buf).await.map_err(|_| ())?;
        if n == 0 {
            return Err(());
        }
        pending.extend_from_slice(&buf[..n]);
        if pending.len() > 32 * 1024 * 1024 {
            return Err(());
        }
    }
}

/// Bytes at the front of `buf` that form complete chunks and can be forwarded
/// before the terminating chunk arrives.
fn chunked_stable_len(buf: &[u8]) -> Option<usize> {
    let mut i = 0;
    let mut stable = 0;
    loop {
        if i >= buf.len() {
            return Some(stable);
        }
        let Some(crlf) = buf[i..].windows(2).position(|w| w == b"\r\n") else {
            return Some(stable);
        };
        let Ok(line) = std::str::from_utf8(&buf[i..i + crlf]) else {
            return Some(stable);
        };
        let size_hex = line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_hex, 16) else {
            return Some(stable);
        };
        if size == 0 {
            return Some(stable);
        }
        let data_at = i + crlf + 2;
        let Some(next) = data_at.checked_add(size).and_then(|n| n.checked_add(2)) else {
            return Some(stable);
        };
        if buf.len() < next {
            return Some(stable);
        }
        i = next;
        stable = i;
    }
}

/// Byte length of one complete chunked body at the start of `buf`.
fn chunked_prefix_len(buf: &[u8]) -> Option<usize> {
    let mut i = 0;
    loop {
        let crlf = buf[i..].windows(2).position(|w| w == b"\r\n")?;
        let line = std::str::from_utf8(&buf[i..i + crlf]).ok()?;
        let size_hex = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16).ok()?;
        let data_at = i + crlf + 2;
        if size == 0 {
            let rest = buf.get(data_at..)?;
            if let Some(trailer) = rest.windows(4).position(|w| w == b"\r\n\r\n") {
                return Some(data_at + trailer + 4);
            }
            if rest.starts_with(b"\r\n") {
                return Some(data_at + 2);
            }
            return None;
        }
        let next = data_at.checked_add(size)?.checked_add(2)?;
        if buf.len() < next {
            return None;
        }
        i = next;
    }
}

fn request_line(raw: &[u8]) -> (String, String) {
    let text = String::from_utf8_lossy(raw);
    let line = text.split("\r\n").next().unwrap_or("");
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    (method, path)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

fn rewrite_headers(raw: &[u8], host: &str, port: u16, api_key: &str) -> Vec<u8> {
    let text = String::from_utf8_lossy(raw);
    let mut lines = text.split("\r\n").filter(|l| !l.is_empty()).collect::<Vec<_>>();
    let mut out: Vec<String> = Vec::new();
    for (i, line) in lines.drain(..).enumerate() {
        if i == 0 {
            out.push(line.to_string());
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("host:")
            || lower.starts_with("authorization:")
            || lower.starts_with("x-api-key:")
            || lower.starts_with("connection:")
        {
            continue;
        }
        out.push(line.to_string());
    }
    out.push(format!("Host: {host}:{port}"));
    out.push("Connection: close".to_string());
    if !api_key.trim().is_empty() {
        out.push(format!("Authorization: Bearer {}", api_key.trim()));
    }
    let mut bytes = out.join("\r\n").into_bytes();
    bytes.extend_from_slice(b"\r\n\r\n");
    bytes
}

pub async fn notify_offline(cfg: &AppConfig) {
    let Some(channel_id) = cfg.channel_id else {
        return;
    };
    if cfg.bridge_token.trim().is_empty() {
        return;
    }
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
    else {
        return;
    };
    let url = format!(
        "{}/api/bridge/frp/offline",
        cfg.api_base.trim_end_matches('/')
    );
    let _ = client
        .post(url)
        .json(&serde_json::json!({
            "channel_id": channel_id,
            "token": cfg.bridge_token,
        }))
        .send()
        .await;
}

async fn heartbeat_loop(
    tunnel: Arc<FrpTunnel>,
    gen: u64,
    api_base: String,
    channel_id: i64,
    token: String,
    mut models: String,
    local_host: String,
    local_port: u16,
    local_base: String,
    local_api_key: String,
    server_addr: String,
    tcp_port: u16,
    mode: String,
) {
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    else {
        return;
    };
    let url = format!("{}/api/bridge/frp/sync", api_base.trim_end_matches('/'));
    loop {
        if tunnel.gen.load(Ordering::SeqCst) != gen {
            return;
        }
        probe_tunnel_rtt(&tunnel.metrics, &server_addr, tcp_port).await;
        probe_local_rtt(&tunnel.metrics, &local_base, &local_api_key).await;
        let host = local_host.clone();
        let key = local_api_key.clone();
        let current = models.clone();
        if let Ok(result) = tokio::task::spawn_blocking(move || {
            let mut probe_cfg = crate::config::AppConfig::default();
            probe_cfg.local_host = host;
            probe_cfg.local_port = local_port;
            probe_cfg.local_api_key = key;
            crate::node_api::fetch_local_models(&probe_cfg)
        })
        .await
        {
            models = crate::node_api::apply_model_probe(&current, result);
        }
        let _ = client
            .post(&url)
            .json(&serde_json::json!({
                "channel_id": channel_id,
                "token": token,
                "models": models,
                "local_base": local_base,
                "transport": mode,
            }))
            .send()
            .await;
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}

async fn probe_tunnel_rtt(metrics: &MetricsHub, addr: &str, port: u16) {
    if addr.is_empty() || port == 0 {
        return;
    }
    let started = Instant::now();
    match tokio::time::timeout(Duration::from_secs(3), TcpStream::connect((addr, port))).await {
        Ok(Ok(stream)) => {
            drop(stream);
            metrics.set_tunnel_rtt(started.elapsed().as_millis() as u64);
        }
        _ => {}
    }
}

async fn probe_local_rtt(metrics: &MetricsHub, local_base: &str, api_key: &str) {
    let url = format!("{}/v1/models", local_base.trim_end_matches('/'));
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .build()
    else {
        return;
    };
    let mut req = client.get(url);
    if !api_key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", api_key.trim()));
    }
    let started = Instant::now();
    match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            metrics.set_local_rtt(Some(started.elapsed().as_millis() as u64));
        }
        _ => metrics.set_local_rtt(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_truncation_preserves_unicode() {
        let line = "桥".repeat(200);
        assert_eq!(trim_log(&line), format!("{}…", "桥".repeat(180)));
    }
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn rewrites_auth_and_host() {
        let raw = b"POST /v1/chat/completions HTTP/1.1\r\nHost: ch-6.bridge.internal\r\nAuthorization: Bearer sk-user\r\nContent-Length: 2\r\n\r\n";
        let out = String::from_utf8(rewrite_headers(raw, "127.0.0.1", 8000, "local-key")).unwrap();
        assert!(out.contains("Host: 127.0.0.1:8000"));
        assert!(out.contains("Authorization: Bearer local-key"));
        assert!(!out.contains("sk-user"));
        assert!(out.contains("Content-Length: 2"));
        assert!(out.contains("Connection: close"));
        assert!(out.ends_with("\r\n\r\n"));
    }

    #[test]
    fn long_prompt_uses_content_length() {
        let header = b"POST /v1/chat/completions HTTP/1.1\r\nContent-Length: 155690\r\nTransfer-Encoding: chunked\r\n\r\n";
        assert_eq!(body_plan(header), BodyPlan::Fixed(155690));
    }

    #[test]
    fn complete_chunks_can_be_forwarded_before_the_end() {
        let raw = b"5\r\nhello\r\n";
        assert_eq!(chunked_stable_len(raw), Some(raw.len()));
        assert_eq!(chunked_stable_len(b"5\r\nhel"), Some(0));
    }

    #[tokio::test]
    async fn injector_forwards_body_and_response() {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = upstream.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut sock, _) = upstream.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            loop {
                let n = sock.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.ends_with(b"hello-body") {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&buf);
            assert!(text.contains("POST /v1/chat/completions"));
            assert!(text.contains("hello-body"));
            let resp = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
            sock.write_all(resp).await.unwrap();
        });

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let metrics = Arc::new(MetricsHub::new());
        let bridge = tokio::spawn(async move {
            let (inbound, _) = listener.accept().await.unwrap();
            let _ = inject_one(inbound, "127.0.0.1", port, "", metrics).await;
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        let body = b"hello-body";
        let req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        client.write_all(req.as_bytes()).await.unwrap();
        client.write_all(body).await.unwrap();
        client.shutdown().await.unwrap();
        let mut resp = Vec::new();
        client.read_to_end(&mut resp).await.unwrap();
        let text = String::from_utf8_lossy(&resp);
        assert!(text.contains("200 OK"), "{text}");
        assert!(text.contains("ok"), "{text}");
        server.await.unwrap();
        bridge.await.unwrap();
    }

    #[test]
    fn chunked_body_ends_at_zero_chunk() {
        let raw = b"5\r\nhello\r\n0\r\n\r\n";
        assert_eq!(chunked_prefix_len(raw), Some(raw.len()));
        assert_eq!(chunked_prefix_len(b"5\r\nhello\r\n"), None);
    }
}
