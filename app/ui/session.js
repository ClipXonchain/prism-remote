"use strict";

// Session window: hardware-decodes the H.264 stream with WebCodecs and
// forwards keyboard/mouse input. Talks to Rust over a loopback WebSocket.

const TAURI = window.__TAURI__;
const $ = (s) => document.querySelector(s);
const $$ = (s) => [...document.querySelectorAll(s)];
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

const canvas = $("#screen");
const ctx = canvas.getContext("2d", { alpha: false, desynchronized: true });
const sessionId = Number(new URLSearchParams(location.search).get("id"));

let info = null;
let settings = null;
let ws = null;
let ended = false;
let decoder = null;
let codec = null;
let needKey = true;
let hwPref = "prefer-hardware";
let gotFirstFrame = false;
let lastKeyReq = 0;
const decodeStart = new Map();
let decodeMs = 0;

const osLabel = (os) => ({ windows: "Windows", macos: "macOS", linux: "Linux" }[os] || os);
const isMacViewer = /Mac/i.test(navigator.platform || navigator.userAgent);

function toast(text, kind = "info") {
  const el = document.createElement("div");
  el.className = "toast";
  const ic = { ok: ["in", "check"], bad: ["fail", "x"], info: ["neutral", "activity"] }[kind];
  el.innerHTML = `<span class="ev ${ic[0]}">${icon(ic[1])}</span><span>${esc(text)}</span>`;
  $("#toasts").append(el);
  setTimeout(() => el.classList.add("out"), 3200);
  setTimeout(() => el.remove(), 3600);
}

function send(obj) {
  if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(obj));
}
const sendInput = (d) => { if (settings?.allow_input && !ended) send({ t: "input", d }); };
const pushSettings = () => send({ t: "settings", d: settings });

function requestKey() {
  const now = performance.now();
  if (now - lastKeyReq > 400) {
    lastKeyReq = now;
    send({ t: "keyframe" });
  }
}

// ---------------------------------------------------------------------------
// Video
// ---------------------------------------------------------------------------
function codecFromSps(data) {
  for (let i = 0; i + 7 < data.length; i++) {
    if (data[i] === 0 && data[i + 1] === 0 && (data[i + 2] === 1 || (data[i + 2] === 0 && data[i + 3] === 1))) {
      const start = data[i + 2] === 1 ? i + 3 : i + 4;
      if ((data[start] & 0x1f) === 7) {
        const hex = (b) => b.toString(16).padStart(2, "0").toUpperCase();
        return `avc1.${hex(data[start + 1])}${hex(data[start + 2])}${hex(data[start + 3])}`;
      }
    }
  }
  return null;
}

function onFrame(frame) {
  const started = decodeStart.get(frame.timestamp);
  if (started !== undefined) {
    decodeStart.delete(frame.timestamp);
    decodeMs = decodeMs * 0.9 + (performance.now() - started) * 0.1;
  }
  if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
    canvas.width = frame.displayWidth;
    canvas.height = frame.displayHeight;
    if (actual) applyScale();
  }
  ctx.drawImage(frame, 0, 0);
  frame.close();
  if (!gotFirstFrame) {
    gotFirstFrame = true;
    $("#overlay").classList.add("gone");
    canvas.focus();
    scheduleHide();
  }
}

function makeDecoder() {
  decoder = new VideoDecoder({
    output: onFrame,
    error: (e) => {
      console.warn("decoder error", e);
      if (hwPref === "prefer-hardware") hwPref = "no-preference"; // fall back to software
      decoder = null;
      codec = null;
      needKey = true;
      requestKey();
    },
  });
}

function onVideo(buf) {
  const dv = new DataView(buf);
  const key = (dv.getUint8(1) & 1) === 1;
  const ts = Number(dv.getBigUint64(6, true));
  const data = new Uint8Array(buf, 14);

  if (key) {
    const c = codecFromSps(data);
    if (c && (!decoder || decoder.state !== "configured" || c !== codec)) {
      if (!decoder || decoder.state === "closed") makeDecoder();
      try {
        decoder.configure({ codec: c, optimizeForLatency: true, hardwareAcceleration: hwPref });
        codec = c;
      } catch (e) {
        console.warn("configure failed", e);
        return;
      }
    }
    needKey = false;
  }
  if (needKey || !decoder || decoder.state !== "configured") {
    requestKey();
    return;
  }
  // If decoding falls behind, skip ahead to the next keyframe rather than
  // letting latency pile up.
  if (!key && decoder.decodeQueueSize > 2) {
    needKey = true;
    requestKey();
    return;
  }
  decodeStart.set(ts, performance.now());
  if (decodeStart.size > 64) decodeStart.clear();
  decoder.decode(new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp: ts, data }));
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------
function videoRect() {
  const r = canvas.getBoundingClientRect();
  const s = Math.min(r.width / canvas.width, r.height / canvas.height);
  const w = canvas.width * s, h = canvas.height * s;
  return { x: r.left + (r.width - w) / 2, y: r.top + (r.height - h) / 2, w, h };
}
let lastMove = 0;
let pendingMove = null;
function moveTo(e) {
  const v = videoRect();
  const x = (e.clientX - v.x) / v.w, y = (e.clientY - v.y) / v.h;
  if (x < -0.02 || x > 1.02 || y < -0.02 || y > 1.02) return;
  pendingMove = { x: Math.min(1, Math.max(0, x)), y: Math.min(1, Math.max(0, y)) };
  const now = performance.now();
  if (now - lastMove >= 4) flushMove(now);
}
function flushMove(now = performance.now()) {
  if (!pendingMove) return;
  lastMove = now;
  sendInput({ MouseMove: pendingMove });
  pendingMove = null;
}
setInterval(() => flushMove(), 8);

const BUTTONS = ["Left", "Middle", "Right", "Back", "Forward"];
const moveEvent = "onpointerrawupdate" in canvas ? "pointerrawupdate" : "pointermove";
canvas.addEventListener(moveEvent, moveTo);
canvas.addEventListener("pointerdown", (e) => {
  canvas.focus();
  canvas.setPointerCapture(e.pointerId);
  moveTo(e);
  flushMove();
  if (BUTTONS[e.button]) sendInput({ MouseButton: { button: BUTTONS[e.button], down: true } });
  e.preventDefault();
});
canvas.addEventListener("pointerup", (e) => {
  moveTo(e);
  flushMove();
  if (BUTTONS[e.button]) sendInput({ MouseButton: { button: BUTTONS[e.button], down: false } });
  e.preventDefault();
});
canvas.addEventListener("contextmenu", (e) => e.preventDefault());
canvas.addEventListener("auxclick", (e) => e.preventDefault());
canvas.addEventListener("wheel", (e) => {
  const k = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 800 : 1;
  sendInput({ Wheel: { dx: e.deltaX * k, dy: e.deltaY * k } });
  e.preventDefault();
}, { passive: false });

function isLocalShortcut(e) {
  // Full screen toggle stays local: F11, or Ctrl+Cmd+F on a Mac.
  return e.code === "F11" || (isMacViewer && e.metaKey && e.ctrlKey && e.code === "KeyF");
}
window.addEventListener("keydown", (e) => {
  if (ended || document.activeElement?.closest?.(".toolbar")) return;
  if (isLocalShortcut(e)) { e.preventDefault(); toggleFullscreen(); return; }
  sendInput({ Key: { code: e.code, down: true } });
  e.preventDefault();
}, true);
window.addEventListener("keyup", (e) => {
  if (ended || document.activeElement?.closest?.(".toolbar")) return;
  if (isLocalShortcut(e)) return;
  sendInput({ Key: { code: e.code, down: false } });
  e.preventDefault();
}, true);
// Never leave keys stuck on the remote side when this window loses focus.
window.addEventListener("blur", () => sendInput("ReleaseAll"));

// ---------------------------------------------------------------------------
// Toolbar
// ---------------------------------------------------------------------------
let hideTimer = 0;
const toolbar = $("#toolbar");
function showBar() { toolbar.classList.remove("hidden"); scheduleHide(); }
function scheduleHide() {
  clearTimeout(hideTimer);
  hideTimer = setTimeout(() => { if (gotFirstFrame && !toolbar.matches(":hover") && !ended) toolbar.classList.add("hidden"); }, 2600);
}
$("#hotzone").addEventListener("pointerenter", showBar);
toolbar.addEventListener("pointerleave", scheduleHide);

function renderControls() {
  $$("#quality button").forEach((b) => b.classList.toggle("on", b.dataset.v === settings.quality));
  $("#swapBtn").classList.toggle("on", settings.swap_ctrl_cmd);
  $("#swapBtn").title = settings.swap_ctrl_cmd ? "Ctrl ⇄ Cmd swap is on" : "Ctrl ⇄ Cmd swap is off";
  $("#inputBtn").classList.toggle("on", settings.allow_input);
  $("#inputBtn").title = settings.allow_input ? "Control is on (click for view only)" : "View only (click to control)";
  document.body.classList.toggle("view-only", !settings.allow_input);
}
$("#quality").onclick = (e) => {
  const b = e.target.closest("button");
  if (!b) return;
  settings.quality = b.dataset.v;
  renderControls();
  pushSettings();
  canvas.focus();
};
$("#swapBtn").onclick = () => { settings.swap_ctrl_cmd = !settings.swap_ctrl_cmd; renderControls(); pushSettings(); toast(settings.swap_ctrl_cmd ? "Ctrl and Cmd are swapped" : "Keys are sent as-is"); canvas.focus(); };
$("#inputBtn").onclick = () => { if (settings.allow_input) sendInput("ReleaseAll"); settings.allow_input = !settings.allow_input; renderControls(); pushSettings(); canvas.focus(); };
$("#taskBtn").onclick = () => { sendInput("TaskManager"); canvas.focus(); };
$("#display").onchange = (e) => { settings.display = Number(e.target.value); pushSettings(); canvas.focus(); };
$("#endBtn").onclick = () => { send({ t: "bye" }); finish("You ended the session"); };
$("#ovClose").onclick = () => closeWindow();
$("#fsBtn").onclick = () => toggleFullscreen();
$("#noticeClose").onclick = () => { $("#noticeBar").hidden = true; canvas.focus(); };
setupWindowControls($("#wcMin"), $("#wcMax"), $("#wcClose"));

// Fit to window ⇄ actual size (one remote pixel per physical screen pixel).
let actual = false;
function applyScale() {
  $("#stage").classList.toggle("actual", actual);
  canvas.style.width = actual ? `${canvas.width / devicePixelRatio}px` : "";
  canvas.style.height = actual ? `${canvas.height / devicePixelRatio}px` : "";
  $("#fitBtn").classList.toggle("on", actual);
  $("#fitBtn").title = actual ? "Fit to window" : "Actual size";
}
$("#fitBtn").onclick = () => { actual = !actual; applyScale(); canvas.focus(); };

// Copy the current remote picture to the local clipboard as an image.
$("#shotBtn").onclick = async () => {
  try {
    const blob = await new Promise((r) => canvas.toBlob(r, "image/png"));
    await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
    toast("Screenshot copied", "ok");
  } catch {
    toast("Couldn't copy the screenshot", "bad");
  }
  canvas.focus();
};

// Files: the button opens a picker; files dropped on the window are sent too.
async function sendFiles(paths) {
  if (!TAURI || ended) return;
  try {
    await TAURI.core.invoke("send_files", { id: sessionId, paths });
  } catch (e) {
    toast(String(e), "bad");
  }
  canvas.focus();
}
$("#fileBtn").onclick = () => sendFiles(null);
if (TAURI) {
  const showXfer = transferList($("#xfers"), (t) => t.viewer && t.session_id === sessionId, (path) =>
    TAURI.core.invoke("reveal_file", { path }).catch((e) => toast(String(e), "bad")),
  );
  TAURI.event.listen("core", (e) => { if (e.payload.type === "transfer") showXfer(e.payload.data); });
  TAURI.webview.getCurrentWebview().onDragDropEvent((e) => {
    const p = e.payload;
    $("#dropHint").hidden = ended || !(p.type === "enter" || p.type === "over");
    if (p.type === "drop" && p.paths?.length) sendFiles(p.paths);
  });
}

async function toggleFullscreen() {
  if (!TAURI) return;
  const win = TAURI.window.getCurrentWindow();
  const fs = await win.isFullscreen();
  await win.setFullscreen(!fs);
  $("#fsBtn").innerHTML = icon(fs ? "maximize" : "minimize");
  // Capture system shortcuts (Alt+Tab, Win key…) while full screen, where supported.
  try { if (!fs) await navigator.keyboard?.lock?.(); else navigator.keyboard?.unlock?.(); } catch {}
  canvas.focus();
}

function closeWindow() {
  if (TAURI) TAURI.window.getCurrentWindow().close();
  else window.close();
}

function finish(reason) {
  if (ended) return;
  ended = true;
  try { decoder?.close(); } catch {}
  $("#ovLoader").hidden = true;
  $("#ovTitle").textContent = "Session ended";
  $("#ovText").textContent = reason || "The connection was closed.";
  $("#ovClose").hidden = false;
  $("#overlay").classList.remove("gone");
  toolbar.classList.remove("hidden");
  $("#latDot").className = "dot";
}

// ---------------------------------------------------------------------------
// Stats
// ---------------------------------------------------------------------------
function onStats(s) {
  $("#sRtt").textContent = s.rtt_ms < 10 ? s.rtt_ms.toFixed(1) : Math.round(s.rtt_ms);
  $("#sFps").textContent = Math.round(s.fps);
  $("#sMbps").textContent = (s.kbps / 1000).toFixed(s.kbps < 10000 ? 1 : 0);
  $("#sDec").textContent = decodeMs ? decodeMs.toFixed(1) : "–";
  $("#latDot").className = `dot ${s.rtt_ms < 20 ? "ok" : s.rtt_ms < 60 ? "warn" : "bad"}`;
  if (TAURI) TAURI.event.emit("session-stats", { id: sessionId, rtt_ms: s.rtt_ms, fps: s.fps, kbps: s.kbps }).catch(() => {});
}

// ---------------------------------------------------------------------------
// Startup
// ---------------------------------------------------------------------------
async function start() {
  hydrateIcons();
  if (!("VideoDecoder" in window)) {
    finish("This system's web view doesn't support hardware video decoding (WebCodecs). Please update WebView2 / macOS.");
    return;
  }
  if (!TAURI) {
    finish("Open this window from the Prism app.");
    return;
  }
  try {
    info = await TAURI.core.invoke("get_session", { id: sessionId });
  } catch (e) {
    finish(String(e));
    return;
  }
  settings = { ...info.settings };
  $("#peerName").textContent = info.peer_name;
  $("#peerSub").innerHTML = `${esc(osLabel(info.peer_os))} · ${esc(info.address)}<span class="route ${info.route === "relay" ? "relay" : ""}" title="${info.route === "relay" ? "Through the connection server (still end-to-end encrypted)" : "Peer-to-peer"}">${info.route === "relay" ? "Relay" : "Direct"}</span>`;
  $("#peerAvatar").textContent = (info.peer_name || "?").split(/[\s\-_]+/).filter(Boolean).slice(0, 2).map((w) => w[0].toUpperCase()).join("");
  $("#ovTitle").textContent = `Connecting to ${info.peer_name}`;
  $("#dropText").textContent = `Drop to send to ${info.peer_name}`;
  renderControls();

  ws = new WebSocket(info.ws_url);
  ws.binaryType = "arraybuffer";
  ws.onmessage = (ev) => {
    if (typeof ev.data !== "string") return onVideo(ev.data);
    const m = JSON.parse(ev.data);
    switch (m.t) {
      case "stats": onStats(m.d); break;
      case "displays": {
        const sel = $("#display");
        sel.innerHTML = m.d.map((d) => `<option value="${d.index}">${esc(d.name)} · ${d.width}×${d.height}</option>`).join("");
        sel.value = settings.display;
        sel.hidden = m.d.length < 2;
        break;
      }
      case "format": needKey = true; break;
      case "notice":
        // Problems stay on screen until fixed or dismissed; good news is a toast.
        if (/is now allowed/i.test(m.d)) {
          $("#noticeBar").hidden = true;
          toast(m.d, "ok");
        } else {
          $("#noticeText").textContent = m.d;
          $("#noticeBar").hidden = false;
        }
        break;
      case "clipboard": break;
      case "ended": finish(m.d); break;
    }
  };
  ws.onclose = () => finish(ended ? undefined : "The connection was closed.");
}

window.addEventListener("beforeunload", () => send({ t: "bye" }));
start();
