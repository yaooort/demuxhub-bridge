mod config;
mod discover;
mod frp_tunnel;
mod metrics;
mod node_api;
mod state;
mod ws_tunnel;

use config::AppConfig;
use discover::LocalEndpoint;
use state::{BridgeState, BridgeStatus};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, WindowEvent,
};

#[tauri::command]
async fn get_config(state: tauri::State<'_, BridgeState>) -> Result<AppConfig, String> {
    let mut cfg = state.config.lock().await.clone();
    cfg.normalize();
    Ok(cfg)
}

#[tauri::command]
async fn save_config(
    state: tauri::State<'_, BridgeState>,
    mut config: AppConfig,
) -> Result<AppConfig, String> {
    config.normalize();
    config.save()?;
    *state.config.lock().await = config.clone();
    state
        .set_message(format!(
            "配置已保存 · API={} · 本机={} · 自动重连={}",
            config.api_base,
            config.local_endpoint(),
            if config.auto_reconnect { "开" } else { "关" }
        ))
        .await;
    Ok(config)
}

#[tauri::command]
fn scan_endpoints() -> Vec<LocalEndpoint> {
    discover::scan_local_endpoints()
}

#[tauri::command]
async fn get_status(state: tauri::State<'_, BridgeState>) -> Result<BridgeStatus, String> {
    Ok(state.status().await)
}

#[tauri::command]
async fn diagnose_bridge(
    state: tauri::State<'_, BridgeState>,
) -> Result<node_api::DiagnoseReport, String> {
    let mut cfg = state.config.lock().await.clone();
    cfg.normalize();
    let report = tokio::task::spawn_blocking(move || node_api::diagnose(&cfg))
        .await
        .map_err(|e| e.to_string())?;
    state
        .set_message(if report.ok {
            "诊断通过，可以上线".to_string()
        } else {
            "诊断发现问题，请查看下方结果".to_string()
        })
        .await;
    Ok(report)
}

async fn prepare_config(state: &BridgeState, refresh_remote: bool) -> Result<AppConfig, String> {
    let mut cfg = state.config.lock().await.clone();
    cfg.normalize();

    if refresh_remote && !cfg.access_token.trim().is_empty() {
        state.set_message("正在开通/刷新本地节点…").await;
        let info = tokio::task::spawn_blocking({
            let cfg = cfg.clone();
            move || node_api::fetch_or_create_node(&cfg)
        })
        .await
        .map_err(|e| e.to_string())??;
        cfg.channel_id.replace(info.channel_id);
        cfg.bridge_token = info.bridge_token;
        cfg.suffix = info.suffix;
        *state.frp_cfg.lock().await = info.frp.clone();
        if cfg.models.trim().is_empty() {
            if let Some(m) = info.models.filter(|s| !s.is_empty()) {
                cfg.models = m;
            }
        }
        state
            .set_message(format!(
                "节点就绪 suffix={} channel_id={}",
                cfg.suffix,
                cfg.channel_id.unwrap_or_default()
            ))
            .await;
    }

    state.set_message("正在探测本机模型…").await;
    match tokio::task::spawn_blocking({
        let cfg = cfg.clone();
        move || node_api::fetch_local_models(&cfg)
    })
    .await
    {
        Ok(Ok(models)) => {
            // An empty list is a successful probe and replaces the old models.
            cfg.models = models;
            state
                .set_message(format!("已同步本机模型: {}", cfg.models))
                .await;
        }
        Ok(Err(err)) => {
            state
                .set_message(format!(
                    "警告: 本机 {}:{} 探测失败({err})，保留已有模型并尝试上线",
                    cfg.local_host, cfg.local_port
                ))
                .await;
        }
        Err(err) => {
            state
                .set_message(format!(
                    "警告: 本机模型探测任务失败({err})，保留已有模型并尝试上线"
                ))
                .await;
        }
    }

    if cfg.channel_id.is_none() || cfg.bridge_token.trim().is_empty() {
        return Err(
            "请填写 Access Token（控制台「安全与访问」），或手动填写 channel_id + bridge_token"
                .into(),
        );
    }

    if state.frp_cfg.lock().await.is_none() {
        let cfg2 = cfg.clone();
        if let Ok(Ok(Some(frp))) =
            tokio::task::spawn_blocking(move || node_api::fetch_frp_bootstrap(&cfg2)).await
        {
            *state.frp_cfg.lock().await = Some(frp);
        }
    }

    cfg.save()?;
    *state.config.lock().await = cfg.clone();
    Ok(cfg)
}

fn disconnect_watcher(app: AppHandle) -> Arc<dyn Fn(String) + Send + Sync> {
    Arc::new(move |msg: String| {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            {
                let state = app.state::<BridgeState>();
                state.set_message(msg).await;
            }
            schedule_reconnect_if_needed(app).await;
        });
    })
}

async fn schedule_reconnect_if_needed(app: AppHandle) {
    let gen = {
        let state = app.state::<BridgeState>();
        if !state.want_online.load(Ordering::SeqCst) {
            return;
        }
        let cfg = state.config.lock().await.clone();
        if !cfg.auto_reconnect {
            state
                .set_message("连接已断开（自动重连已关闭，请手动上线）")
                .await;
            return;
        }
        if state.is_linked() {
            return;
        }
        // Only one reconnect loop at a time.
        if state.reconnecting.swap(true, Ordering::SeqCst) {
            return;
        }
        state.reconnect_gen.load(Ordering::SeqCst)
    };

    tauri::async_runtime::spawn(async move {
        let mut delay = Duration::from_secs(2);
        let max_delay = Duration::from_secs(60);
        let mut attempt: u32 = 0;

        loop {
            attempt += 1;
            {
                let state = app.state::<BridgeState>();
                if !state.want_online.load(Ordering::SeqCst)
                    || state.reconnect_gen.load(Ordering::SeqCst) != gen
                {
                    state.reconnecting.store(false, Ordering::SeqCst);
                    return;
                }
                if state.is_linked() {
                    state.reconnecting.store(false, Ordering::SeqCst);
                    return;
                }
                let limit = {
                    let cfg = state.config.lock().await;
                    cfg.reconnect_limit
                };
                let progress = if limit == 0 {
                    format!("第 {attempt} 次")
                } else {
                    format!("第 {attempt}/{limit} 次")
                };
                state
                    .set_message(format!(
                        "连接已断开，{}s 后自动重连（{progress}）…",
                        delay.as_secs()
                    ))
                    .await;
            }

            tokio::time::sleep(delay).await;

            {
                let state = app.state::<BridgeState>();
                if !state.want_online.load(Ordering::SeqCst)
                    || state.reconnect_gen.load(Ordering::SeqCst) != gen
                {
                    state.reconnecting.store(false, Ordering::SeqCst);
                    return;
                }
                if state.is_linked() {
                    state.reconnecting.store(false, Ordering::SeqCst);
                    return;
                }
            }

            let limit = {
                let state = app.state::<BridgeState>();
                let cfg = state.config.lock().await;
                cfg.reconnect_limit
            };
            if limit > 0 && attempt > limit {
                let state = app.state::<BridgeState>();
                state.reconnecting.store(false, Ordering::SeqCst);
                state
                    .set_message(format!("已达到重连上限（{limit} 次），请手动上线"))
                    .await;
                return;
            }
            let allow_switch = {
                let state = app.state::<BridgeState>();
                let cfg = state.config.lock().await;
                cfg.reconnect_switch_protocol
            };
            match bring_online(&app, attempt <= 1 || attempt % 5 == 0, allow_switch).await {
                Ok(()) => {
                    let state = app.state::<BridgeState>();
                    state.reconnecting.store(false, Ordering::SeqCst);
                    let cfg = state.config.lock().await.clone();
                    let cap = if cfg.reconnect_limit == 0 {
                        format!("第 {attempt} 次")
                    } else {
                        format!("第 {attempt}/{} 次", cfg.reconnect_limit)
                    };
                    state
                        .set_message(format!(
                            "已自动重连 {} → {} （{cap}）",
                            cfg.local_endpoint(),
                            cfg.public_api_base()
                        ))
                        .await;
                    return;
                }
                Err(e) => {
                    let state = app.state::<BridgeState>();
                    let cap = if limit == 0 {
                        format!("第 {attempt} 次")
                    } else {
                        format!("第 {attempt}/{limit} 次")
                    };
                    state
                        .set_message(format!("{cap}重连失败: {e}"))
                        .await;
                    if limit > 0 && attempt >= limit {
                        state.reconnecting.store(false, Ordering::SeqCst);
                        state
                            .set_message(format!("已达到重连上限（{limit} 次），请手动上线"))
                            .await;
                        return;
                    }
                    delay = (delay * 2).min(max_delay);
                }
            }
        }
    });
}

async fn bring_online(
    app: &AppHandle,
    refresh_remote: bool,
    allow_switch: bool,
) -> Result<(), String> {
    let state = app.state::<BridgeState>();
    let cfg = prepare_config(&state, refresh_remote).await?;
    state.frp.stop().await;
    state.tunnel.stop().await;
    let frp_cfg = state.frp_cfg.lock().await.clone();
    let on_disconnect = disconnect_watcher(app.clone());
    let want_wss = cfg.preferred_transport == "wss";

    if !want_wss {
        if let Some(frp) = frp_cfg.clone().filter(|item| item.enabled && !item.token.is_empty()) {
            let connecting: String = if allow_switch {
                "正在连接 QUIC，失败后可更换协议…".into()
            } else {
                "正在连接 QUIC…".into()
            };
            state.set_message(connecting).await;
            match frp_tunnel::connect_frp(
                &state.frp,
                &cfg,
                &frp,
                Some(on_disconnect.clone()),
                allow_switch,
            )
            .await
            {
                Ok(mode) => {
                    let label = if mode == "quic" { "QUIC" } else { "TCP" };
                    state
                        .set_message(format!(
                            "已上线 · 传输 {label} · {} → {}",
                            cfg.local_endpoint(),
                            cfg.public_api_base()
                        ))
                        .await;
                    return Ok(());
                }
                Err(e) if allow_switch => {
                    state
                        .set_message(format!("QUIC 未连上（{e}），更换为 WSS"))
                        .await;
                }
                Err(e) => return Err(e),
            }
        } else if !allow_switch {
            return Err("服务器未开启 QUIC".into());
        }
        return start_wss(&state, cfg, on_disconnect).await;
    }

    state
        .set_message(format!("正在连接 WSS {} …", cfg.ws_url()))
        .await;
    match state.tunnel.start(cfg.clone(), Some(on_disconnect.clone())).await {
        Ok(()) => {
            state
                .set_message(format!(
                    "已上线 · 传输 WSS · {} → {}",
                    cfg.local_endpoint(),
                    cfg.public_api_base()
                ))
                .await;
            Ok(())
        }
        Err(e) if allow_switch => {
            state
                .set_message(format!("WSS 未连上（{e}），更换为 QUIC"))
                .await;
            if let Some(frp) = frp_cfg.filter(|item| item.enabled && !item.token.is_empty()) {
                match frp_tunnel::connect_frp(&state.frp, &cfg, &frp, Some(on_disconnect), true)
                    .await
                {
                    Ok(mode) => {
                        let label = if mode == "quic" { "QUIC" } else { "TCP" };
                        state
                            .set_message(format!(
                                "已上线 · 传输 {label} · {} → {}",
                                cfg.local_endpoint(),
                                cfg.public_api_base()
                            ))
                            .await;
                        Ok(())
                    }
                    Err(err) => Err(err),
                }
            } else {
                Err(e)
            }
        }
        Err(e) => Err(e),
    }
}

async fn start_wss(
    state: &BridgeState,
    cfg: AppConfig,
    on_disconnect: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<(), String> {
    state
        .set_message(format!("正在连接 WSS {} …", cfg.ws_url()))
        .await;
    state.tunnel.start(cfg.clone(), Some(on_disconnect)).await?;
    state
        .set_message(format!(
            "已上线 · 传输 WSS · {} → {}",
            cfg.local_endpoint(),
            cfg.public_api_base()
        ))
        .await;
    Ok(())
}

#[tauri::command]
async fn start_bridge(
    app: AppHandle,
    state: tauri::State<'_, BridgeState>,
) -> Result<BridgeStatus, String> {
    state.want_online.store(true, Ordering::SeqCst);
    state.reconnecting.store(false, Ordering::SeqCst);
    // New "session" so any older reconnect loop exits.
    state.reconnect_gen.fetch_add(1, Ordering::SeqCst);

    bring_online(&app, true, false).await?;

    let cfg = state.config.lock().await.clone();
    let mode = state.frp.mode().await;
    if mode.is_empty() {
        state
            .set_message(format!(
                "已上线 · 传输 WebSocket · {} → {} （suffix={}{}）",
                cfg.local_endpoint(),
                cfg.public_api_base(),
                cfg.suffix,
                if cfg.auto_reconnect {
                    " · 断线自动重连"
                } else {
                    ""
                }
            ))
            .await;
    }
    Ok(state.status().await)
}

#[tauri::command]
async fn stop_bridge(state: tauri::State<'_, BridgeState>) -> Result<BridgeStatus, String> {
    state.cancel_reconnect();
    {
        let cfg = state.config.lock().await.clone();
        frp_tunnel::notify_offline(&cfg).await;
    }
    state.frp.stop().await;
    state.tunnel.stop().await;
    state.set_message("已断开隧道").await;
    Ok(state.status().await)
}

#[tauri::command]
async fn get_earnings(
    state: tauri::State<'_, BridgeState>,
) -> Result<node_api::EarningStats, String> {
    let mut cfg = state.config.lock().await.clone();
    cfg.normalize();
    tokio::task::spawn_blocking(move || node_api::fetch_earnings(&cfg))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-install")) {
        if let Err(error) = frp_tunnel::check_install() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        println!("DemuxHUB Bridge {} / frpc OK", env!("CARGO_PKG_VERSION"));
        return;
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(BridgeState::new())
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            scan_endpoints,
            get_status,
            diagnose_bridge,
            start_bridge,
            stop_bridge,
            get_earnings
        ])
        .setup(|app| {
            let show_i = MenuItem::with_id(app, "show", "显示窗口", true, None::<&str>)?;
            let connect_i = MenuItem::with_id(app, "connect", "上线", true, None::<&str>)?;
            let disconnect_i = MenuItem::with_id(app, "disconnect", "下线", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &connect_i, &disconnect_i, &quit_i])?;

            let _tray = TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("DemuxHUB Local Bridge")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.unminimize();
                            let _ = w.set_focus();
                        }
                    }
                    "connect" => {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = handle.state::<BridgeState>();
                            let _ = start_bridge(handle.clone(), state).await;
                        });
                    }
                    "disconnect" => {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = handle.state::<BridgeState>();
                            let _ = stop_bridge(state).await;
                        });
                    }
                    "quit" => {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let state = handle.state::<BridgeState>();
                            state.cancel_reconnect();
                            {
                                let cfg = state.config.lock().await.clone();
                                frp_tunnel::notify_offline(&cfg).await;
                            }
                            state.frp.stop().await;
                            state.tunnel.stop().await;
                            handle.exit(0);
                        });
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                })
                .build(app)?;

            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title("DemuxHUB Local Bridge");
                let window_ = window.clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        // Some Linux desktops have no notification area.
                        #[cfg(target_os = "linux")]
                        let _ = window_.minimize();
                        #[cfg(not(target_os = "linux"))]
                        let _ = window_.hide();
                    }
                });
            }

            // Keep tray tooltip in sync with live metrics.
            let tray_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    {
                        let state = tray_handle.state::<BridgeState>();
                        let tip = state.tray_tooltip();
                        if let Some(tray) = tray_handle.tray_by_id("main") {
                            let _ = tray.set_tooltip(Some(&tip));
                        }
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            });

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let state = handle.state::<BridgeState>();
                let cfg = state.config.lock().await.clone();
                if cfg.auto_connect
                    && (!cfg.access_token.is_empty()
                        || (cfg.channel_id.is_some() && !cfg.bridge_token.is_empty()))
                {
                    let _ = start_bridge(handle.clone(), state).await;
                }
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error building DemuxHUB Bridge")
        .run(|handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                let state = handle.state::<BridgeState>();
                state.cancel_reconnect();
                tauri::async_runtime::block_on(state.frp.stop());
            }
        });
}
