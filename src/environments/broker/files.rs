use super::*;
use crate::runner::{boxes::hypervisor::Outcome, process};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    ffi::CString,
    fs::File,
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd},
    path::{Component, Path},
};

const LIMIT: usize = 32 * 1024 * 1024;
const PATH_LIMIT: usize = 4096;

fn open_project(root: &str, path: &str, push: bool) -> Result<File> {
    ensure!(
        !path.is_empty()
            && Path::new(path)
                .components()
                .all(|part| { matches!(part, Component::Normal(name) if name != ".git") }),
        "Use a regular path in the project working copy."
    );
    let root = File::open(root).context("The project working copy is unavailable.")?;
    let path = CString::new(path)?;
    // Pin resolution below the already opened checkout; do not follow a link
    // or a mount put there by a guest or another process.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (libc::O_CLOEXEC
        | libc::O_NONBLOCK
        | if push {
            libc::O_RDONLY
        } else {
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL
        }) as u64;
    how.mode = if push { 0 } else { 0o600 };
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
    // SAFETY: openat2 receives the pinned directory and valid buffers.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root.as_raw_fd(),
            path.as_ptr(),
            &how,
            size_of::<libc::open_how>(),
        )
    };
    ensure!(
        fd >= 0,
        "Could not open that project file. For pull, use a new file in an existing folder."
    );
    // SAFETY: a successful openat2 returned a new descriptor.
    let file = unsafe { File::from_raw_fd(fd as i32) };
    ensure!(file.metadata()?.is_file(), "Choose a regular file.");
    Ok(file)
}

pub(super) async fn call(
    grant: &Grant,
    state: &Mutex<State>,
    alive: watch::Receiver<()>,
    args: BoxArgs,
) -> Reply {
    let capture = args.action == "capture";
    let paths = match (args.local_path, args.remote_path) {
        (Some(local), Some(remote))
            if !capture && !remote.is_empty() && !remote.contains('\0') && remote.len() <= PATH_LIMIT =>
        {
            Some((local, remote, args.action == "push"))
        }
        (None, None) if capture => None,
        _ => return no("Give local_path and remote_path to push or pull a file."),
    };
    let Ok(all) = grant.machines().await else {
        return no(UNAVAILABLE);
    };
    let target = match args.machine {
        Some(name) => all
            .into_iter()
            .find(|m| (!capture || m.test_box) && m.name.eq_ignore_ascii_case(name.trim())),
        None => {
            let Ok(id) = grant.caller().selected_recent(None).await else {
                return no("Name a box.");
            };
            all.into_iter().find(|m| m.test_box && m.machine.id == id)
        }
    };
    let Some(target) = target else {
        return no("Name a box from the pool.");
    };
    let target = match grant.checkout(target, state, alive.clone()).await {
        Ok(super::Checkout::Ready(target)) => target,
        Ok(super::Checkout::Waiting(reply)) => return yes(crate::vault::scrub::scrub_owned(reply.to_string())),
        Err(why) => return no(why),
    };
    let grant = grant.clone();
    tokio::spawn(async move {
        let _use = if target.test_box { Some(boxes::lease::using(target.machine.id).await) } else { None };
        if capture {
            if !grant.still(&target).await {
                return no(ENDED);
            }
            return picture(&grant, &target, alive).await;
        }
        let Some((local, remote, push)) = paths else { return no(BOX_FIELDS); };
        let row: sqlx::Result<Option<String>> = sqlx::query_scalar(
            "SELECT CASE WHEN $3 AND r.worktree='' THEN p.path ELSE r.worktree END
             FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
             WHERE r.id=$1 AND c.project_id=$2",
        ).bind(grant.run).bind(grant.project).bind(push).fetch_optional(&grant.app.db).await;
        let Ok(Some(root)) = row else { return no("Open a project chat to copy a project file."); };
        let Ok(id) = grant.record(&target.name, target.machine.id, if push { "Copy project file to box" } else { "Copy box file to project" }).await else {
            return no(UNAVAILABLE);
        };
        let result = tokio::select! {
            result = copy(&grant, &target, &root, &local, &remote, push) => result,
            () = gone(alive) => Err(anyhow::anyhow!(ENDED)),
        };
        match result {
            Ok((bytes, redacted)) => {
                finish(&grant.app, id, "exited", Some(0)).await;
                let destination = if !push && root.is_empty() { " into Test files" } else { "" };
                let notice = if redacted { " Secrets were redacted." } else { "" };
                yes(format!("Copied {bytes} bytes{destination}.{notice}"))
            }
            Err(error) => {
                finish(&grant.app, id, "refused", None).await;
                no(detect::box_output(&error.to_string()))
            }
        }
    }).await.unwrap_or_else(|_| no(UNAVAILABLE))
}

fn copy_line(platform: &str, remote: &str, push: bool) -> String {
    let remote = STANDARD.encode(remote);
    let body = if push {
        "data=sys.stdin.buffer.read(limit+1)\nif len(data)>limit: sys.exit(1)\np.write_bytes(data)"
    } else {
        "if not p.is_file(): sys.exit(1)\nwith p.open('rb') as f: data=f.read(limit+1)\nif len(data)>limit: sys.exit(1)\nsys.stdout.buffer.write(data)"
    };
    let program = format!(
        "import base64, pathlib, sys\nlimit={LIMIT}\np=pathlib.Path(base64.b64decode('{remote}').decode()).expanduser()\n{body}"
    );
    remote::python_line(platform, &program, &[])
}

async fn copy(
    grant: &Grant,
    target: &Usable,
    root: &str,
    local: &str,
    remote: &str,
    push: bool,
) -> Result<(usize, bool)> {
    let (mut cmd, _, _held, device) = connect(grant, target, String::new()).await
        .map_err(anyhow::Error::msg)?;
    let input = if push {
        let mut bytes = Vec::new();
        open_project(root, local, true)?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= LIMIT,
            "Copy one file of up to 32 MiB at a time."
        );
        bytes
    } else {
        Vec::new()
    };
    cmd.arg(copy_line(&target.machine.platform, remote, push));
    let state = &grant.app.cfg.state;
    let connection = device.granted(state);
    let (code, out, err) = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(90),
            process::execute(&mut cmd, &input, |pipe| process::capture(pipe, LIMIT))) => {
            result.map_err(|_| anyhow::anyhow!("The copy timed out."))??
        },
        () = withdrawn(connection.as_ref(), state) => return Err(anyhow::anyhow!(ENDED)),
        () = async {
            while grant.still(target).await {
                tokio::time::sleep(WATCH).await;
            }
        } => return Err(anyhow::anyhow!(ENDED)),
    };
    if !code.success() || out.truncated {
        let detail = err.display();
        anyhow::bail!("The box could not copy the file ({code}). {}", detail.trim());
    }
    if push {
        return Ok((input.len(), false));
    }
    ensure!(grant.still(target).await, ENDED);
    let (bytes, redacted) = scrub_pulled(out.bytes);
    if root.is_empty() {
        let project = crate::test_files::Project::of(&grant.app, grant.project.context("Open a project chat to pull a file.")?);
        let problem = |error: crate::ApiError| anyhow::Error::msg(error.1);
        let mut incoming = crate::test_files::Incoming::new(&project, bytes.len() as u64).map_err(problem)?;
        incoming.push(&bytes).map_err(problem)?;
        crate::test_files::commit(&project, local, incoming, false, &grant.login, Some("machine")).await.map_err(problem)?;
    } else {
        open_project(root, local, false)?.write_all(&bytes)?;
    }
    Ok((bytes.len(), redacted))
}

fn scrub_pulled(bytes: Vec<u8>) -> (Vec<u8>, bool) {
    let clean = detect::box_bytes(&bytes);
    let redacted = clean != bytes;
    (clean, redacted)
}

async fn picture(grant: &Grant, target: &Usable, alive: watch::Receiver<()>) -> Reply {
    let machine = target.machine.id;
    let Ok(Some(vm)) = boxes::snapshot::Vm::load(&grant.app, machine).await else {
        return no("This box has no linked VM. Use its desktop tool when available.");
    };
    let result = tokio::select! {
        result = vm.capture(&grant.app) => result,
        () = gone(alive) => return no(ENDED),
    };
    match result {
        Outcome::Done(png) if grant.still(target).await => Reply {
            ok: true,
            text: format!("Screen of {}.", target.name),
            images: vec![STANDARD.encode(png)],
        },
        _ => no("The hypervisor could not take a picture of this VM."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_file_copy_lines_fit_cmd() {
        let path = "a".repeat(PATH_LIMIT);
        for (name, push) in [("file push", true), ("file pull", false)] {
            remote::assert_windows_ssh_line(name, &copy_line("windows", &path, push));
        }
    }

    #[test]
    fn pulled_text_is_scrubbed_and_binary_is_unchanged() {
        let value = format!("{}_{}", "ghp", "Ab3".repeat(12));
        assert_eq!(scrub_pulled(format!("example {value}").into_bytes()),
                   (b"example [redacted secret]".to_vec(), true));
        let binary = [b"\xff".as_slice(), value.as_bytes()].concat();
        assert_eq!(scrub_pulled(binary), (b"\xff[redacted secret]".to_vec(), true));
        assert_eq!(scrub_pulled(vec![0xff]), (vec![0xff], false));
    }

    #[test]
    fn pulled_files_scrub_the_whole_private_key_block() {
        let key = detect::tests::pem();
        let text = format!("example\n{key}\nkept\n");
        let inside = "example\n".len() + key.find('\n').unwrap() + 3;
        let mut with_odd_byte = text.into_bytes();
        with_odd_byte.insert(inside, 0xff);
        assert_eq!(scrub_pulled(with_odd_byte),
                   (b"example\n[redacted secret]\n\xff\n\nkept\n".to_vec(), true));
        let patch = format!("+{}\n example last\n", key.replace('\n', "\n+"));
        assert_eq!(scrub_pulled(patch.into_bytes()),
                   (b"+[redacted secret]\n+\n+\n example last\n".to_vec(), true));
    }

    #[test]
    fn file_copy_stays_in_the_project_and_pulls_to_new_paths() {
        let project = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let root = project.path().to_str().unwrap();
        std::os::unix::fs::symlink(other.path(), project.path().join("example-link")).unwrap();
        assert!(open_project(root, "example-link/example.txt", false).is_err());
        assert!(open_project(root, "../example.txt", false).is_err());
        assert!(open_project(root, ".git", false).is_err());
        let mut file = open_project(root, "example.txt", false).unwrap();
        file.write_all(b"example").unwrap();
        assert!(open_project(root, "example.txt", false).is_err());
        let mut contents = String::new();
        open_project(root, "example.txt", true)
            .unwrap()
            .read_to_string(&mut contents)
            .unwrap();
        assert_eq!(contents, "example");
    }
}
