// Runs before first paint: platform class + saved theme (no flash).
document.documentElement.classList.add(/Mac/i.test(navigator.userAgent) ? "mac" : "win");
try {
  const t = localStorage.getItem("prism-theme");
  if (t) document.documentElement.dataset.theme = t;
} catch {}
