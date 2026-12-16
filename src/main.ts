import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";

type AppConfig = {
  api_base: string;
  access_token: string;
  channel_id?: number | null;
  bridge_token: string;
  suffix: string;
  local_host: string;
  local_port: number;
  models: string;
  local_api_key: string;
  auto_connect: boolean;
  auto_reconnect: boolean;
  preferred_transport: string;
  reconnect_limit: number;
  reconnect_switch_protocol: boolean;
};

type RecentRequest = {
  timeMs: number;
  method: string;
  path: string;
  status: number;
  elapsedMs: number;
  ok: boolean;
  error: string;
};

type BridgeMetrics = {
  activeConnections: number;
  todayRequests: number;
  todayErrors: number;
  totalRequests: number;
  tunnelRttMs?: number | null;
  localRttMs?: number | null;
  lastProxyMs?: number | null;
  lastError: string;
  recent: RecentRequest[];
  dayKey: string;
};

type BridgeStatus = {
  online: boolean;
  channelId?: number | null;
  suffix: string;
  publicApiBase: string;
  localEndpoint: string;
  wsUrl: string;
  message: string;
  models: string;
  metrics: BridgeMetrics;
  wantOnline: boolean;
  reconnecting: boolean;
  autoReconnect: boolean;
  transport?: string;
};

type LocalEndpoint = {
  name: string;
  host: string;
  port: number;
  kind: string;
  channel_type: number;
  reachable: boolean;
  models?: string | null;
  note?: string | null;
  api_key?: string | null;
};

type EarningStats = {
  total_provider_quota: number;
  today_provider_quota: number;
  total_calls: number;
  today_calls: number;
};

type DiagnoseReport = {
  ok: boolean;
  apiBase: string;
  wsUrl: string;
  steps: string[];
};

function el<T extends HTMLElement>(id: string): T | null {
  return document.getElementById(id) as T | null;
}

function mustEl<T extends HTMLElement>(id: string): T {
  const node = el<T>(id);
  if (!node) throw new Error(`页面缺少 #${id}，请重新安装最新版 Bridge`);
  return node;
}

function errText(e: unknown): string {
  if (e == null) return "未知错误";
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message || String(e);
  if (typeof e === "object") {
    const o = e as Record<string, unknown>;
    if (typeof o.message === "string") return o.message;
    if (typeof o.error === "string") return o.error;
    try {
      return JSON.stringify(e);
    } catch {
      return String(e);
    }
  }
  return String(e);
}

function toast(msg: string, kind: "ok" | "err" | "info" = "info") {
  const box = el<HTMLDivElement>("toast");
  if (!box) return;
  box.textContent = msg;
  box.className = `toast ${kind}`;
  window.clearTimeout((toast as unknown as { _t?: number })._t);
  (toast as unknown as { _t?: number })._t = window.setTimeout(() => {
    box.classList.add("hidden");
  }, 3200);
}

function setBusy(busy: boolean, label?: string) {
  const ids = [
    "btn-start",
    "btn-stop",
    "btn-scan",
    "btn-save",
    "btn-diagnose",
    "btn-copy-api",
    "btn-refresh-earn",
  ];
  for (const id of ids) {
    const btn = el<HTMLButtonElement>(id);
    if (btn) btn.disabled = busy;
  }
  if (busy && label) {
    const msg = el<HTMLParagraphElement>("status-msg");
    if (msg) msg.textContent = label;
    const pill = el<HTMLDivElement>("status-pill");
    if (pill) {
      pill.textContent = "处理中";
      pill.className = "pill busy";
    }
  }
}

function quotaUsd(q: number): string {
  const usd = q / 500000;
  return `$${usd.toFixed(4)}`;
}

function msLabel(v?: number | null): string {
  if (v == null || Number.isNaN(v)) return "—";
  if (v < 1000) return `${Math.round(v)} ms`;
  return `${(v / 1000).toFixed(1)} s`;
}

function normalizeApiBase(raw: string): string {
  let base = raw.trim();
  if (!base) return "https://api.demuxhub.com";
  const uIdx = base.indexOf("/u/");
  if (uIdx >= 0) base = base.slice(0, uIdx);
  while (base.endsWith("/v1")) base = base.slice(0, -3).replace(/\/$/, "");
  return base.replace(/\/$/, "") || "https://api.demuxhub.com";
}

function maskToken(raw: string): string {
  const t = raw.trim();
  if (!t) return "—";
  if (t.length <= 10) return "••••";
  return `${t.slice(0, 4)}…${t.slice(-4)}`;
}

function readConfig(): AppConfig {
  const channelRaw = mustEl<HTMLInputElement>("channel_id").value.trim();
  return {
    api_base: normalizeApiBase(mustEl<HTMLInputElement>("api_base").value),
    access_token: mustEl<HTMLInputElement>("access_token").value.trim(),
    channel_id: channelRaw ? Number(channelRaw) : null,
    bridge_token: mustEl<HTMLInputElement>("bridge_token").value.trim(),
    suffix: mustEl<HTMLInputElement>("suffix").value.trim(),
    local_host: mustEl<HTMLInputElement>("local_host").value.trim() || "127.0.0.1",
    local_port: Number(mustEl<HTMLInputElement>("local_port").value) || 8000,
    models: mustEl<HTMLInputElement>("models").value.trim(),
    local_api_key: mustEl<HTMLInputElement>("local_api_key").value.trim(),
    auto_connect: mustEl<HTMLInputElement>("auto_connect").checked,
    auto_reconnect: mustEl<HTMLInputElement>("auto_reconnect").checked,
    preferred_transport: mustEl<HTMLInputElement>("preferred_transport").value === "wss" ? "wss" : "quic",
    reconnect_limit: Math.max(0, Math.min(100, Number(mustEl<HTMLInputElement>("reconnect_limit").value) || 0)),
    reconnect_switch_protocol: mustEl<HTMLInputElement>("reconnect_switch_protocol").checked,
  };
}

function setTransport(value: string) {
  const next = value === "wss" ? "wss" : "quic";
  mustEl<HTMLInputElement>("preferred_transport").value = next;
  document.querySelectorAll<HTMLButtonElement>(".seg-btn").forEach((btn) => {
    btn.classList.toggle("on", btn.dataset.transport === next);
  });
}

function fillForm(cfg: AppConfig) {
  mustEl<HTMLInputElement>("api_base").value =
    normalizeApiBase(cfg.api_base || "https://api.demuxhub.com");
  mustEl<HTMLInputElement>("access_token").value = cfg.access_token ?? "";
  mustEl<HTMLInputElement>("channel_id").value =
    cfg.channel_id != null ? String(cfg.channel_id) : "";
  mustEl<HTMLInputElement>("bridge_token").value = cfg.bridge_token ?? "";
  mustEl<HTMLInputElement>("suffix").value = cfg.suffix ?? "";
  mustEl<HTMLInputElement>("local_host").value = cfg.local_host ?? "127.0.0.1";
  mustEl<HTMLInputElement>("local_port").value = String(cfg.local_port ?? 8000);
  mustEl<HTMLInputElement>("models").value = cfg.models ?? "";
  mustEl<HTMLInputElement>("local_api_key").value = cfg.local_api_key ?? "";
  mustEl<HTMLInputElement>("auto_connect").checked = !!cfg.auto_connect;
  mustEl<HTMLInputElement>("auto_reconnect").checked = cfg.auto_reconnect !== false;
  setTransport(cfg.preferred_transport || "quic");
  mustEl<HTMLInputElement>("reconnect_limit").value = String(cfg.reconnect_limit ?? 0);
  mustEl<HTMLInputElement>("reconnect_switch_protocol").checked = !!cfg.reconnect_switch_protocol;

  mustEl<HTMLElement>("suffix_view").textContent = cfg.suffix || "—";
  mustEl<HTMLElement>("channel_view").textContent =
    cfg.channel_id != null ? String(cfg.channel_id) : "—";
  mustEl<HTMLElement>("token_view").textContent = maskToken(cfg.bridge_token || "");

  const modelCount = (cfg.models || "")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean).length;
  mustEl<HTMLElement>("local-summary").textContent =
    `${cfg.local_host || "127.0.0.1"}:${cfg.local_port || 8000} · ${modelCount} 模型`;

  const link = el<HTMLAnchorElement>("console-link");
  if (link) link.href = "https://api.demuxhub.com/local-llm";
}

function setMetricTone(id: string, ms?: number | null, offline = false) {
  const node = mustEl<HTMLElement>(id).parentElement;
  if (!node) return;
  node.classList.remove("bad", "warn");
  if (offline || ms == null) return;
  if (ms >= 800) node.classList.add("bad");
  else if (ms >= 250) node.classList.add("warn");
}

function renderMetrics(st: BridgeStatus, earnToday?: string) {
  const m = st.metrics || {
    activeConnections: 0,
    todayRequests: 0,
    todayErrors: 0,
    totalRequests: 0,
    lastError: "",
    recent: [],
    dayKey: "",
  };
  mustEl<HTMLElement>("m-active").textContent = String(m.activeConnections ?? 0);
  mustEl<HTMLElement>("m-today").textContent = String(m.todayRequests ?? 0);
  mustEl<HTMLElement>("m-tunnel").textContent = msLabel(m.tunnelRttMs);
  mustEl<HTMLElement>("m-local").textContent = msLabel(m.localRttMs);
  mustEl<HTMLElement>("m-last").textContent = msLabel(m.lastProxyMs);
  if (earnToday) mustEl<HTMLElement>("m-earn-today").textContent = earnToday;

  setMetricTone("m-tunnel", m.tunnelRttMs, !st.online);
  setMetricTone("m-local", m.localRttMs, !st.online);
  setMetricTone("m-last", m.lastProxyMs, false);

  const failRate =
    m.todayRequests > 0 ? Math.round((m.todayErrors / m.todayRequests) * 100) : 0;
  const bits = [
    st.online ? "隧道已连接" : "隧道离线",
    `累计 ${m.totalRequests} 次`,
    m.todayErrors ? `今日失败 ${m.todayErrors}（${failRate}%）` : "今日无失败",
    st.reconnecting
      ? "正在自动重连"
      : st.wantOnline && !st.online && st.autoReconnect
        ? "等待自动重连"
        : st.autoReconnect
          ? "断线自动重连已开"
          : "断线自动重连已关",
  ];
  mustEl<HTMLElement>("metrics-sub").textContent = bits.join(" · ");

  const err = el<HTMLParagraphElement>("last-error");
  if (err) err.textContent = m.lastError ? `最近错误：${m.lastError}` : "";

  const log = mustEl<HTMLUListElement>("request-log");
  log.innerHTML = "";
  const recent = m.recent || [];
  mustEl<HTMLElement>("log-summary").textContent = `最近 ${recent.length} 条`;
  if (!recent.length) {
    const li = document.createElement("li");
    li.innerHTML = `<div class="muted">上线后这里会显示最近请求</div>`;
    log.appendChild(li);
    return;
  }
  for (const item of recent) {
    const li = document.createElement("li");
    const when = new Date(item.timeMs).toLocaleTimeString();
    const line = document.createElement("div");
    line.className = "line";
    const request = document.createElement("strong");
    request.textContent = `${item.method} ${item.path}`;
    const result = document.createElement("span");
    result.className = item.ok ? "ok" : "bad";
    result.textContent = `${item.status || (item.ok ? "OK" : "ERR")} · ${msLabel(item.elapsedMs)}`;
    line.append(request, result);
    const detail = document.createElement("div");
    detail.className = "muted";
    detail.textContent = item.error ? `${when} · ${item.error}` : when;
    li.append(line, detail);
    log.appendChild(li);
  }
}

function renderStatus(st: BridgeStatus) {
  const pill = mustEl<HTMLDivElement>("status-pill");
  if (st.reconnecting) {
    pill.textContent = "重连中";
    pill.className = "pill busy";
  } else if (st.online) {
    const via =
      st.transport === "quic" ? "QUIC" : st.transport === "tcp" ? "TCP" : st.transport === "ws" ? "WS" : "";
    pill.textContent = via ? `在线 · ${via}` : "在线";
    pill.className = "pill online";
  } else {
    pill.textContent = "离线";
    pill.className = "pill offline";
  }
  mustEl<HTMLParagraphElement>("status-msg").textContent = st.message || "";
  mustEl<HTMLParagraphElement>("public-url").textContent = st.publicApiBase
    ? `专属 API：${st.publicApiBase}`
    : "专属 API：—";
  if (st.suffix) mustEl<HTMLInputElement>("suffix").value = st.suffix;
  if (st.channelId) mustEl<HTMLInputElement>("channel_id").value = String(st.channelId);
  mustEl<HTMLElement>("suffix_view").textContent = st.suffix || "—";
  mustEl<HTMLElement>("channel_view").textContent =
    st.channelId != null ? String(st.channelId) : "—";
  if (st.models) {
    mustEl<HTMLInputElement>("models").value = st.models;
    const modelCount = st.models
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean).length;
    mustEl<HTMLElement>("local-summary").textContent =
      `${st.localEndpoint || "本机"} · ${modelCount} 模型`;
  }
  const reconnectBox = el<HTMLInputElement>("auto_reconnect");
  if (reconnectBox) reconnectBox.checked = st.autoReconnect !== false;
  renderMetrics(st, mustEl<HTMLElement>("m-earn-today").textContent || "—");
}

function renderEndpoints(list: LocalEndpoint[]) {
  const ul = mustEl<HTMLUListElement>("endpoints");
  ul.innerHTML = "";
  if (!list.length) {
    const li = document.createElement("li");
    li.innerHTML = `<div class="muted">未发现本机服务。可手动改端口后保存。</div>`;
    ul.appendChild(li);
    return;
  }
  for (const ep of list) {
    const li = document.createElement("li");
    const meta = document.createElement("div");
    const title = document.createElement("strong");
    title.textContent = ep.name;
    const status = document.createElement("div");
    status.className = ep.reachable ? "tag-ok" : "tag-off";
    status.textContent = ep.reachable ? "可达" : "未开";
    meta.append(title, ` · ${ep.host}:${ep.port}`, status);
    for (const text of [ep.note, ep.models ? `模型: ${ep.models}` : null]) {
      if (!text) continue;
      const note = document.createElement("div");
      note.className = "muted";
      note.textContent = text;
      meta.append(note);
    }
    const btn = document.createElement("button");
    btn.className = "ghost";
    btn.textContent = "选用";
    btn.onclick = () => {
      mustEl<HTMLInputElement>("local_host").value = ep.host;
      mustEl<HTMLInputElement>("local_port").value = String(ep.port);
      if (ep.models) mustEl<HTMLInputElement>("models").value = ep.models;
      if (ep.api_key) mustEl<HTMLInputElement>("local_api_key").value = ep.api_key;
      mustEl<HTMLElement>("local-summary").textContent =
        `${ep.host}:${ep.port}${ep.models ? ` · ${ep.models.split(",").length} 模型` : ""}`;
      toast(`已选用 ${ep.name} (${ep.host}:${ep.port})`, "ok");
    };
    li.appendChild(meta);
    li.appendChild(btn);
    ul.appendChild(li);
  }
}

function renderEarnings(st: EarningStats) {
  mustEl<HTMLDivElement>("earn-total").textContent = quotaUsd(st.total_provider_quota);
  mustEl<HTMLDivElement>("earn-today").textContent = quotaUsd(st.today_provider_quota);
  mustEl<HTMLDivElement>("earn-calls").textContent = String(st.total_calls);
  mustEl<HTMLDivElement>("earn-calls-today").textContent = String(st.today_calls);
  mustEl<HTMLElement>("m-earn-today").textContent = quotaUsd(st.today_provider_quota);
  mustEl<HTMLParagraphElement>("earn-msg").textContent = "";
}

async function refreshEarnings() {
  try {
    const st = await invoke<EarningStats>("get_earnings");
    renderEarnings(st);
    toast("收益已刷新", "ok");
  } catch (e) {
    const msg = errText(e);
    mustEl<HTMLParagraphElement>("earn-msg").textContent = msg;
    toast(msg, "err");
  }
}

async function pollStatusOnce() {
  try {
    renderStatus(await invoke<BridgeStatus>("get_status"));
  } catch {
    /* ignore */
  }
}

window.addEventListener("DOMContentLoaded", async () => {
  document.querySelectorAll<HTMLAnchorElement>('a[href^="https://"]').forEach((a) => {
    a.addEventListener("click", (event) => {
      event.preventDefault();
      void openUrl(a.href).catch((err) => toast(errText(err), "err"));
    });
  });
  try {
    fillForm(await invoke<AppConfig>("get_config"));
    renderStatus(await invoke<BridgeStatus>("get_status"));
    renderEndpoints(await invoke<LocalEndpoint[]>("scan_endpoints"));
    void refreshEarnings().catch(() => undefined);
  } catch (e) {
    toast(`初始化失败: ${errText(e)}`, "err");
    const msg = el<HTMLParagraphElement>("status-msg");
    if (msg) msg.textContent = errText(e);
  }

  document.querySelectorAll<HTMLButtonElement>(".seg-btn").forEach((btn) => {
    btn.onclick = () => setTransport(btn.dataset.transport || "quic");
  });

  mustEl<HTMLButtonElement>("btn-save").onclick = async () => {
    setBusy(true, "正在保存…");
    try {
      const saved = await invoke<AppConfig>("save_config", { config: readConfig() });
      fillForm(saved);
      await pollStatusOnce();
      toast("配置已保存", "ok");
    } catch (e) {
      toast(errText(e), "err");
      mustEl<HTMLParagraphElement>("status-msg").textContent = errText(e);
    } finally {
      setBusy(false);
      await pollStatusOnce();
    }
  };

  mustEl<HTMLButtonElement>("btn-scan").onclick = async () => {
    setBusy(true, "正在扫描本机端口…");
    try {
      const list = await invoke<LocalEndpoint[]>("scan_endpoints");
      renderEndpoints(list);
      toast(`扫描完成：${list.length} 个端点`, "ok");
    } catch (e) {
      toast(errText(e), "err");
    } finally {
      setBusy(false);
      await pollStatusOnce();
    }
  };

  mustEl<HTMLButtonElement>("btn-diagnose").onclick = async () => {
    setBusy(true, "正在诊断…");
    const panel = document.querySelector("details.panel:last-of-type") as HTMLDetailsElement | null;
    if (panel) panel.open = true;
    const out = mustEl<HTMLPreElement>("diagnose-out");
    out.classList.remove("hidden");
    out.textContent = "诊断中…";
    try {
      await invoke("save_config", { config: readConfig() });
      const report = await invoke<DiagnoseReport>("diagnose_bridge");
      out.textContent = report.steps.join("\n");
      out.className = `diagnose ${report.ok ? "ok" : "err"}`;
      toast(report.ok ? "诊断通过" : "诊断发现问题", report.ok ? "ok" : "err");
      fillForm(await invoke<AppConfig>("get_config"));
    } catch (e) {
      out.textContent = errText(e);
      out.className = "diagnose err";
      toast(errText(e), "err");
    } finally {
      setBusy(false);
      await pollStatusOnce();
    }
  };

  mustEl<HTMLButtonElement>("btn-copy-api").onclick = async () => {
    try {
      const st = await invoke<BridgeStatus>("get_status");
      const url =
        st.publicApiBase ||
        (mustEl<HTMLInputElement>("suffix").value
          ? `https://api.demuxhub.com/u/${mustEl<HTMLInputElement>("suffix").value}/v1`
          : "");
      if (!url || !mustEl<HTMLInputElement>("suffix").value) {
        toast("暂无专属地址，请先上线", "err");
        return;
      }
      await navigator.clipboard.writeText(url);
      toast(`已复制 ${url}`, "ok");
      mustEl<HTMLParagraphElement>("status-msg").textContent = `已复制: ${url}`;
    } catch (e) {
      toast(errText(e), "err");
    }
  };

  mustEl<HTMLButtonElement>("btn-refresh-earn").onclick = async () => {
    setBusy(true, "刷新收益…");
    try {
      await refreshEarnings();
    } finally {
      setBusy(false);
      await pollStatusOnce();
    }
  };

  mustEl<HTMLButtonElement>("btn-start").onclick = async () => {
    setBusy(true, "正在上线…");
    const progress = window.setInterval(() => {
      void pollStatusOnce();
    }, 800);
    try {
      await invoke("save_config", { config: readConfig() });
      const st = await invoke<BridgeStatus>("start_bridge");
      fillForm(await invoke<AppConfig>("get_config"));
      renderStatus(st);
      toast(st.online ? "已上线" : st.message || "上线结束", st.online ? "ok" : "err");
      void refreshEarnings().catch(() => undefined);
    } catch (e) {
      const msg = errText(e);
      toast(msg, "err");
      mustEl<HTMLParagraphElement>("status-msg").textContent = msg;
      mustEl<HTMLDivElement>("status-pill").className = "pill offline";
      mustEl<HTMLDivElement>("status-pill").textContent = "失败";
    } finally {
      window.clearInterval(progress);
      setBusy(false);
      await pollStatusOnce();
    }
  };

  mustEl<HTMLButtonElement>("btn-stop").onclick = async () => {
    setBusy(true, "正在下线…");
    try {
      renderStatus(await invoke<BridgeStatus>("stop_bridge"));
      toast("已下线", "ok");
    } catch (e) {
      toast(errText(e), "err");
      mustEl<HTMLParagraphElement>("status-msg").textContent = errText(e);
    } finally {
      setBusy(false);
      await pollStatusOnce();
    }
  };

  setInterval(() => {
    void pollStatusOnce();
  }, 1500);
});
