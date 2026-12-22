//! What the host says about memory: the total, what is available now, the
//! pressure, and the peak resident memory of one turn's processes. Only a
//! scratch server takes the test overrides `SF_MEMORY_TOTAL` and
//! `SF_MEMORY_AVAILABLE` (MiB; the second may name a file holding the number,
//! read again on every pass).
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

fn scratch() -> bool {
    std::env::var_os("SF_SCRATCH_SERVER").is_some_and(|v| v == "1")
}

/// A test override, honoured only by a scratch server.
pub(super) fn test_override(name: &str) -> Option<String> {
    scratch()
        .then(|| std::env::var(name).ok())
        .flatten()
        .filter(|v| !v.trim().is_empty())
}

fn meminfo(key: &str) -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    text.lines().find_map(|line| {
        let rest = line.strip_prefix(key)?.strip_prefix(':')?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    })
}

/// MemTotal in MiB.
pub(crate) fn total_mb() -> Option<u64> {
    if let Some(value) = test_override("SF_MEMORY_TOTAL") {
        return value.trim().parse().ok();
    }
    meminfo("MemTotal").map(|kb| kb / 1024)
}

/// MemAvailable in MiB, now.
pub(crate) fn available_mb() -> Option<u64> {
    if let Some(value) = test_override("SF_MEMORY_AVAILABLE") {
        let text = if value.starts_with('/') {
            std::fs::read_to_string(value.trim()).ok()?
        } else {
            value
        };
        return text.trim().parse().ok();
    }
    meminfo("MemAvailable").map(|kb| kb / 1024)
}

/// Memory pressure: the share of the last ten seconds some task stalled
/// on memory. None when the kernel has no PSI or a test sets memory.
pub(crate) fn pressure() -> Option<f64> {
    if test_override("SF_MEMORY_AVAILABLE").is_some() {
        return None;
    }
    let text = std::fs::read_to_string("/proc/pressure/memory").ok()?;
    let line = text.lines().find(|l| l.starts_with("some "))?;
    line.split_whitespace()
        .find_map(|field| field.strip_prefix("avg10="))?
        .parse()
        .ok()
}

/// One process as /proc/PID/stat shows it.
struct Process {
    parent: u32,
    rss_pages: u64,
}

fn stat(pid: u32) -> Option<Process> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name may hold spaces and parentheses: fields start after the last ')'.
    let rest = &text[text.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After the name: state(3) ppid(4) ... rss(24), counted from field 3.
    Some(Process {
        parent: fields.get(1)?.parse().ok()?,
        rss_pages: fields.get(21)?.parse().ok()?,
    })
}

fn page_kb() -> u64 {
    // SAFETY: sysconf has no preconditions.
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if size > 0 { size as u64 / 1024 } else { 4 }
}

/// Resident memory in KiB of the server's children started in `cwd` and
/// everything below them. A turn's harness runs in its own checkout or
/// scratch directory, so the directory tells two turns apart.
fn resident_kb(cwd: &Path) -> Option<u64> {
    let me = std::process::id();
    let mut table = HashMap::new();
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if let Some(process) = stat(pid) {
            table.insert(pid, process);
        }
    }
    let mut roots: Vec<u32> = table
        .iter()
        .filter(|(pid, p)| {
            p.parent == me
                && std::fs::read_link(format!("/proc/{pid}/cwd")).is_ok_and(|dir| dir == cwd)
        })
        .map(|(pid, _)| *pid)
        .collect();
    if roots.is_empty() {
        return None;
    }
    let mut total = 0;
    while let Some(pid) = roots.pop() {
        if let Some(process) = table.remove(&pid) {
            total += process.rss_pages;
            roots.extend(
                table
                    .iter()
                    .filter(|(_, p)| p.parent == pid)
                    .map(|(child, _)| *child),
            );
        }
    }
    Some(total * page_kb())
}

/// Samples a turn's processes every second until dropped, keeping the peak.
pub(crate) struct Peak {
    peak: std::sync::Arc<std::sync::atomic::AtomicU64>,
    task: tokio::task::JoinHandle<()>,
}

impl Peak {
    pub(crate) fn watch(cwd: &Path) -> Self {
        let cwd: PathBuf = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
        let peak = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let seen = peak.clone();
        let task = tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tick.tick().await;
                let dir = cwd.clone();
                if let Ok(Some(kb)) = tokio::task::spawn_blocking(move || resident_kb(&dir)).await {
                    seen.fetch_max(kb, std::sync::atomic::Ordering::Relaxed);
                }
            }
        });
        Self { peak, task }
    }

    /// The highest reading so far, if the turn's processes were ever seen.
    pub(crate) fn kb(&self) -> Option<i64> {
        let kb = self.peak.load(std::sync::atomic::Ordering::Relaxed);
        (kb > 0).then_some(kb as i64)
    }
}

impl Drop for Peak {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_host() {
        assert!(total_mb().is_some_and(|mb| mb > 0));
        assert!(available_mb().is_some());
        let me = stat(std::process::id()).unwrap();
        assert!(me.rss_pages > 0 && me.parent > 0);
    }
}
