use super::*;
use std::{path::Path, time::Instant};

/// The machine is this one, through a login shell like an SSH server uses.
fn client(shell: &str) -> Command {
    // In a session of its own: ending the client leaves it running.
    let mut cmd = crate::runner::process::command(Path::new("/usr/bin/setsid"), Path::new("/"));
    cmd.args(["--wait", shell, "-c"]);
    cmd
}

async fn go(shell: &str, script: &str) -> (End, String) {
    let log = Log::new().unwrap();
    let end = run(client(shell), "linux", script, &log, std::future::pending())
        .await
        .unwrap();
    (end, log.window(None, 1 << 20).unwrap().text)
}

#[tokio::test]
async fn a_command_keeps_its_words_output_and_exit_code_in_every_login_shell() {
    let script =
        "echo \"it's\" 'a \"b\"' \\\\ $((1+1)) `echo $0`\nprintf 'no newline' >&2\ncat; exit 7";
    let mut shells = 0;
    for shell in ["/bin/sh", "/usr/bin/bash", "/usr/bin/zsh", "/usr/bin/fish"] {
        if !Path::new(shell).exists() {
            continue;
        }
        shells += 1;
        assert_eq!(
            go(shell, script).await,
            (
                End::Exited(7),
                "it's a \"b\" \\ 2 /bin/sh\nno newline".to_owned()
            ),
            "{shell}"
        );
    }
    assert!(shells > 0);
    assert_eq!(go("/bin/sh", "true").await, (End::Exited(0), String::new()));
    // A child left behind holds neither the answer nor the connection.
    assert_eq!(
        go("/bin/sh", "sleep 5 & echo up").await,
        (End::Exited(0), "up\n".to_owned())
    );
}

#[tokio::test]
async fn stop_ends_the_whole_command() {
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("alive");
    let script = format!(
        "echo begun; (while :; do date +%s%N > {}; sleep 0.05; done) & wait",
        mark.display()
    );
    let log = Log::new().unwrap();
    let started = Instant::now();
    let end = run(client("/bin/sh"), "linux", &script, &log, async {
        while !mark.exists() || log.window(None, 100).unwrap().total == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(end, End::Stopped);
    assert!(started.elapsed() < Duration::from_secs(60));
    assert_eq!(log.window(None, 100).unwrap().text, "begun\n");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let last = std::fs::read(&mark).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(std::fs::read(&mark).unwrap(), last, "still running");
}

/// Processes started with this argument, wherever they are now.
fn running(arg: &str) -> usize {
    let needle = format!("\0{arg}\0");
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok())
        .filter(|line| find(line, needle.as_bytes()).is_some())
        .count()
}

#[tokio::test]
async fn nothing_a_command_started_outlives_it() {
    // A plain child, one in a session of its own, one whose parent is gone
    // too, and one that ignores the polite signal.
    let start = |arg: &str| {
        format!(
            "{{ sleep {arg} & setsid sleep {arg} & (setsid sh -c 'sleep {arg} & sleep {arg}' &)
             (trap '' TERM; setsid sleep {arg} &) }} >/dev/null 2>&1
             until [ $(grep -lsz '^{arg}$' /proc/[0-9]*/cmdline | wc -l) = 5 ]; do sleep 0.05; done
             echo up; "
        )
    };
    let unique = || format!("300.{}", uuid::Uuid::new_v4().as_u128());
    let bystander = unique();
    let mut other = crate::runner::process::command(Path::new("/usr/bin/sleep"), Path::new("/"));
    let mut other = other.arg(&bystander).spawn().unwrap();
    for (then, expected) in [
        ("exit 3", End::Exited(3)),
        ("wait", End::Stopped),
        // The machine's side of the connection goes away.
        ("exec >/dev/null 2>&1; kill -KILL $PPID; wait", End::Lost),
    ] {
        let arg = unique();
        let log = Log::new().unwrap();
        let stop = async {
            while expected != End::Stopped || log.window(None, 100).unwrap().total == 0 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let script = start(&arg) + then;
        let end = run(client("/bin/sh"), "linux", &script, &log, stop)
            .await
            .unwrap();
        assert_eq!(end, expected);
        assert_eq!(log.window(None, 100).unwrap().text, "up\n");
        // A command that ended has nothing left by the time it is reported.
        let until = Instant::now() + Duration::from_secs(60);
        while expected != End::Exited(3) && running(&arg) > 0 && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(running(&arg), 0, "{expected:?}");
    }
    assert_eq!(running(&bystander), 1);
    other.kill().await.unwrap();
}

#[tokio::test]
async fn a_command_given_in_place_keeps_its_outputs_apart_and_ends_with_its_input() {
    let arg = format!("300.{}", uuid::Uuid::new_v4().as_u128());
    let start = format!("{{ sleep {arg} & setsid sleep {arg} & }} >/dev/null 2>&1; echo \"it's\"");
    let spawn = |then: &str| {
        client("/bin/sh")
            .arg(tied(&format!("{start}{then}")))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let mut child = spawn("; echo no >&2; exit 5");
    let _open = child.stdin.take();
    let out = child.wait_with_output().await.unwrap();
    assert_eq!(out.status.code(), Some(5));
    assert_eq!((&*out.stdout, &*out.stderr), (&b"it's\n"[..], &b"no\n"[..]));
    assert_eq!(running(&arg), 0);

    let mut child = spawn("; wait");
    let mut line = [0; 5];
    let mut out = child.stdout.take().unwrap();
    out.read_exact(&mut line).await.unwrap();
    assert!(running(&arg) > 0);
    drop(child.stdin.take());
    child.wait().await.unwrap();
    assert_eq!(running(&arg), 0);
}

#[tokio::test]
async fn a_machine_that_does_not_answer_never_ran_it() {
    let log = Log::new().unwrap();
    let cmd = crate::runner::process::command(Path::new("/bin/false"), Path::new("/"));
    let end = run(cmd, "linux", "true", &log, std::future::pending())
        .await
        .unwrap();
    assert_eq!(end, End::NotStarted(Fault::Client));
    // Answers, then goes away with the command.
    let mut cmd = client("/bin/sh");
    cmd.arg("echo \"${0##* } start\"; read -r l; echo half");
    let end = run(cmd, "linux", "true", &log, std::future::pending())
        .await
        .unwrap();
    assert_eq!(end, End::Lost);
    assert_eq!(log.window(None, 100).unwrap().text, "half\n");
}

fn reader(log: &Log) -> Reader<'_> {
    Reader {
        log,
        mark: "SF-1".into(),
        held: Vec::new(),
        started: false,
        code: None,
    }
}

#[test]
fn the_markers_are_found_wherever_the_stream_is_cut() {
    let stream = b"motd\nSF-1 start\nout\nSF-2 nearly\n\nSF-1 42\nlate";
    for cut in 0..stream.len() {
        let log = Log::new().unwrap();
        let mut r = reader(&log);
        r.push(&stream[..cut]);
        r.push(&stream[cut..]);
        r.finish();
        log.finish();
        assert_eq!(r.code, Some(42), "{cut}");
        assert_eq!(log.window(None, 100).unwrap().text, "out\nSF-2 nearly\n");
    }
    // A line shows as soon as it is whole, half of one does not.
    let log = Log::new().unwrap();
    let mut r = reader(&log);
    r.push(b"SF-1 start\nup\n");
    assert_eq!(log.window(None, 100).unwrap().text, "up");
    r.push(b"ha");
    assert_eq!(log.window(None, 100).unwrap().text, "up\n");
    // The connection ends mid-way: what arrived is kept, no code is made up.
    let log = Log::new().unwrap();
    let mut r = reader(&log);
    r.push(b"SF-1 start\nhalf\nSF-1");
    r.finish();
    log.finish();
    assert_eq!(r.code, None);
    assert_eq!(log.window(None, 100).unwrap().text, "half\nSF-1");
}

#[test]
fn a_log_reads_in_whole_pieces_and_holds_back_an_unfinished_line() {
    let log = Log::new().unwrap();
    log.push("one\ntwé\nhal".as_bytes());
    let w = log.window(None, 100).unwrap();
    assert_eq!(
        (w.text.as_str(), w.from, w.to, w.total),
        ("one\ntwé\n", 0, 9, 9)
    );
    log.finish();
    // é is two bytes: the first piece leaves it whole for the next.
    let w = log.window(Some(0), 7).unwrap();
    assert_eq!((w.text.as_str(), w.to), ("one\ntw", 6));
    let w = log.window(Some(w.to), 100).unwrap();
    assert_eq!((w.text.as_str(), w.to, w.total), ("é\nhal", 12, 12));
    assert_eq!(log.window(Some(99), 5).unwrap().text, "");
}
