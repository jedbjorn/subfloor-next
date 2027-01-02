//! What the host says about memory and its processors: the total, what is
//! available now, the pressure, the processor load, and the peak resident memory of one turn's processes. Only a
//! scratch server takes the test overrides `SF_MEMORY_TOTAL` and
//! `SF_MEMORY_AVAILABLE` (MiB; the second may name a file holding the number,
//! read again on every pass), `SF_MEMORY_PRESSURE` and `SF_CPU_LOAD`.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

fn scratch() -> bool {
    std::env::var_os("SF_SCRATCH_SERVER").is_some_and(|v| v == "1")
}

/// A test override, honoured only by a scratch server.
pub(crate) fn test_override(name: &str) -> Option<String> {
    scratch()
        .then(|| std::env::var(name).ok())
        .flatten()
        .filter(|v| !v.trim().is_empty())
}

pub(crate) fn test_reading(name: &str) -> Option<String> {
    let value = test_override(name)?;
    if value.starts_with('/') {
        std::fs::read_to_string(value.trim()).ok()
    } else {
        Some(value)
    }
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
    if let Some(value) = test_reading("SF_MEMORY_AVAILABLE") {
        return value.trim().parse().ok();
    }
    meminfo("MemAvailable").map(|kb| kb / 1024)
}

/// How many bytes one value that has to be whole in memory may take now: an
/// eighth of what is free. PostgreSQL ends a field at 1 GiB.
pub(crate) fn room() -> usize {
    let free = available_mb().unwrap_or(512) / 8;
    usize::try_from(free.clamp(16, 512)).unwrap_or(16) << 20
}

/// Memory pressure: the share of the last ten seconds some task stalled
/// on memory. None when the kernel has no PSI or a test sets memory.
pub(crate) fn pressure() -> Option<f64> {
    if let Some(value) = test_reading("SF_MEMORY_PRESSURE") {
        return value.trim().parse().ok();
    }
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

/// Processors this server may use.
pub(crate) fn cores() -> usize {
    std::thread::available_parallelism().map_or(2, usize::from)
}

/// Runnable tasks per processor over the last minute: 1.0 is fully busy.
/// None when a test fixes the readings.
pub(crate) fn load() -> Option<f64> {
    if let Some(value) = test_reading("SF_CPU_LOAD") {
        return value.trim().parse().ok();
    }
    if test_override("SF_MEMORY_AVAILABLE").is_some() {
        return None;
    }
    let text = std::fs::read_to_string("/proc/loadavg").ok()?;
    let load: f64 = text.split_whitespace().next()?.parse().ok()?;
    Some(load / cores() as f64)
}

/// One process as /proc/PID/stat shows it.
struct Process {
    parent: u32,
    rss_pages: u64,
    /// Processor time so far, its ended children's included.
    ticks: u64,
}

fn stat(pid: u32) -> Option<Process> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name may hold spaces and parentheses: fields start after the last ')'.
    let rest = &text[text.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After the name: state(3) ppid(4) ... utime(14) stime cutime cstime ...
    // rss(24), counted from field 3.
    let ticks = fields.get(11..15)?.iter();
    Some(Process {
        parent: fields.get(1)?.parse().ok()?,
        rss_pages: fields.get(21)?.parse().ok()?,
        ticks: ticks.filter_map(|t| t.parse::<u64>().ok()).sum(),
    })
}

fn page_kb() -> u64 {
    // SAFETY: sysconf has no preconditions.
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if size > 0 { size as u64 / 1024 } else { 4 }
}

/// Every process on this computer by its parent.
fn processes() -> HashMap<u32, Vec<(u32, Process)>> {
    let mut children: HashMap<u32, Vec<(u32, Process)>> = HashMap::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse().ok())
            && let Some(process) = stat(pid)
        {
            children
                .entry(process.parent)
                .or_default()
                .push((pid, process));
        }
    }
    children
}

/// Processor time used by these children of the server and everything below
/// them, ended ones included.
pub(crate) fn processor(roots: &[u32]) -> Duration {
    let children = processes();
    let below = |pid: u32| children.get(&pid).into_iter().flatten();
    let mut stack: Vec<&(u32, Process)> = below(std::process::id())
        .filter(|(pid, _)| roots.contains(pid))
        .collect();
    let mut ticks = 0;
    while let Some((pid, process)) = stack.pop() {
        ticks += process.ticks;
        stack.extend(below(*pid));
    }
    // SAFETY: sysconf has no preconditions.
    let second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1);
    Duration::from_secs_f64(ticks as f64 / second as f64)
}

/// Resident memory in KiB of the server's descendants started in `cwd`, and
/// everything below them. A turn's harness runs in its own checkout or
/// scratch directory, so the directory tells two turns apart. The harness
/// may sit below a sandbox launcher in its own PID namespace; from here its
/// processes are still in /proc with their host IDs.
fn resident_kb(cwd: &Path) -> Option<u64> {
    let me = std::process::id();
    let children = processes();
    // Walk down from the server. The first process found in `cwd` on a
    // branch counts with its whole subtree.
    let (mut total, mut found) = (0, false);
    let mut stack = vec![(me, false)];
    while let Some((pid, counted)) = stack.pop() {
        for (child, process) in children.get(&pid).into_iter().flatten() {
            let inside = counted
                || std::fs::read_link(format!("/proc/{child}/cwd")).is_ok_and(|dir| dir == cwd);
            if inside {
                total += process.rss_pages;
                found = true;
            }
            stack.push((*child, inside));
        }
    }
    found.then(|| total * page_kb())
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

    #[test]
    fn finds_a_turn_below_a_launcher_in_another_directory() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().canonicalize().unwrap();
        // Like the sandbox launcher: started elsewhere, the harness in `cwd`.
        let mut launcher = std::process::Command::new("/bin/sh")
            .args(["-c", "(cd \"$0\" && exec sleep 100)"])
            .arg(&cwd)
            .current_dir("/")
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut seen = None;
        while seen.is_none() && std::time::Instant::now() < deadline {
            seen = resident_kb(&cwd);
            std::thread::sleep(Duration::from_millis(50));
        }
        launcher.kill().unwrap();
        launcher.wait().unwrap();
        assert!(seen.is_some_and(|kb| kb > 0), "{seen:?}");
        assert!(resident_kb(Path::new("/nonexistent-turn")).is_none());
    }
}
