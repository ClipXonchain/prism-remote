//! File transfer, both ways, on per-file QUIC streams (see [`prism_proto::file`]).
//!
//! Received files go to `Downloads/Prism` and are written to a `.part` file
//! first, so a cut-off transfer never leaves a half file under the real name.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::broadcast;

use prism_proto::file::{Done, Header, MAX_SIZE};

use crate::wire::{read_msg, write_msg};
use crate::CoreEvent;

const CHUNK: usize = 256 * 1024;
/// A write that makes no progress this long means the other side stopped reading
/// (or runs a Prism without file transfer).
const STALL: Duration = Duration::from_secs(30);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Progress of one file, sent as [`CoreEvent::Transfer`].
#[derive(Serialize, Debug, Clone)]
pub struct Transfer {
    pub id: u64,
    pub session_id: u64,
    /// This device is the viewer in that session (an outgoing session).
    pub viewer: bool,
    pub incoming: bool,
    pub name: String,
    pub sent: u64,
    pub total: u64,
    pub done: bool,
    pub error: Option<String>,
    /// Where a received file was saved.
    pub path: Option<String>,
}

struct Reporter<'a> {
    events: &'a broadcast::Sender<CoreEvent>,
    t: Transfer,
    last: Instant,
}

impl<'a> Reporter<'a> {
    fn new(events: &'a broadcast::Sender<CoreEvent>, session_id: u64, viewer: bool, incoming: bool, name: String, total: u64) -> Self {
        let t =
            Transfer { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), session_id, viewer, incoming, name, sent: 0, total, done: false, error: None, path: None };
        let r = Self { events, t, last: Instant::now() };
        r.emit();
        r
    }

    fn emit(&self) {
        let _ = self.events.send(CoreEvent::Transfer(self.t.clone()));
    }

    fn progress(&mut self, sent: u64) {
        self.t.sent = sent;
        if self.last.elapsed() >= Duration::from_millis(100) {
            self.last = Instant::now();
            self.emit();
        }
    }

    fn finish(mut self, result: Result<Option<PathBuf>>) {
        self.t.done = true;
        match result {
            Ok(path) => {
                self.t.sent = self.t.total;
                self.t.path = path.map(|p| p.display().to_string());
            }
            Err(e) => self.t.error = Some(format!("{e:#}")),
        }
        self.emit();
    }
}

/// Sends one file and waits for the other side to confirm it was saved.
pub async fn send_file(conn: &quinn::Connection, path: &Path, session_id: u64, viewer: bool, events: &broadcast::Sender<CoreEvent>) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let mut rep = Reporter::new(events, session_id, viewer, false, name.clone(), 0);
    let result = async {
        let mut file = tokio::fs::File::open(path).await.with_context(|| format!("Couldn't open {}", path.display()))?;
        let meta = file.metadata().await?;
        if !meta.is_file() {
            bail!("Only files can be sent, not folders.");
        }
        let size = meta.len();
        rep.t.total = size;
        rep.emit();
        let (mut send, mut recv) = conn.open_bi().await.context("The session has ended.")?;
        send.set_priority(-1).ok(); // never slow the picture down
        let sent = async {
            write_msg(&mut send, &Header { name, size }).await?;
            let mut buf = vec![0u8; CHUNK];
            let mut sent = 0u64;
            loop {
                let n = file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                sent += n as u64;
                if sent > size {
                    bail!("The file changed while it was being sent.");
                }
                tokio::time::timeout(STALL, send.write_all(&buf[..n])).await.context("The other device stopped responding.")??;
                rep.progress(sent);
            }
            if sent != size {
                bail!("The file changed while it was being sent.");
            }
            send.finish()?;
            anyhow::Ok(())
        }
        .await;
        // On success, or when the receiver refused mid-way, its answer explains what happened.
        let answer = tokio::time::timeout(if sent.is_ok() { STALL } else { Duration::from_secs(2) }, read_msg::<Done>(&mut recv)).await;
        match (sent, answer) {
            (_, Ok(Ok(Done { ok: false, message }))) => bail!(message),
            (Ok(()), Ok(Ok(Done { ok: true, .. }))) => Ok(None),
            (Err(e), _) => Err(e),
            (Ok(()), _) => bail!("The other device didn't confirm the file. It may need a newer version of Prism."),
        }
    }
    .await;
    rep.finish(result);
}

/// Accepts files the other side sends until the connection closes.
/// `refuse` returns a reason to turn a file down.
pub async fn accept_files(conn: quinn::Connection, session_id: u64, viewer: bool, events: broadcast::Sender<CoreEvent>, refuse: impl Fn() -> Option<String>) {
    while let Ok((send, recv)) = conn.accept_bi().await {
        let refused = refuse();
        let events = events.clone();
        tokio::spawn(async move { receive_file(send, recv, &download_dir(), session_id, viewer, &events, refused).await });
    }
}

async fn receive_file(
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    dir: &Path,
    session_id: u64,
    viewer: bool,
    events: &broadcast::Sender<CoreEvent>,
    refused: Option<String>,
) {
    let Ok(Ok(header)) = tokio::time::timeout(Duration::from_secs(15), read_msg::<Header>(&mut recv)).await else {
        return;
    };
    let name = sanitize(&header.name);
    let mut rep = Reporter::new(events, session_id, viewer, true, name.clone(), header.size);
    let result = async {
        if let Some(reason) = refused {
            bail!(reason);
        }
        if header.size > MAX_SIZE {
            bail!("The file is too big.");
        }
        tokio::fs::create_dir_all(dir).await.with_context(|| format!("Couldn't create {}", dir.display()))?;
        let part = dir.join(format!("{name}.{}.part", rep.t.id));
        let written = async {
            let mut file = tokio::fs::File::create(&part).await?;
            let mut buf = vec![0u8; CHUNK];
            let mut got = 0u64;
            while let Some(n) = recv.read(&mut buf).await? {
                got += n as u64;
                if got > header.size {
                    bail!("The other device sent more than it announced.");
                }
                file.write_all(&buf[..n]).await?;
                rep.progress(got);
            }
            if got != header.size {
                bail!("The transfer was interrupted.");
            }
            file.flush().await?;
            drop(file);
            let dest = reserve(dir, &name)?;
            tokio::fs::rename(&part, &dest).await?;
            anyhow::Ok(dest)
        }
        .await;
        if written.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        written
    }
    .await;
    let done = match &result {
        Ok(p) => Done { ok: true, message: p.file_name().unwrap_or_default().to_string_lossy().into_owned() },
        Err(e) => Done { ok: false, message: format!("{e:#}") },
    };
    if !done.ok {
        let _ = recv.stop(0u32.into());
    }
    let _ = write_msg(&mut send, &done).await;
    let _ = send.finish();
    rep.finish(result.map(Some));
}

/// `Downloads/Prism` (or `PRISM_DOWNLOAD_DIR`, used by tests).
pub fn download_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("PRISM_DOWNLOAD_DIR") {
        return dir.into();
    }
    let dirs = directories::UserDirs::new();
    let base = dirs.as_ref().and_then(|d| d.download_dir().map(Path::to_path_buf)).or_else(|| dirs.as_ref().map(|d| d.home_dir().to_path_buf()));
    base.unwrap_or_else(std::env::temp_dir).join("Prism")
}

/// Turns a name from the other device into a plain file name that's valid on
/// Windows and macOS and can't climb out of the download folder.
pub fn sanitize(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base.chars().map(|c| if c.is_control() || r#"<>:"|?*"#.contains(c) { '_' } else { c }).collect();
    // Windows drops trailing dots and spaces, so "..", ". ." and "a." are trimmed here too.
    let mut s: String = cleaned.trim_start().trim_end_matches(['.', ' ']).chars().take(200).collect();
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        s.insert(0, '_');
    }
    if s.is_empty() {
        s = "file".into();
    }
    s
}

/// Claims `name` in `dir`, or "name (1).ext", "name (2).ext"…, by creating it
/// empty, so two files with the same name never overwrite each other.
fn reserve(dir: &Path, name: &str) -> Result<PathBuf> {
    let p = Path::new(name);
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for i in 0..10_000 {
        let candidate = if i == 0 { dir.join(name) } else { dir.join(format!("{stem} ({i}){ext}")) };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("Couldn't save to {}", dir.display())),
        }
    }
    bail!("Too many files named {name}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_names() {
        assert_eq!(sanitize("report.pdf"), "report.pdf");
        assert_eq!(sanitize("../../etc/passwd"), "passwd");
        assert_eq!(sanitize("C:\\Windows\\evil.exe"), "evil.exe");
        assert_eq!(sanitize(".."), "file");
        assert_eq!(sanitize(". ."), "file");
        assert_eq!(sanitize(""), "file");
        assert_eq!(sanitize("a<b>c?.txt"), "a_b_c_.txt");
        assert_eq!(sanitize("con.txt"), "_con.txt");
        assert_eq!(sanitize("COM1"), "_COM1");
        assert_eq!(sanitize("COMMA.txt"), "COMMA.txt");
        assert_eq!(sanitize("notes. "), "notes");
        assert_eq!(sanitize(".bashrc"), ".bashrc");
    }

    #[test]
    fn reserve_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("prism-reserve-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = reserve(&dir, "a.txt").unwrap();
        let b = reserve(&dir, "a.txt").unwrap();
        let c = reserve(&dir, "noext").unwrap();
        let d = reserve(&dir, "noext").unwrap();
        assert_eq!(a.file_name().unwrap(), "a.txt");
        assert_eq!(b.file_name().unwrap(), "a (1).txt");
        assert_eq!(d.file_name().unwrap(), "noext (1)");
        assert_ne!(c, d);
        std::fs::remove_dir_all(&dir).ok();
    }
}
