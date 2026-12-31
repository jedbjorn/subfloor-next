//! Whether a review really read what it judges. A change too long for the
//! prompt counts as read only when its text was put before the agent, and
//! with no change at all, a file of the implementation. Each harness reports
//! what its tools returned; a requested path or the model's word is nothing.
use std::{
    collections::HashSet,
    ffi::CString,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
};

/// One review's reading through the shell its harness gave it.
pub(super) struct Reading {
    /// The changed lines of changes.patch, or its headers when it has none
    /// (a rename, a binary file).
    lines: HashSet<String>,
    /// Reads of the patch itself, or of candidate files for an empty patch.
    watch: Option<OwnedFd>,
}

impl Reading {
    pub(super) fn new(root: &Path) -> Self {
        let patch = std::fs::read(root.join("changes.patch")).unwrap_or_default();
        let (mut lines, mut headers) = (HashSet::new(), HashSet::new());
        let mut inside = false;
        for line in String::from_utf8_lossy(&patch).lines() {
            inside = line.starts_with("@@ ") || (inside && !line.starts_with("diff --git "));
            if telling(line) {
                let changed = inside && line.starts_with(['+', '-']);
                let found = if changed { &mut lines } else { &mut headers };
                found.insert(line.trim_end().to_owned());
            }
        }
        Self {
            // The list of changed files alone is not the change.
            lines: if lines.is_empty() { headers } else { lines },
            watch: watch(root),
        }
    }

    /// A matching line from a freshly generated diff is not a patch read.
    pub(super) fn shown(&self, output: &str) -> bool {
        if !self.watch.as_ref().is_some_and(accessed) {
            return false;
        }
        if self.lines.is_empty() {
            return !output.trim().is_empty();
        }
        output.lines().any(|line| {
            let line = line.trim_end();
            let bare = line
                .trim_start()
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .trim_start_matches([':', '\t', ' ']);
            self.lines.contains(line) || self.lines.contains(bare)
        })
    }
}

/// A line that only the change has: not context, and not just a bracket.
fn telling(line: &str) -> bool {
    let marked = line.starts_with(['+', '-'])
        || ["@@ ", "diff --git ", "Binary files "]
            .iter()
            .any(|start| line.starts_with(start));
    marked && line.chars().filter(|c| c.is_alphanumeric()).count() > 2
}

// A receipt confirms an observed read, never coverage. Usually only
// changes.patch counts. With an empty diff REV must instead inspect existing
// code. Watch only real directories in the private copies, never symlinks.
pub(super) fn watch(cwd: &Path) -> Option<OwnedFd> {
    let patch = cwd.join("changes.patch");
    // SAFETY: take unique ownership only of a newly allocated descriptor.
    let fd = unsafe {
        let raw = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        if raw < 0 {
            return None;
        }
        OwnedFd::from_raw_fd(raw)
    };
    let add = |path: &Path, kind: u32| -> Option<()> {
        let path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
        let mask = libc::IN_ACCESS | libc::IN_DONT_FOLLOW | kind;
        // SAFETY: path is a NUL-terminated string valid for this call.
        let watch = unsafe { libc::inotify_add_watch(fd.as_raw_fd(), path.as_ptr(), mask) };
        (watch >= 0).then_some(())
    };
    if std::fs::metadata(&patch).ok()?.len() > 0 {
        add(&patch, 0)?;
    } else {
        let mut dirs = vec![cwd.join(super::WORK), cwd.join("candidate")];
        dirs.retain(|dir| dir.is_dir());
        // Bound both the host's watch set and the scan. Reads outside the
        // observed set cannot authorize approval.
        for _ in 0..4096 {
            let Some(dir) = dirs.pop() else { break };
            if add(&dir, libc::IN_ONLYDIR).is_none() {
                break;
            }
            for entry in std::fs::read_dir(dir).ok()?.flatten() {
                if dirs.len() >= 4096 {
                    break;
                }
                if entry.file_name() != ".git" && entry.file_type().is_ok_and(|t| t.is_dir()) {
                    dirs.push(entry.path())
                }
            }
        }
    }
    Some(fd)
}

pub(super) fn accessed(fd: &OwnedFd) -> bool {
    use std::io::Read;
    let Ok(fd) = fd.try_clone() else { return false };
    let mut file = std::fs::File::from(fd);
    let mut bytes = [0u8; 8192];
    // inotify_event consists of wd, mask, cookie, len and len bytes of name.
    while let Ok(n) = file.read(&mut bytes) {
        if n == 0 {
            break;
        }
        let mut events = &bytes[..n];
        while events.len() >= 16 {
            let mask = u32::from_ne_bytes(events[4..8].try_into().unwrap());
            let len = u32::from_ne_bytes(events[12..16].try_into().unwrap()) as usize;
            if mask & libc::IN_ACCESS != 0 && mask & libc::IN_ISDIR == 0 {
                return true;
            }
            let Some(rest) = events.get(16 + len..) else {
                return false;
            };
            events = rest;
        }
    }
    false
}

#[test]
fn only_the_text_of_the_change_counts_as_reading_it() {
    let scratch = super::process::scratch().unwrap();
    let root = scratch.path();
    let patch = "diff --git a/sum.py b/sum.py\n--- a/sum.py\n+++ b/sum.py\n@@ -1,2 +1,2 @@\n def add(a, b):\n-    return a - b\n+    return a + b\n+}\n";
    std::fs::write(root.join("changes.patch"), patch).unwrap();
    let reading = Reading::new(root);
    assert!(
        !reading.shown(patch),
        "identical text without opening changes.patch"
    );
    for shown in [
        patch,
        "+    return a + b\n",
        "     5\t+    return a + b",
        "5:+    return a + b",
        "tests passed\n-    return a - b",
    ] {
        std::fs::read(root.join("changes.patch")).unwrap();
        assert!(reading.shown(shown), "{shown}");
    }
    for other in [
        "",
        "changes.patch",
        "6 changes.patch",
        "def add(a, b):\n    return a + b",
        " def add(a, b):",
        "+}",
        "-rw-r--r-- 1 a a 9 changes.patch",
        "diff --git a/sum.py b/sum.py\n--- a/sum.py\n+++ b/sum.py",
        "4:@@ -1,2 +1,2 @@",
    ] {
        std::fs::read(root.join("changes.patch")).unwrap();
        assert!(!reading.shown(other), "{other}");
    }
    // A rename has no other text to show.
    let rename = "diff --git a/sum.py b/add.py\nsimilarity index 100%\nrename from sum.py\n";
    std::fs::write(root.join("changes.patch"), rename).unwrap();
    let reading = Reading::new(root);
    std::fs::read(root.join("changes.patch")).unwrap();
    assert!(reading.shown("1:diff --git a/sum.py b/add.py"));
    // With nothing changed, output from a file of the implementation counts.
    std::fs::create_dir_all(root.join("candidate/src")).unwrap();
    std::fs::create_dir_all(root.join("work/.git")).unwrap();
    for name in ["candidate/src/sum.py", "work/.git/HEAD", "changes.patch"] {
        std::fs::write(root.join(name), "a + b").unwrap();
    }
    std::fs::write(root.join("changes.patch"), "").unwrap();
    let reading = Reading::new(root);
    std::fs::read(root.join("work/.git/HEAD")).unwrap();
    assert!(!reading.shown("ref: candidate"));
    std::fs::read(root.join("candidate/src/sum.py")).unwrap();
    assert!(reading.shown("a + b"));
}
