"use strict";

const TAURI = window.__TAURI__;
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const IS_MAC = document.documentElement.classList.contains("mac");

// Outside the app (plain browser) a small mock keeps the UI explorable.
const api = TAURI ? (cmd, args) => TAURI.core.invoke(cmd, args) : mockApi;
const on = TAURI ? (ev, cb) => TAURI.event.listen(ev, (e) => cb(e.payload)) : () => {};

const state = {
  overview: null,
  peers: [],
  history: [],
  revealPw: false,
  quality: "Balanced",
  samples: [],
  liveSession: null,
  failedAttempts: 0,
  activityFilter: "all",
  request: null,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------
const osLabel = (os) => ({ windows: "Windows", macos: "macOS", linux: "Linux" }[os] || "Device");
const osIcon = (os) => (os === "macos" ? "laptop" : "monitor");
const prettyId = (id) => String(id || "").replace(/\D/g, "").replace(/(\d{3})(?=\d)/g, "$1 ");
const initials = (n) => (n || "?").split(/[\s\-_]+/).filter(Boolean).slice(0, 2).map((w) => w[0].toUpperCase()).join("") || "?";

function ago(ts) {
  const s = Math.max(0, Date.now() / 1000 - ts);
  if (s < 60) return "Just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  const d = new Date(ts * 1000);
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  if (new Date().toDateString() === d.toDateString()) return `Today, ${time}`;
  if (s < 172800) return `Yesterday, ${time}`;
  return `${d.toLocaleDateString([], { month: "short", day: "numeric" })}, ${time}`;
}
function dur(s) {
  if (!s) return "—";
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
  return `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`;
}
const clock = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;

function toast(text, kind = "ok") {
  const el = document.createElement("div");
  el.className = "toast";
  const ic = { ok: ["in", "check"], bad: ["fail", "x"], info: ["neutral", "activity"] }[kind] || ["in", "check"];
  el.innerHTML = `<span class="ev ${ic[0]}">${icon(ic[1])}</span><span>${esc(text)}</span>`;
  $("#toasts").append(el);
  setTimeout(() => el.classList.add("out"), 3400);
  setTimeout(() => el.remove(), 3800);
}

// Copy with inline feedback: the button's icon becomes a check for a moment.
async function copy(text, msg, btn) {
  try {
    await navigator.clipboard.writeText(text);
    if (btn) {
      const prev = btn.innerHTML;
      btn.classList.add("done");
      btn.innerHTML = btn.classList.contains("btn") ? `${icon("check")}Copied` : icon("check");
      setTimeout(() => { btn.classList.remove("done"); btn.innerHTML = prev; }, 1400);
    }
    if (msg) toast(msg);
  } catch {
    toast("Couldn't access the clipboard", "bad");
  }
}

// ---------------------------------------------------------------------------
// Title bar: tabs with a gliding indicator, scroll edge, window controls
// ---------------------------------------------------------------------------
function moveGlider() {
  const active = $(".tab.active");
  const g = $("#glider");
  if (!active) return;
  g.style.width = `${active.offsetWidth}px`;
  g.style.transform = `translateX(${active.offsetLeft}px)`;
}
function showView(name) {
  $$(".tab").forEach((t) => t.classList.toggle("active", t.dataset.view === name));
  $$(".view").forEach((v) => v.classList.toggle("active", v.id === `view-${name}`));
  moveGlider();
  $("#content").scrollTop = 0;
  if (name === "activity") refreshHistory();
  if (name === "devices") refreshPeers();
}
$$(".tab").forEach((t) => (t.onclick = () => showView(t.dataset.view)));
window.addEventListener("resize", moveGlider);
$("#content").addEventListener("scroll", (e) => $("#titlebar").classList.toggle("scrolled", e.target.scrollTop > 4), { passive: true });
setupWindowControls($("#wcMin"), $("#wcMax"), $("#wcClose"));
$("#quickKbd").textContent = IS_MAC ? "⌘K" : "Ctrl K";

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------
function renderPassword(animate) {
  const o = state.overview;
  const el = $("#myPw");
  const set = () => { el.textContent = state.revealPw ? o.password : "••••••••"; };
  $("#pwReveal").innerHTML = icon(state.revealPw ? "eyeOff" : "eye");
  $("#pwReveal").title = state.revealPw ? "Hide password" : "Show password";
  if (!animate) return set();
  el.classList.add("swap");
  setTimeout(() => { set(); el.classList.remove("swap"); }, 160);
}

function renderOverview() {
  const o = state.overview;
  if (!o) return;
  $("#version").textContent = `v${o.version}`;
  $("#myId").textContent = o.id_pretty;
  renderPassword(false);
  $("#fingerprint").textContent = o.fingerprint.match(/.{1,4}/g).join(" ");

  const h = o.host;
  let dot = "ok", label = "Ready", tag = "Ready for connections";
  if (h.active) { dot = "live"; label = "In session"; tag = "In a session"; }
  else if (h.error) { dot = "bad"; label = "Unavailable"; tag = "Can't accept connections"; }
  else if (!o.settings.hosting_enabled) { dot = "warn"; label = "Not accepting"; tag = "Incoming connections off"; }
  $("#statusChip").innerHTML = `<span class="dot ${dot}"></span><span class="label">${label}</span>`;
  $("#statusChip").title = h.error || tag;
  $("#readyTag").className = `tag ${dot === "ok" ? "ok" : ""}`;
  $("#readyTag").innerHTML = `<span class="dot ${dot}"></span>${esc(tag)}`;

  const where = o.address ? `${o.address}:${o.settings.port}` : `port ${o.settings.port}`;
  const inet = h.internet?.state === "online" ? `<span class="pillt in" title="Reachable by ID over the internet">Internet on</span>` : "";
  $("#deviceMeta").innerHTML = `${icon(osIcon(o.os))}<span>${esc(o.name)} · ${esc(where)}</span>${inet}` +
    (state.failedAttempts ? `<span class="pillt fail" title="Wrong passwords since Prism started">${state.failedAttempts} failed ${state.failedAttempts === 1 ? "attempt" : "attempts"}</span>` : "");

  renderLive();

  // Unattended access
  $("#promoTitle").textContent = o.has_permanent_password ? "Unattended access is on" : "Reach this device when nobody's at it";
  $("#promoText").textContent = o.has_permanent_password
    ? `Connect to ${o.id_pretty} with your permanent password at any time. No approval needed.`
    : "Set a permanent password. It's verified with SPAKE2, so it never crosses the network.";
  $("#promoBtn").textContent = o.has_permanent_password ? "Change password" : "Set up";
  $("#permSub").textContent = o.has_permanent_password ? "Set. Connections with it start without asking." : "Not set";
  $("#permBtn").textContent = o.has_permanent_password ? "Change" : "Set";

  const p = o.permissions;
  $("#permState").textContent = o.os !== "macos" ? "Nothing extra is needed on Windows." :
    p.screen_recording && p.accessibility ? "Screen recording and accessibility are allowed." : "Prism needs Screen Recording and Accessibility access to be controlled.";
  $("#permRequest").hidden = o.os !== "macos";
  // On a Mac, missing permissions mean viewers see nothing or can't click: say so up front.
  const missing = [!p.accessibility && "Accessibility (to be controlled)", !p.screen_recording && "Screen Recording (to be seen)"].filter(Boolean);
  $("#permBanner").hidden = o.os !== "macos" || !missing.length;
  $("#permBannerText").textContent = `Allow Prism under ${missing.join(" and ")} in System Settings › Privacy & Security, then quit and reopen Prism. After updating Prism, remove it from the list with − and add it again.`;

  renderSettings();
}

let liveTimer = 0;
function renderLive() {
  const a = state.overview?.host.active;
  const el = $("#liveBanner");
  clearInterval(liveTimer);
  if (!a) { el.hidden = true; return; }
  const blocked = state.overview.host.input_blocked;
  el.hidden = false;
  el.innerHTML = `
    <div class="avatar">${esc(initials(a.peer_name))}</div>
    <div class="who">
      <b><span class="dot live"></span>${esc(a.peer_name)} is ${blocked ? "viewing" : "controlling"} this device</b>
      <small>${esc(osLabel(a.peer_os))} · ${esc(a.addr)} · ${a.unattended ? "Permanent password · " : ""}<span class="tabular" id="liveClock">0:00</span></small>
    </div>
    <div class="spacer"></div>
    <button class="btn secondary sm" id="liveFiles" title="Or drop files on this window">${icon("upload")}Send files</button>
    <button class="btn secondary sm" id="liveBlock">${icon(blocked ? "pointer" : "hand")}${blocked ? "Allow control" : "Block control"}</button>
    <button class="btn danger sm" id="liveEnd">${icon("power")}End session</button>`;
  const tick = () => { const c = $("#liveClock"); if (c) c.textContent = clock(Date.now() / 1000 - a.started_at); };
  tick();
  liveTimer = setInterval(tick, 1000);
  $("#liveEnd").onclick = () => api("end_incoming");
  $("#liveFiles").onclick = () => hostSendFiles(null);
  $("#liveBlock").onclick = async () => {
    await api("set_input_blocked", { blocked: !blocked });
    toast(blocked ? "They can use your mouse and keyboard again" : "Their mouse and keyboard are blocked", "info");
  };
}

// Files to the person connected to this device (button or drop on the window).
async function hostSendFiles(paths) {
  try {
    await api("send_files", { paths });
  } catch (e) {
    toast(String(e), "bad");
  }
}
const showXfer = transferList($("#xfers"), (t) => !t.viewer, (path) => api("reveal_file", { path }).catch((e) => toast(String(e), "bad")));
if (TAURI) {
  TAURI.webview.getCurrentWebview().onDragDropEvent((e) => {
    if (e.payload.type === "drop" && e.payload.paths?.length && state.overview?.host.active) hostSendFiles(e.payload.paths);
  });
}

function deviceCard(p, variant) {
  return `
    <div class="dcard ${variant}" data-tilt>
      <div class="top">
        <span class="os">${icon(osIcon(p.os))}</span>
        <div>
          <div class="name">${esc(p.name)}</div>
          <div class="sub"><span class="dot ok"></span>${esc(osLabel(p.os))} · ${esc(p.addrs?.[0] || "nearby")}</div>
        </div>
      </div>
      <div class="bottom">
        <div><div class="idlabel">ID</div><div class="id">${esc(prettyId(p.id))}</div></div>
        <button class="cta" data-connect="${esc(p.id)}">Connect${icon("arrowRight")}</button>
      </div>
    </div>`;
}
function selfCard(o) {
  return `
    <div class="dcard v2" data-tilt>
      <div class="top">
        <span class="os">${icon(osIcon(o.os))}</span>
        <div>
          <div class="name">${esc(o.name)}</div>
          <div class="sub"><span class="dot ${o.host.listening ? "ok" : "warn"}"></span>This device · ${esc(osLabel(o.os))}</div>
        </div>
      </div>
      <div class="bottom">
        <div><div class="idlabel">ID</div><div class="id">${esc(o.id_pretty)}</div></div>
      </div>
    </div>`;
}
function inviteCard(o) {
  return `
    <div class="dcard v1" data-tilt>
      <div class="top">
        <span class="os">${icon("link")}</span>
        <div>
          <div class="name">Invite someone</div>
          <div class="sub">Send your ID and one-time password</div>
        </div>
      </div>
      <div class="bottom">
        <div><div class="idlabel">Your ID</div><div class="id">${esc(o.id_pretty)}</div></div>
        <button class="cta" data-invite>Copy invite${icon("copy")}</button>
      </div>
    </div>`;
}
const addCard = `<button class="dcard add" data-add>${icon("plus")}<b>Connect by address</b><small>IP address, hostname or ID</small></button>`;

function renderCards() {
  const o = state.overview;
  if (!o) return;
  const variants = ["v1", "v3", "v2"];
  const peers = state.peers;
  const home = [selfCard(o), ...peers.slice(0, 2).map((p, i) => deviceCard(p, variants[i]))];
  if (!peers.length) home.push(inviteCard(o));
  if (home.length < 3) home.push(addCard);
  $("#homeCards").innerHTML = home.join("");
  $$("[data-invite]").forEach((b) => (b.onclick = () => copy(`Connect to me with Prism\nID: ${o.id_pretty}\nPassword: ${o.password}`, null, b)));
  $("#allCards").innerHTML = [...peers.map((p, i) => deviceCard(p, variants[i % 3])), addCard].join("");
  $("#nearbyHint").textContent = peers.length
    ? `${peers.length} ${peers.length === 1 ? "device" : "devices"} on this network`
    : "No other Prism devices on this network yet";
  $$("[data-connect]").forEach((b) => (b.onclick = () => openConnect(b.dataset.connect)));
  $$("[data-add]").forEach((b) => (b.onclick = () => openConnect("")));
}

function recentTargets() {
  const seen = new Set();
  return state.history.filter((h) => h.direction === "outgoing" && h.ok && h.target && !seen.has(h.target) && seen.add(h.target));
}

function emptyState(ic, title, text) {
  return `<div class="empty-state"><span class="ic">${icon(ic)}</span><b>${esc(title)}</b><span>${esc(text)}</span></div>`;
}

function historyRow(h, withReconnect) {
  const kind = !h.ok ? "fail" : h.direction === "incoming" ? "in" : "out";
  const ic = !h.ok ? "x" : h.direction === "incoming" ? "arrowIn" : "arrowOut";
  const what = !h.ok ? (h.note || "Failed") : h.direction === "incoming" ? "Connected to you" : "You connected";
  const canReconnect = withReconnect && h.direction === "outgoing" && h.target;
  const wake = canReconnect && h.peer_mac ? `<button class="btn ghost sm" data-wake="${esc(h.target)}" title="Send a Wake-on-LAN signal">${icon("power")}Wake</button>` : "";
  const again = canReconnect ? `${wake}<button class="btn secondary sm" data-reconnect="${esc(h.target)}">Reconnect</button>` : "";
  return `<div class="list-row">
    <span class="ev ${kind}">${icon(ic)}</span>
    <div class="txt"><b>${esc(h.peer_name)}</b><small>${esc(what)} · ${esc(osLabel(h.peer_os))} · ${esc(ago(h.started_at))}${h.duration_s ? ` · ${esc(dur(h.duration_s))}` : ""}</small></div>
    ${again}
  </div>`;
}

function renderHistory() {
  const h = state.history;
  $("#homeRecent").innerHTML = h.length ? h.slice(0, 4).map((x) => historyRow(x, true)).join("")
    : emptyState("clock", "No sessions yet", "Connections in and out will show up here.");
  const recent = recentTargets();
  $("#recentList").innerHTML = recent.length ? recent.slice(0, 8).map((x) => historyRow(x, true)).join("")
    : emptyState("clock", "Nothing yet", "Devices you connect to are remembered here.");

  const f = state.activityFilter;
  const rows = h.filter((x) => f === "all" || (f === "failed" ? !x.ok : x.ok && x.direction === f));
  $("#fullTable").innerHTML = rows.length
    ? `<div class="trow head"><span>Device</span><span>Type</span><span>When</span><span class="num">Duration</span></div>` +
      rows.map((x) => {
        const kind = !x.ok ? "fail" : x.direction === "incoming" ? "in" : "out";
        const label = !x.ok ? (x.note || "Failed") : x.direction === "incoming" ? "Incoming" : "Outgoing";
        const ic = !x.ok ? "x" : x.direction === "incoming" ? "arrowIn" : "arrowOut";
        return `<div class="trow">
          <span class="who"><span class="ev ${kind}">${icon(ic)}</span><span>${esc(x.peer_name)}</span><span class="muted" style="font-weight:500">${esc(osLabel(x.peer_os))}</span></span>
          <span><span class="pillt ${kind}">${esc(label)}</span></span>
          <span class="when">${esc(ago(x.started_at))}</span>
          <span class="num">${esc(dur(x.duration_s))}</span>
        </div>`;
      }).join("")
    : emptyState("activity", "Nothing to show", f === "all" ? "Sessions will be logged here." : "No sessions match this filter.");
  $$("[data-reconnect]").forEach((b) => (b.onclick = () => openConnect(b.dataset.reconnect)));
  $$("[data-wake]").forEach((b) => (b.onclick = async () => {
    try { await api("wake_device", { target: b.dataset.wake }); toast("Wake-up signal sent. Give it a few seconds", "info"); }
    catch (err) { toast(String(err), "bad"); }
  }));
}

function renderChart() {
  const el = $("#chart");
  const pts = state.samples.slice(-24);
  if (pts.length < 2) {
    el.innerHTML = emptyState("activity", state.liveSession ? "Measuring…" : "No live session", "Connect to a device to see latency and frame rate in real time.");
    $("#chartTag").className = "tag";
    $("#chartTag").textContent = state.liveSession ? "Connecting…" : "Idle";
    return;
  }
  const W = 600, H = 168, padL = 26, padR = 40, padB = 20, padT = 8;
  const maxRtt = Math.max(10, ...pts.map((p) => p.rtt)) * 1.25;
  const maxFps = Math.max(30, ...pts.map((p) => p.fps)) * 1.1;
  const n = 24, step = (W - padL - padR) / n, bw = Math.min(16, step * 0.5);
  const x = (i) => padL + step * (i + 0.5 + (n - pts.length));
  const yR = (v) => padT + (H - padB - padT) * (1 - v / maxRtt);
  const yF = (v) => padT + (H - padB - padT) * (1 - v / maxFps);
  const grid = [0, 0.5, 1].map((t) => {
    const y = padT + (H - padB - padT) * (1 - t);
    return `<line class="gridline" x1="${padL}" x2="${W - padR}" y1="${y}" y2="${y}"/>` +
      `<text x="0" y="${y + 4}">${Math.round(maxFps * t)}</text>` +
      `<text x="${W}" y="${y + 4}" text-anchor="end">${(maxRtt * t).toFixed(maxRtt < 10 ? 1 : 0)}</text>`;
  }).join("");
  const bars = pts.map((p, i) => `<rect class="bar" x="${x(i) - bw / 2}" y="${yF(p.fps)}" width="${bw}" height="${Math.max(0, H - padB - yF(p.fps))}" rx="4"/>`).join("");
  const line = pts.map((p, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${yR(p.rtt).toFixed(1)}`).join(" ");
  const area = `${line} L${x(pts.length - 1)},${H - padB} L${x(0)},${H - padB} Z`;
  const last = pts[pts.length - 1];
  el.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="Latency ${last.rtt.toFixed(1)} ms, ${Math.round(last.fps)} frames per second">
    <defs>
      <linearGradient id="barGrad" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="var(--accent)" stop-opacity=".55"/><stop offset="1" stop-color="var(--accent)" stop-opacity=".08"/></linearGradient>
      <linearGradient id="areaGrad" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="var(--accent)" stop-opacity=".18"/><stop offset="1" stop-color="var(--accent)" stop-opacity="0"/></linearGradient>
    </defs>
    <g class="axis">${grid}</g>${bars}<path class="area" d="${area}"/><path class="line" d="${line}"/>
    <circle class="pt" cx="${x(pts.length - 1)}" cy="${yR(last.rtt)}" r="4"/>
  </svg>`;
  $("#chartTag").className = state.liveSession ? "tag ok" : "tag";
  $("#chartTag").innerHTML = `${state.liveSession ? '<span class="dot ok"></span>' : ""}<span class="tabular">${last.rtt.toFixed(1)} ms · ${Math.round(last.fps)} fps</span>`;
}

function renderSettings() {
  const s = state.overview?.settings;
  if (!s) return;
  $$("[data-setting]").forEach((el) => (el.checked = !!s[el.dataset.setting]));
  if (document.activeElement !== $("#setName")) $("#setName").value = s.device_name || "";
  $("#setName").placeholder = state.overview.name;
  if (document.activeElement !== $("#setPort")) $("#setPort").value = s.port;
  if (document.activeElement !== $("#setServer")) $("#setServer").value = s.relay_server || "";
  const net = state.overview.host.internet || { state: "off" };
  const netText = {
    off: s.relay_server ? "Not connected" : "Off: reachable on this network only",
    connecting: `Connecting to ${net.server || s.relay_server}…`,
    online: `Online: reachable from anywhere by ID (public address ${net.public_addr || "unknown"})`,
    error: `Can't reach the server: ${net.error || "unknown error"}. Retrying…`,
  }[net.state] || "";
  $("#netState").innerHTML = `<span class="dot ${net.state === "online" ? "ok" : net.state === "error" ? "bad" : net.state === "connecting" ? "warn" : ""}"></span>${esc(netText)}`;
  setSeg("#setQuality", s.default_quality);
  setSeg("#setFps", String(s.default_fps));
}

// Subtle 3D tilt + moving sheen on the device cards.
function bindTilt() {
  $$("[data-tilt]").forEach((card) => {
    card.onpointermove = (e) => {
      const r = card.getBoundingClientRect();
      const px = (e.clientX - r.left) / r.width, py = (e.clientY - r.top) / r.height;
      card.style.setProperty("--ry", `${(px - 0.5) * 6}deg`);
      card.style.setProperty("--rx", `${(0.5 - py) * 6}deg`);
      card.style.setProperty("--mx", `${px * 100}%`);
      card.style.setProperty("--my", `${py * 100}%`);
    };
    card.onpointerleave = () => { card.style.setProperty("--rx", "0deg"); card.style.setProperty("--ry", "0deg"); };
  });
}

// ---------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------
async function refreshOverview() { state.overview = await api("get_overview"); renderOverview(); renderCards(); }
async function refreshHistory() { state.history = await api("get_history"); renderHistory(); }
async function refreshPeers() { state.peers = await api("get_peers"); renderCards(); }

// ---------------------------------------------------------------------------
// Connecting (inline card and dialog share one flow)
// ---------------------------------------------------------------------------
function setSeg(sel, value) { $$(`${sel} button`).forEach((b) => b.classList.toggle("on", b.dataset.v === value)); }
function bindSeg(sel, cb) { $(sel).addEventListener("click", (e) => { const b = e.target.closest("button"); if (b) { setSeg(sel, b.dataset.v); cb(b.dataset.v); } }); }

async function doConnect({ target, password, quality, button, error, note, noteText, done }) {
  const label = button.innerHTML;
  button.disabled = true;
  button.innerHTML = `<span class="spin"></span>Connecting`;
  error.hidden = true;
  // If the other side has to approve, say so instead of spinning silently.
  const waitTimer = setTimeout(() => { noteText.textContent = "Waiting for the other person to accept…"; note.hidden = false; }, 1500);
  try {
    const info = await api("connect", { target, password, quality, fps: null });
    state.liveSession = info.session_id;
    state.samples = [];
    renderChart();
    toast(`Connected to ${info.peer_name}`);
    done?.();
  } catch (err) {
    const changed = String(err).match(/^IDENTITY_CHANGED\|([^|]*)\|([^|]*)\|(.*)$/);
    if (changed && (await confirmIdentity(changed[3], changed[2]))) {
      await api("trust_device", { id: changed[1], fingerprint: changed[2] });
      clearTimeout(waitTimer);
      button.disabled = false;
      button.innerHTML = label;
      return doConnect({ target, password, quality, button, error, note, noteText, done });
    }
    error.textContent = changed ? "Connection cancelled: the device's identity changed." : String(err);
    error.hidden = false;
  } finally {
    clearTimeout(waitTimer);
    note.hidden = true;
    button.disabled = false;
    button.innerHTML = label;
  }
}

// Trusted devices: ask before accepting a device whose identity changed.
function confirmIdentity(name, fp) {
  $("#idName").textContent = name || "This device";
  $("#idFp").textContent = fp.slice(0, 32).match(/.{1,4}/g).join(" ");
  $("#idScrim").classList.add("open");
  return new Promise((resolve) => {
    const close = (ok) => { $("#idScrim").classList.remove("open"); resolve(ok); };
    $("#idCancel").onclick = () => close(false);
    $("#idTrust").onclick = () => close(true);
  });
}

// ---------------------------------------------------------------------------
// Updates: checked at startup; one click downloads, installs and restarts.
// ---------------------------------------------------------------------------
async function checkForUpdate(manual) {
  if (!TAURI) return;
  if (manual) $("#updState").textContent = "Checking…";
  try {
    const u = await api("check_update");
    $("#updState").textContent = u ? `Version ${u.version} is available.` : `You're on the latest version (v${state.overview?.version}).`;
    $("#updBtn").textContent = u ? "Update now" : "Check for updates";
    $("#updBtn").dataset.ready = u ? "1" : "";
    $("#updateBanner").hidden = !u;
    if (u) $("#updText").textContent = `Prism ${u.version} is ready to install. It takes a few seconds, then Prism reopens.`;
  } catch (err) {
    if (manual) $("#updState").textContent = String(err);
  }
}
async function installUpdate() {
  for (const b of $$("[data-install]")) { b.disabled = true; b.innerHTML = `<span class="spin"></span>Updating…`; }
  try { await api("install_update"); } // Prism restarts when this succeeds
  catch (err) {
    toast(String(err), "bad");
    for (const b of $$("[data-install]")) { b.disabled = false; b.textContent = "Update now"; }
  }
}
$("#updBtn").onclick = () => ($("#updBtn").dataset.ready ? installUpdate() : checkForUpdate(true));
$("#updNow").onclick = installUpdate;

function openConnect(target) {
  const peer = state.peers.find((p) => p.id === String(target).replace(/\D/g, ""));
  const recent = state.history.find((h) => h.target === target);
  $("#connectTitle").textContent = peer ? `Connect to ${peer.name}` : recent ? `Reconnect to ${recent.peer_name}` : "Connect to a device";
  $("#cTarget").value = target ? (peer ? prettyId(target) : target) : "";
  $("#cPassword").value = "";
  $("#cError").hidden = true;
  state.quality = state.overview?.settings.default_quality || "Balanced";
  setSeg("#cQuality", state.quality);
  $("#connectScrim").classList.add("open");
  setTimeout(() => (target ? $("#cPassword") : $("#cTarget")).focus(), 80);
}
function closeConnect() { $("#connectScrim").classList.remove("open"); }

bindSeg("#cQuality", (v) => (state.quality = v));
$("#cCancel").onclick = closeConnect;
$("#connectScrim").addEventListener("mousedown", (e) => { if (e.target.id === "connectScrim") closeConnect(); });
$("#connectForm").onsubmit = (e) => {
  e.preventDefault();
  doConnect({ target: $("#cTarget").value.trim(), password: $("#cPassword").value, quality: state.quality, button: $("#cGo"), error: $("#cError"), note: $("#cNote"), noteText: $("#cNoteText"), done: closeConnect });
};

let inlineQuality = "Balanced";
bindSeg("#iQuality", (v) => (inlineQuality = v));
$("#inlineConnect").onsubmit = (e) => {
  e.preventDefault();
  doConnect({ target: $("#iTarget").value.trim(), password: $("#iPassword").value, quality: inlineQuality, button: $("#iGo"), error: $("#iError"), note: $("#iNote"), noteText: $("#iNoteText"), done: () => ($("#iPassword").value = "") });
};
$("#quickForm").onsubmit = (e) => { e.preventDefault(); const t = $("#quickTarget").value.trim(); $("#quickTarget").value = ""; $("#quickTarget").blur(); openConnect(t); };

// ---------------------------------------------------------------------------
// Incoming request (approve / decline with a 30 s countdown ring)
// ---------------------------------------------------------------------------
let reqTimer = 0;
function openRequest(r) {
  state.request = r;
  if (TAURI) api("show_main").catch(() => {});
  $("#reqAvatar").textContent = initials(r.peer_name);
  $("#reqTitle").textContent = `${r.peer_name} wants to connect`;
  $("#reqMeta").textContent = `${osLabel(r.peer_os)} · ${r.addr}`;
  const ring = $("#reqRing");
  const total = 30, C = 251.3;
  let left = total;
  ring.style.transition = "none";
  ring.style.strokeDashoffset = "0";
  requestAnimationFrame(() => { ring.style.transition = ""; });
  clearInterval(reqTimer);
  reqTimer = setInterval(() => {
    left--;
    ring.style.strokeDashoffset = String(C * (1 - left / total));
    if (left <= 0) closeRequest();
  }, 1000);
  $("#reqScrim").classList.add("open");
  setTimeout(() => $("#reqAllow").focus(), 80);
}
function closeRequest() { clearInterval(reqTimer); state.request = null; $("#reqScrim").classList.remove("open"); }
$("#reqAllow").onclick = () => { if (state.request) api("respond_request", { requestId: state.request.request_id, allow: true }); closeRequest(); };
$("#reqDeny").onclick = () => { if (state.request) api("respond_request", { requestId: state.request.request_id, allow: false }); closeRequest(); toast("Connection declined", "info"); };

// ---------------------------------------------------------------------------
// Permanent password
// ---------------------------------------------------------------------------
function openPw() { $("#pPassword").value = ""; $("#pError").hidden = true; $("#pClear").hidden = !state.overview?.has_permanent_password; $("#pwScrim").classList.add("open"); setTimeout(() => $("#pPassword").focus(), 80); }
function closePw() { $("#pwScrim").classList.remove("open"); }
$("#pCancel").onclick = closePw;
$("#pwScrim").addEventListener("mousedown", (e) => { if (e.target.id === "pwScrim") closePw(); });
$("#pClear").onclick = async () => { await api("update_settings", { patch: { permanent_password: "" } }); closePw(); toast("Permanent password removed", "info"); refreshOverview(); };
$("#pwForm").onsubmit = async (e) => {
  e.preventDefault();
  try {
    await api("update_settings", { patch: { permanent_password: $("#pPassword").value } });
    closePw();
    toast("Unattended access is on");
    refreshOverview();
  } catch (err) { $("#pError").textContent = String(err); $("#pError").hidden = false; }
};

// ---------------------------------------------------------------------------
// Wiring
// ---------------------------------------------------------------------------
$("#pwReveal").onclick = () => { state.revealPw = !state.revealPw; renderPassword(true); };
$("#pwCopy").onclick = (e) => state.overview && copy(state.overview.password, null, e.currentTarget);
$("#idCopy").onclick = (e) => state.overview && copy(state.overview.id_pretty, null, e.currentTarget);
$("#pwNew").onclick = async () => { state.overview.password = await api("regenerate_password"); renderPassword(true); toast("New one-time password"); };
$("#inviteBtn").onclick = (e) => state.overview && copy(`Connect to me with Prism\nID: ${state.overview.id_pretty}\nPassword: ${state.overview.password}`, null, e.currentTarget);
$("#promoCopy").onclick = (e) => state.overview && copy(state.overview.id_pretty, null, e.currentTarget);
$("#promoBtn").onclick = openPw;
$("#permBtn").onclick = openPw;
$("#seeAll").onclick = () => showView("activity");
$("#permRequest").onclick = async () => {
  const p = await api("request_permissions");
  toast(p.screen_recording && p.accessibility ? "All permissions are granted" : "Allow Prism in System Settings, then reopen it", p.screen_recording && p.accessibility ? "ok" : "info");
  refreshOverview();
};
$("#clearHistory").onclick = async () => { await api("clear_history"); refreshHistory(); toast("Session log cleared", "info"); };
bindSeg("#actFilter", (v) => { state.activityFilter = v; renderHistory(); });

$$("[data-setting]").forEach((el) => (el.onchange = async () => {
  try { await api("update_settings", { patch: { [el.dataset.setting]: el.checked } }); await refreshOverview(); }
  catch (err) { toast(String(err), "bad"); el.checked = !el.checked; }
}));
$("#setName").onchange = async (e) => { await api("update_settings", { patch: { device_name: e.target.value } }); refreshOverview(); toast("Device name saved"); };
$("#setServer").onchange = async (e) => {
  const v = e.target.value.trim();
  try {
    await api("update_settings", { patch: { relay_server: v } });
    toast(v ? `Connecting to ${v}…` : "Internet access turned off", "info");
  } catch (err) { toast(String(err), "bad"); }
  refreshOverview();
};
$("#setPort").onchange = async (e) => {
  const port = Number(e.target.value);
  if (!(port >= 1024 && port <= 65535)) { toast("Use a port between 1024 and 65535", "bad"); return refreshOverview(); }
  try { await api("update_settings", { patch: { port } }); toast(`Now listening on UDP ${port}`); } catch (err) { toast(String(err), "bad"); }
  refreshOverview();
};
bindSeg("#setQuality", async (v) => { await api("update_settings", { patch: { default_quality: v } }); refreshOverview(); });
bindSeg("#setFps", async (v) => { await api("update_settings", { patch: { default_fps: Number(v) } }); refreshOverview(); });
$$("#settingsNav button").forEach((b) => (b.onclick = () => {
  $$("#settingsNav button").forEach((x) => x.classList.toggle("on", x === b));
  const target = $(`#${b.dataset.target}`);
  $("#content").scrollTo({ top: target.offsetTop - 8, behavior: "smooth" });
}));

// Theme: follows the system until you pick one.
function isDark() { const t = document.documentElement.dataset.theme; return t ? t === "dark" : matchMedia("(prefers-color-scheme: dark)").matches; }
function paintThemeBtn() { $("#themeBtn").innerHTML = icon(isDark() ? "sun" : "moon"); }
$("#themeBtn").onclick = () => {
  const next = isDark() ? "light" : "dark";
  document.documentElement.dataset.theme = next;
  try { localStorage.setItem("prism-theme", next); } catch {}
  paintThemeBtn();
};
paintThemeBtn();

// Core events.
on("core", (ev) => {
  switch (ev.type) {
    case "host_status": if (state.overview) { state.overview.host = ev.data; renderOverview(); renderCards(); } break;
    case "password_changed": refreshOverview(); break;
    case "incoming_request": openRequest(ev.data); break;
    case "incoming_request_closed": if (state.request?.request_id === ev.data.request_id) closeRequest(); break;
    case "incoming_started": toast(ev.data.unattended ? `${ev.data.peer_name} connected with your permanent password` : `${ev.data.peer_name} connected`, "info"); refreshOverview(); break;
    case "incoming_ended": toast("Session ended", "info"); refreshOverview(); refreshHistory(); break;
    case "auth_failed": {
      state.failedAttempts++;
      const who = ev.data.peer_name ? `${ev.data.peer_name} (${ev.data.addr})` : ev.data.addr;
      const left = ev.data.attempts_left;
      toast(left > 0 ? `${who} entered a wrong password. ${left} ${left === 1 ? "attempt" : "attempts"} left before a 1-minute block` : `${who} entered too many wrong passwords and is blocked for 1 minute`, "bad");
      renderOverview(); refreshHistory();
      break;
    }
    case "outgoing_ended": if (state.liveSession === ev.data.session_id) state.liveSession = null; renderChart(); refreshHistory(); break;
    case "peers": state.peers = ev.data.peers; renderCards(); break;
    case "transfer": showXfer(ev.data); break;
    case "waking":
      $$("#iNoteText, #cNoteText").forEach((n) => (n.textContent = "The device seems to be asleep. Sending a wake-up signal and retrying…"));
      break;
  }
});
on("session-stats", (s) => {
  state.samples.push({ rtt: s.rtt_ms, fps: s.fps });
  if (state.samples.length > 60) state.samples.shift();
  renderChart();
});

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") { closeConnect(); closePw(); }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") { e.preventDefault(); $("#quickTarget").focus(); }
});

hydrateIcons();
setSeg("#iQuality", inlineQuality);
renderChart();
requestAnimationFrame(moveGlider);
setTimeout(() => checkForUpdate(false), 4000);
Promise.all([refreshOverview(), refreshHistory(), refreshPeers()])
  .then(() => { inlineQuality = state.overview.settings.default_quality; setSeg("#iQuality", inlineQuality); })
  .catch((e) => toast(String(e), "bad"));
setInterval(renderHistory, 60_000);

// ---------------------------------------------------------------------------
// Design-preview mock (only used when opened outside the app).
// ---------------------------------------------------------------------------
function mockApi(cmd) {
  const now = Date.now() / 1000;
  const data = {
    get_overview: {
      id: "482913075", id_pretty: "482 913 075", name: "Studio-PC", os: "windows", password: "k7mq2hxr", has_permanent_password: false,
      fingerprint: "3f9a92e8f8a0ef64c1d2a37b5e90aa1b2c3d4e5f60718293a4b5c6d7e8f90a1b", address: "192.168.1.24",
      host: { listening: true, port: 47800, error: null, active: null, input_blocked: false },
      settings: { port: 47800, hosting_enabled: true, rotate_password: true, discoverable: true, default_quality: "Balanced", default_fps: 60, auto_swap_ctrl_cmd: true, sync_clipboard: true, device_name: null, ask_before_accept: true, keep_in_tray: true },
      permissions: { screen_recording: true, accessibility: true }, version: "0.1.0",
    },
    get_history: [
      { direction: "outgoing", peer_name: "Maya's MacBook Pro", peer_os: "macos", target: "731 552 804", started_at: now - 600, duration_s: 1520, ok: true },
      { direction: "incoming", peer_name: "Office-Laptop", peer_os: "windows", target: "192.168.1.12", started_at: now - 7200, duration_s: 312, ok: true },
      { direction: "incoming", peer_name: "Unknown", peer_os: "windows", target: "", started_at: now - 9000, duration_s: 0, ok: false, note: "Wrong password" },
      { direction: "outgoing", peer_name: "Render-Node", peer_os: "windows", target: "192.168.1.40", started_at: now - 90000, duration_s: 4210, ok: true },
    ],
    get_peers: [
      { id: "731552804", name: "Maya's MacBook Pro", os: "macos", addrs: ["192.168.1.31"], port: 47800 },
      { id: "205118937", name: "Render-Node", os: "windows", addrs: ["192.168.1.40"], port: 47800 },
    ],
    regenerate_password: "p3ncv8wd",
  };
  if (cmd === "connect") return new Promise((_, rej) => setTimeout(() => rej("Preview mode: run the Prism app to connect."), 2200));
  return Promise.resolve(data[cmd] ?? null);
}
if (!TAURI) {
  state.liveSession = 1;
  let t = 0;
  setInterval(() => {
    t++;
    state.samples.push({ rtt: 3 + Math.abs(Math.sin(t / 3)) * 4 + Math.random() * 1.5, fps: 52 + Math.random() * 8 });
    if (state.samples.length > 60) state.samples.shift();
    renderChart();
  }, 1000);
}
