// Shared window chrome: Windows-style caption buttons for the frameless
// windows. On macOS the native traffic lights are used instead (CSS hides these).
const WC_MAX = '<svg viewBox="0 0 10 10"><rect x="0.5" y="0.5" width="9" height="9" rx="1" fill="none" stroke="currentColor"/></svg>';
const WC_RESTORE = '<svg viewBox="0 0 10 10"><rect x="0.5" y="2.5" width="7" height="7" rx="1" fill="none" stroke="currentColor"/><path d="M2.5 2.5V1.5a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-1" fill="none" stroke="currentColor"/></svg>';

function setupWindowControls(min, max, close) {
  const T = window.__TAURI__;
  max.innerHTML = WC_MAX;
  if (!T) return;
  const win = T.window.getCurrentWindow();
  min.onclick = () => win.minimize();
  max.onclick = () => win.toggleMaximize();
  close.onclick = () => win.close();
  const sync = async () => {
    const m = await win.isMaximized();
    max.innerHTML = m ? WC_RESTORE : WC_MAX;
    max.title = m ? "Restore" : "Maximize";
  };
  sync();
  win.onResized(() => sync());
}
