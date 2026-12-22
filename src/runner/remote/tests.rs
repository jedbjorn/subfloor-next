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
    let end = run(
        client("/bin/sh"),
        "linux",
        &script,
        &log,
        tokio::time::sleep(Duration::from_millis(600)),
    )
    .await
    .unwrap();
    assert_eq!(end, End::Stopped);
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(log.window(None, 100).unwrap().text, "begun\n");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let last = std::fs::read(&mark).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(std::fs::read(&mark).unwrap(), last, "still running");
}

#[tokio::test]
async fn a_machine_that_does_not_answer_never_ran_it() {
    let log = Log::new().unwrap();
    let cmd = crate::runner::process::command(Path::new("/bin/false"), Path::new("/"));
    let end = run(cmd, "linux", "true", &log, std::future::pending())
        .await
        .unwrap();
    assert_eq!(end, End::NotStarted);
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
