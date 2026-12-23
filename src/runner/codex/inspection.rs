//! Codex read-only mode on its own still allows host reads. Isolate every
//! inspection command. Only PR repairs need a native environment, limited
//! to patching the private checkout with no native shell or delegation.
use super::{Interactive, process, rpc};
use crate::{
    outputs,
    runner::{Progress, drive},
    vault::detect::Direction,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    ffi::CString,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::fs::MetadataExt,
    path::Path,
    time::Duration,
};
use tokio::{fs, io::AsyncReadExt, process::Command, time::timeout};
use uuid::Uuid;

// Keep the code-mode host on (see codex::settings). Its nested tools use the
// same router and permission profile. Without an environment, apply_patch
// cannot write a read-only copy.
pub(super) fn restrict(cmd: &mut Command) {
    for setting in [
        "features.shell_tool=false",
        "features.unified_exec=false",
        "features.code_mode=false",
        "features.view_image=false",
        "features.image_generation=false",
        "features.computer_use=false",
        "features.browser_use=false",
        "features.request_permissions_tool=false",
        "features.goals=false",
        "skills.bundled.enabled=false",
        "notify=[]",
        "instructions=\"\"",
        "developer_instructions=\"\"",
        "compact_prompt=\"\"",
    ] {
        cmd.args(["-c", setting]);
    }
}

pub(super) async fn probe(cwd: &Path) -> Result<()> {
    // Fail before dispatch if this host cannot provide confined inspection.
    let probe = [
        "sh",
        "-c",
        "test -d candidate && test -r changes.patch && test ! -w .",
    ];
    let result = execute(cwd, &probe).await;
    ensure!(
        result.is_ok_and(|probe| probe.success),
        "Cannot start the read-only review tool. Check Bubblewrap and Linux user namespace support. Prompt withheld."
    );
    Ok(())
}

pub(super) async fn probe_repair(cwd: &Path) -> Result<()> {
    let probe = [
        "sh",
        "-c",
        "test -r package.json && test ! -w . && test ! -s .git",
    ];
    ensure!(
        inspect(cwd, &probe, true).await.is_ok_and(|r| r.success),
        "Cannot start private repair inspection. Check Bubblewrap and Linux user namespace support."
    );
    Ok(())
}

pub(super) async fn configure(
    server: &mut Interactive,
    cwd: &Path,
    params: &mut Value,
    kind: &str,
    tools: &mut Vec<Value>,
) -> Result<String> {
    // Don't insert account skills or their paths into the review context.
    // These are per-thread overrides. Nothing is written to the CLI profile.
    let listing = rpc(server, 5, "skills/list", json!({"cwds":[cwd]})).await?;
    let skills = listing["data"][0]["skills"]
        .as_array()
        .context("Cannot inspect Codex skills")?;
    let mut disabled = Vec::new();
    for skill in skills {
        let path = skill["path"]
            .as_str()
            .context("Unknown Codex skill format")?;
        disabled.push(json!({"path":path,"enabled":false}));
    }
    params["config"]["skills"] = json!({"bundled":{"enabled":false},"config":disabled});
    // A unique name prevents a profile on disk from extending this policy
    // through table merging. Verify the negotiated result before turn/start.
    let profile = format!("subfloor_{}", Uuid::new_v4().simple());
    let mut filesystem = json!({":root":"none"});
    let repair = kind == "build";
    if repair {
        filesystem[cwd.to_str().context("Invalid repair path")?] = json!("write");
        filesystem[cwd.join(".git").to_str().context("Invalid Git path")?] = json!("none");
    } else {
        params["environments"] = json!([]);
    }
    params["config"]["permissions"] = json!({&profile:{
        "filesystem":filesystem, "network":{"enabled":false}
    }});
    params["permissions"] = json!(profile);
    params["selectedCapabilityRoots"] = json!([]);
    if kind != "review" && !repair {
        return Ok(profile);
    }
    tools.push(json!({
        "name":"shell","type":"function","deferLoading":false,
        "description": if repair {
            "Inspect the checkout read-only at /workspace. Supply argv such as [\"cat\",\"package.json\"]. No network or host files. Output limited to 64 KiB. Make edits with apply_patch using checkout-relative paths."
        } else {
            "Inspect the read-only copy at /workspace. Supply argv, e.g. [\"cat\",\"changes.patch\"] or [\"sh\",\"-c\",\"ls candidate\"]. No network or host files. Output limited to 64 KiB per call. Use smaller ranges to inspect longer files."
        },
        "inputSchema":{"type":"object","properties":{"command":{"type":"array","items":{"type":"string"}}},
            "required":["command"],"additionalProperties":false}
    }));
    if !repair
        && fs::symlink_metadata(cwd.join("proofs"))
            .await
            .is_ok_and(|dir| dir.is_dir())
    {
        tools.push(json!({
            "name":"inspect_proof","type":"function","deferLoading":false,
            "description":"View a saved Live drive screenshot. Supply the basename from proofs/, without a directory.",
            "inputSchema":{"type":"object","properties":{"name":{"type":"string"}},
                "required":["name"],"additionalProperties":false}
        }));
    }
    Ok(profile)
}

pub(super) fn confirm(thread: &Value, profile: &str, repair: Option<&Path>) -> Result<()> {
    let environments = match repair {
        Some(cwd) => json!([{"environmentId":"local","cwd":cwd,"runtimeWorkspaceRoots":[cwd]}]),
        None => json!([]),
    };
    ensure!(
        thread["thread"]["environments"] == environments
            && thread["thread"]["ephemeral"] == true
            && thread["runtimeWorkspaceRoots"] == json!(repair.as_slice())
            && thread["activePermissionProfile"]["id"] == profile
            && thread["activePermissionProfile"]["extends"].is_null(),
        "Codex did not confirm an isolated session. Update the installed CLI. Prompt withheld."
    );
    ensure!(
        thread["instructionSources"] == json!([]),
        "Codex loaded account instructions. Use a dedicated Codex profile without global AGENTS.md or choose another provider. Prompt withheld."
    );
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    command: Vec<String>,
}

pub(super) async fn respond(
    server: &mut Interactive,
    frame: &Value,
    cwd: &Path,
    repair: bool,
    progress: &Progress,
) -> Result<bool> {
    if frame["params"]["tool"] == "inspect_proof" {
        let name = frame["params"]["arguments"]["name"]
            .as_str()
            .unwrap_or_default();
        let result = match proof_image(cwd, name).await {
            Some(url) => {
                json!({"success":true,"contentItems":[{"type":"inputImage","imageUrl":url}]})
            }
            None => json!({"success":false,"contentItems":[{"type":"inputText",
                "text":"Image unavailable. Use a saved screenshot basename from proofs/."}]}),
        };
        server
            .send(&json!({"id":frame["id"],"result":result}))
            .await?;
        return Ok(false);
    }
    let args = serde_json::from_value::<Arguments>(frame["params"]["arguments"].clone());
    let inspection = match args {
        Ok(args) if (1..=256).contains(&args.command.len()) => {
            let argv: Vec<&str> = args.command.iter().map(String::as_str).collect();
            inspect(cwd, &argv, repair)
                .await
                .context("Review inspection failed or timed out")
                .inspect(|i| {
                    progress.tool_output(Direction::Command, &args.command.join(" "), &i.text);
                })?
        }
        _ => Inspection {
            success: false,
            text: "Pass a nonempty command array of up to 256 strings.".to_owned(),
            patch_read: false,
        },
    };
    server
        .send(&json!({"id":frame["id"],"result":{
            "success":inspection.success,"contentItems":[{"type":"inputText","text":inspection.text}]
        }}))
        .await?;
    Ok(inspection.patch_read)
}

// Only the host populates the flat proofs directory from this round's
// database snapshots. Pin it, never follow links, and bound the read even
// if the file changes between the metadata check and the last read.
async fn proof_image(cwd: &Path, name: &str) -> Option<String> {
    if Path::new(name).file_name()?.to_str()? != name {
        return None;
    }
    let dir = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(cwd.join("proofs"))
        .await
        .ok()?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}/{name}", dir.as_raw_fd()))
        .await
        .ok()?;
    let meta = file.metadata().await.ok()?;
    let limit = drive::MAX_MEDIA as u64;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).await.ok()?;
    let (kind, mime) = outputs::proof_format(name, &bytes)?;
    if kind != "image" || bytes.len() as u64 != meta.len() {
        return None;
    }
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

struct Inspection {
    success: bool,
    text: String,
    patch_read: bool,
}

// A receipt confirms an observed read, never coverage. Usually only
// changes.patch counts. With an empty diff REV must instead inspect existing
// code. Watch only real directories in the private copy, never symlinks.
fn watch_patch(cwd: &Path) -> Option<OwnedFd> {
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
        add(&patch, libc::IN_ONESHOT)?;
    } else {
        let mut dirs = vec![cwd.join("candidate")];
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
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    dirs.push(entry.path())
                }
            }
        }
    }
    Some(fd)
}

fn accessed(fd: OwnedFd) -> bool {
    use std::io::Read;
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

async fn execute(cwd: &Path, argv: &[&str]) -> Result<Inspection> {
    inspect(cwd, argv, false).await
}

async fn inspect(cwd: &Path, argv: &[&str], repair: bool) -> Result<Inspection> {
    let mut cmd = process::command(Path::new("/usr/bin/bwrap"), cwd);
    process::inspection_limits(&mut cmd);
    cmd.args([
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--clearenv",
        "--setenv",
        "PATH",
        "/usr/bin:/bin",
    ]);
    // Do not mount /proc, /tmp, /etc, /home, the provider profile, a job
    // mailbox, or any of the host's runtime sockets.
    for path in [
        "/bin",
        "/lib",
        "/lib64",
        "/usr/bin",
        "/usr/lib",
        "/usr/lib64",
    ] {
        cmd.args(["--ro-bind-try", path, path]);
    }
    cmd.args(["--dev-bind", "/dev/null", "/dev/null", "--ro-bind"])
        .arg(cwd)
        .arg("/workspace");
    if repair {
        cmd.args(["--ro-bind", "/dev/null", "/workspace/.git"]);
    }
    cmd.args(["--chdir", "/workspace", "--remount-ro", "/", "--"])
        .args(argv);
    let watch = if repair {
        None
    } else {
        let root = cwd.to_path_buf();
        tokio::task::spawn_blocking(move || watch_patch(&root)).await?
    };
    let (status, out, _) = timeout(
        Duration::from_secs(10),
        process::execute(&mut cmd, &[], |pipe| process::capture(pipe, 64 * 1024)),
    )
    .await??;
    // The launcher can report host paths on stderr. Return stdout only.
    let text = out.display();
    Ok(Inspection {
        success: status.success(),
        patch_read: status.success() && !text.trim().is_empty() && watch.is_some_and(accessed),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_regular_proof_images_in_this_copy_can_be_opened() {
        use std::{fs, os::unix::fs::symlink};

        let scratch = process::scratch().unwrap();
        let cwd = scratch.path();
        let proofs = cwd.join("proofs");
        fs::create_dir(&proofs).unwrap();
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        let bytes = STANDARD.decode(png).unwrap();
        fs::write(proofs.join("shot.png"), &bytes).unwrap();
        assert_eq!(
            proof_image(cwd, "shot.png").await.unwrap(),
            format!("data:image/png;base64,{png}")
        );
        let outside = cwd.join("outside.png");
        fs::write(&outside, &bytes).unwrap();
        symlink(&outside, proofs.join("link.png")).unwrap();
        fs::hard_link(&outside, proofs.join("copy.png")).unwrap();
        fs::write(proofs.join("fake.png"), "wrong format").unwrap();
        fs::write(proofs.join("clip.webm"), b"\x1a\x45\xdf\xa3").unwrap();
        fs::File::create(proofs.join("large.png"))
            .unwrap()
            .set_len(drive::MAX_MEDIA as u64 + 1)
            .unwrap();
        for name in [
            "../outside.png",
            outside.to_str().unwrap(),
            "link.png",
            "copy.png",
            "fake.png",
            "clip.webm",
            "large.png",
        ] {
            assert!(proof_image(cwd, name).await.is_none());
        }
        fs::rename(&proofs, cwd.join("old")).unwrap();
        symlink(cwd.join("old"), &proofs).unwrap();
        assert!(proof_image(cwd, "shot.png").await.is_none());
    }

    #[test]
    fn rejects_missing_or_inherited_permissions_before_dispatch() {
        let session = json!({
            "thread":{"ephemeral":true,"environments":[]},
            "runtimeWorkspaceRoots":[], "instructionSources":[],
            "activePermissionProfile":{"id":"current"}
        });
        confirm(&session, "current", None).unwrap();
        assert!(confirm(&session, "previous", None).is_err());
        for (path, unexpected) in [
            ("/thread/environments", json!([{"environmentId":"local"}])),
            ("/runtimeWorkspaceRoots", json!(["/"])),
            (
                "/activePermissionProfile",
                json!({"id":"current","extends":":workspace"}),
            ),
            ("/instructionSources", json!(["AGENTS.md"])),
        ] {
            let mut altered = session.clone();
            *altered.pointer_mut(path).unwrap() = unexpected;
            assert!(confirm(&altered, "current", None).is_err());
        }
    }

    #[tokio::test]
    async fn review_probe_accepts_empty_patch_and_limits_large_reads() {
        let scratch = process::scratch().unwrap();
        let root = scratch.path();
        std::fs::create_dir(root.join("candidate")).unwrap();
        let patch = root.join("changes.patch");
        std::fs::write(&patch, "").unwrap();
        probe(root).await.unwrap();
        std::fs::create_dir(root.join("candidate/src")).unwrap();
        std::fs::write(root.join("candidate/src/math.py"), "a+b").unwrap();
        assert!(
            !execute(root, &["ls", "candidate/src"])
                .await
                .unwrap()
                .patch_read
        );
        assert!(
            execute(root, &["cat", "candidate/src/math.py"])
                .await
                .unwrap()
                .patch_read
        );
        std::fs::write(patch, "+line\n".repeat(12_000)).unwrap();
        assert!(
            !execute(root, &["cat", "candidate/src/math.py"])
                .await
                .unwrap()
                .patch_read
        );
        let large = execute(root, &["cat", "changes.patch"]).await.unwrap();
        assert!(
            large.patch_read
                && large.text.starts_with("+line\n")
                && large.text.ends_with("[output truncated]")
        );

        let part = execute(root, &["sed", "-n", "11400,11401p", "changes.patch"])
            .await
            .unwrap();
        assert!(part.patch_read && part.text == "+line\n+line\n");
        for command in [
            "echo cat changes.patch",
            "ls changes.patch",
            "cat missing.patch",
            "cat changes.patch >/dev/null",
            "head -1 changes.patch && exit 1",
        ] {
            let other = execute(root, &["sh", "-c", command]).await.unwrap();
            assert!(!other.patch_read, "{command}");
        }
    }
}
