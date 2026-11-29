// Prism website: OS-aware download buttons, live release info, small niceties.
(() => {
  const REPO = "ClipXonchain/prism-remote";
  const RELEASES = `https://github.com/${REPO}/releases/latest`;
  const $ = (s) => document.querySelector(s);

  // --- Which platform is the visitor on? ---
  const ua = navigator.userAgent;
  const platform = /Mac|iPhone|iPad/i.test(ua) ? "mac" : /Windows/i.test(ua) ? "win" : "other";

  function setDownload(asset, label, fine) {
    for (const id of ["#dlPrimary", "#dlPrimary2"]) {
      const a = $(id);
      if (a) a.href = asset || RELEASES;
    }
    if (label) $("#dlPrimaryLabel").textContent = label;
    if (fine) $("#dlFine").textContent = fine;
  }

  if (platform === "mac") setDownload(null, "Download for macOS", "Universal app for Apple Silicon and Intel, macOS 12.3 or later. Also available for Windows.");
  else if (platform === "win") setDownload(null, "Download for Windows", "Windows 10 and 11, 64-bit. Also available for macOS.");
  else setDownload(null, "Download Prism", "Available for Windows 10/11 and macOS 12.3+ (Apple Silicon and Intel).");

  // --- Latest release: link straight to the right installer ---
  fetch(`https://api.github.com/repos/${REPO}/releases/latest`, { headers: { Accept: "application/vnd.github+json" } })
    .then((r) => (r.ok ? r.json() : Promise.reject(r.status)))
    .then((rel) => {
      const v = rel.tag_name || "";
      if (v) $("#heroVersion").textContent = v;
      const find = (re) => rel.assets?.find((a) => re.test(a.name))?.browser_download_url;
      if (platform === "mac") setDownload(find(/\.dmg$/i), `Download for macOS · ${v}`);
      else if (platform === "win") setDownload(find(/x64-setup\.exe$/i) || find(/\.msi$/i), `Download for Windows · ${v}`);
    })
    .catch(() => { /* keep the releases-page fallback */ });

  // --- GitHub stars in the nav (hidden until known) ---
  fetch(`https://api.github.com/repos/${REPO}`)
    .then((r) => (r.ok ? r.json() : Promise.reject()))
    .then((repo) => {
      const n = repo.stargazers_count;
      if (typeof n === "number" && n > 0) {
        const el = $("#stars");
        el.textContent = n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
        el.hidden = false;
      }
    })
    .catch(() => {});

  // --- Nav border once scrolled ---
  const nav = $("#nav");
  const onScroll = () => nav.classList.toggle("scrolled", window.scrollY > 8);
  onScroll();
  window.addEventListener("scroll", onScroll, { passive: true });

  // --- Copy buttons ---
  document.querySelectorAll("[data-copy]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(btn.dataset.copy);
        btn.textContent = "Copied";
        setTimeout(() => (btn.textContent = "Copy"), 1400);
      } catch { /* clipboard unavailable */ }
    });
  });

  // --- Gentle one-time entrance for sections ---
  if ("IntersectionObserver" in window && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
    const targets = document.querySelectorAll(".section .wrap > *, .numbers .grid4, .final .wrap > *");
    targets.forEach((el) => el.classList.add("reveal"));
    const io = new IntersectionObserver((entries) => {
      for (const e of entries) {
        if (e.isIntersecting) { e.target.classList.add("in"); io.unobserve(e.target); }
      }
    }, { rootMargin: "0px 0px -8% 0px" });
    targets.forEach((el) => io.observe(el));
  }
})();
