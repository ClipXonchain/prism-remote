"use strict";

// File transfer list, shared by the main and session windows. Returns a
// function to call with each `transfer` core event; `accept` picks the ones
// this window owns, `reveal(path)` shows a received file in the folder.
function transferList(root, accept, reveal) {
  const rows = new Map();
  const size = (b) => (b >= 1e9 ? (b / 1e9).toFixed(1) + " GB" : b >= 1e6 ? (b / 1e6).toFixed(1) + " MB" : Math.max(1, Math.round(b / 1e3)) + " KB");
  const drop = (id) => {
    const el = rows.get(id);
    if (!el) return;
    rows.delete(id);
    el.classList.add("out");
    setTimeout(() => el.remove(), 280);
  };
  return (t) => {
    if (!accept(t)) return;
    let el = rows.get(t.id);
    if (!el) {
      el = document.createElement("div");
      el.className = "xfer";
      el.innerHTML = `<span class="ev ${t.incoming ? "in" : "out"}">${icon(t.incoming ? "download" : "upload")}</span>
        <div class="xf-txt"><b></b><small></small><div class="xf-bar"><i></i></div></div>
        <button class="btn ghost sm" hidden>Show</button>
        <button class="icon-btn sm" title="Dismiss" aria-label="Dismiss">${icon("x")}</button>`;
      el.lastElementChild.onclick = () => drop(t.id);
      root.append(el);
      rows.set(t.id, el);
    }
    el.querySelector("b").textContent = t.name;
    el.querySelector(".xf-bar i").style.width = (t.done ? 100 : t.total ? Math.min(100, (t.sent / t.total) * 100) : 0) + "%";
    el.classList.toggle("bad", !!t.error);
    el.classList.toggle("done", t.done && !t.error);
    el.querySelector("small").textContent = t.error
      ? t.error
      : t.done
        ? `${t.incoming ? "Saved in Downloads › Prism" : "Sent"} · ${size(t.total)}`
        : `${t.incoming ? "Receiving" : "Sending"} · ${size(t.sent)} of ${size(t.total)}`;
    const show = el.querySelector(".btn");
    show.hidden = !(t.done && t.path);
    show.onclick = () => reveal(t.path);
    if (t.done && !t.error) setTimeout(() => drop(t.id), t.incoming ? 15000 : 4000);
  };
}
