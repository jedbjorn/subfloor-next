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
    let end = run(
        client(shell),
        "linux",
        script,
        &log,
        &[],
        std::future::pending(),
    )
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
    let end = run(client("/bin/sh"), "linux", &script, &log, &[], async {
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
        let end = run(client("/bin/sh"), "linux", &script, &log, &[], stop)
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
    let end = run(cmd, "linux", "true", &log, &[], std::future::pending())
        .await
        .unwrap();
    assert_eq!(end, End::NotStarted(Fault::Client));
    // Answers, then goes away with the command.
    let mut cmd = client("/bin/sh");
    cmd.arg("echo \"${0##* } start\"; read -r l; echo half");
    let end = run(cmd, "linux", "true", &log, &[], std::future::pending())
        .await
        .unwrap();
    assert_eq!(end, End::Lost);
    assert_eq!(log.window(None, 100).unwrap().text, "half\n");
}

#[test]
fn windows_launcher_lines_fit_cmd() {
    let mark = "SF-00000000000000000000000000000000";
    assert_windows_ssh_line("commands and probes", &line("windows", mark));
    assert_windows_ssh_line("keep awake", &keep_awake("windows"));
    if let Some(path) = std::env::var_os("SF_WINDOWS_TASK_LINE") {
        std::fs::write(path, line("windows", "MARKER")).unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn windows_retries_unconfirmed_commands_once_and_only_runs_after_go() {
    let fixture = r#"
import base64, pathlib, re, sys

folder = pathlib.Path(sys.argv[1])
mode = sys.argv[2]
script = base64.b64decode(sys.argv[3].split()[-1]).decode('utf-16le')
assert re.search(r"\$q\s*=\s*\$input", script)
mark = re.search(r'SF-[0-9a-f]{32}', script)[0]
print('example banner\n' + mark + ' start\r', flush=True)
wrapper = []
while (line := input()) != mark + ' run end':
    assert 0 < len(line) <= 1000
    wrapper.append(line)
script = base64.b64decode(''.join(wrapper), validate=True).decode('utf-8')
assert '$input' not in script
# Only the EOF watch may use the raw input handle, after the go line.
assert script.index('OpenStandardInput') > script.index('if ((Line) -cne "$m go")')
helper = []
while (line := input()) != mark + ' helper end':
    assert 0 < len(line) <= 1000
    helper.append(line)
support = base64.b64decode(''.join(helper), validate=True).decode('utf-8')
assert '$definition.Principal.RunLevel = 0 # Limited' in support and '-EncodedCommand' not in support
assert 'NamedPipeClientStream]::new' in support and 'command.ps1' not in support
assert input() == mark + ' keys'
name, value = input().split()
assert name == 'SF_TEST_KEY_EXAMPLE'
assert base64.b64decode(value).decode() == 'example clé'
assert input() == mark + ' keys end'
lines = []
while (line := input()) != mark:
    assert 0 < len(line) <= 1000
    lines.append(line)
assert base64.b64decode(''.join(lines), validate=True).decode() == '# example café\n' * 20000 + 'exit 7\n'
first = folder / 'first'
attempt = 'second' if first.exists() else 'first'
(folder / attempt).touch()
if attempt == 'first' or mode == 'timeout':
    # A partial marker must never be treated as permission to run.
    sys.stdout.write(mark + ' read\r')
    sys.stdout.flush()
else:
    print(mark + ' read\r', flush=True)
if sys.stdin.readline() == mark + ' go\n':
    with (folder / 'ran').open('a') as log:
        log.write(attempt + '\n')
    print('example café\r\n\n' + mark + ' 7\r', flush=True)
"#;
    for (mode, expected) in [("retry", End::Exited(7)), ("timeout", End::ReadTimeout)] {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = process::command(Path::new("/usr/bin/python3"), Path::new("/"));
        cmd.args(["-c", fixture, dir.path().to_str().unwrap(), mode]);
        let keys = [(
            "SF_TEST_KEY_EXAMPLE".into(),
            Secret::for_tests("example clé"),
        )];
        let log = Log::with_keys(&keys).unwrap();
        let script = "# example café\n".repeat(20000) + "exit 7\n";
        let call = run_as(
            cmd,
            "windows",
            &script,
            &log,
            &keys,
            std::future::pending(),
            WindowsCommand::default(),
        );
        tokio::pin!(call);
        for path in ["first", "second"]
            .into_iter()
            .take(if mode == "timeout" { 2 } else { 1 })
        {
            tokio::select! {
                result = &mut call => panic!("ended before {path}: {result:?}"),
                () = async {
                    let until = Instant::now() + Duration::from_secs(10);
                    while !dir.path().join(path).exists() {
                        assert!(Instant::now() < until, "{path} did not receive its input");
                        // Keep the paused clock from advancing while the subprocess reads.
                        std::thread::sleep(Duration::from_millis(5));
                        tokio::task::yield_now().await;
                    }
                } => {}
            }
            tokio::time::advance(START).await;
        }
        // Tokio can advance time on its own if the retry has not answered yet.
        let (end, ()) = tokio::join!(&mut call, async {
            if mode == "retry" {
                let until = Instant::now() + Duration::from_secs(10);
                while !dir.path().join("ran").exists() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                    tokio::task::yield_now().await;
                }
            }
        });
        assert_eq!(end.unwrap(), expected);
        assert!(dir.path().join("second").exists());
        let output = log.window(None, 100).unwrap().text;
        if mode == "retry" {
            assert_eq!(
                std::fs::read_to_string(dir.path().join("ran")).unwrap(),
                "second\n"
            );
            assert_eq!(output, "example café\r\n");
        } else {
            assert!(!dir.path().join("ran").exists());
            assert!(output.is_empty());
        }
    }
}

#[tokio::test]
async fn windows_closes_input_after_reporting_the_exit() {
    let fixture = r#"
import base64, pathlib, re, sys

folder = pathlib.Path(sys.argv[1])
script = base64.b64decode(sys.argv[2].split()[-1]).decode('utf-16le')
mark = re.search(r'SF-[0-9a-f]{32}', script)[0]
print(mark + ' start', flush=True)
wrapper = []
while (line := input()) != mark + ' run end':
    wrapper.append(line)
assert '$admin = $true' in base64.b64decode(''.join(wrapper)).decode()
while input() != mark:
    pass
print(mark + ' read', flush=True)
assert input() == mark + ' go'
print('example output\n\n' + mark + ' 7', flush=True)
assert not sys.stdin.read(), 'Unexpected input after the exit marker'
(folder / 'example-done').touch()
"#;
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = process::command(Path::new("/usr/bin/python3"), Path::new("/"));
    cmd.args(["-c", fixture, dir.path().to_str().unwrap()]);
    let log = Log::new().unwrap();
    let call = run(cmd, "windows", "exit 7", &log, &[], std::future::pending());
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), call)
            .await
            .unwrap()
            .unwrap(),
        End::Exited(7)
    );
    assert_eq!(log.window(None, 100).unwrap().text, "example output\n");
    tokio::time::timeout(Duration::from_secs(3), async {
        while !dir.path().join("example-done").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("PowerShell gets EOF and finishes cleanup");
}

fn reader(log: &Log) -> Reader<'_> {
    Reader {
        log,
        mark: "SF-1",
        held: Vec::new(),
        code: None,
        prepared: false,
        permission: false,
        rights: None,
    }
}

#[test]
fn the_exit_marker_is_found_wherever_the_stream_is_cut() {
    let stream = b"out\nSF-2 nearly\n\nSF-1 42\nlate";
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
    r.push(b"up\n");
    assert_eq!(log.window(None, 100).unwrap().text, "up");
    r.push(b"ha");
    assert_eq!(log.window(None, 100).unwrap().text, "up\n");
    // The connection ends mid-way: what arrived is kept, no code is made up.
    let log = Log::new().unwrap();
    let mut r = reader(&log);
    r.push(b"half\nSF-1");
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

#[tokio::test]
async fn a_box_key_is_in_the_command_environment_and_only_that_command() {
    let key = crate::vault::Secret::for_tests("examplepassword1");
    let keys = [("SF_TEST_KEY_EXAMPLE".into(), key)];
    let log = Log::with_keys(&keys).unwrap();
    let script = "test -n \"$SF_TEST_KEY_EXAMPLE\" && printf '%s\\n' \"$SF_TEST_KEY_EXAMPLE\"";
    let end = run(
        client("/bin/sh"),
        "linux",
        script,
        &log,
        &keys,
        std::future::pending(),
    )
    .await
    .unwrap();
    assert_eq!(end, End::Exited(0));
    assert_eq!(log.window(None, 256).unwrap().text, "[redacted secret]\n");
    let log = Log::new().unwrap();
    let end = run(
        client("/bin/sh"),
        "linux",
        "test -z \"$SF_TEST_KEY_EXAMPLE\"",
        &log,
        &[],
        std::future::pending(),
    )
    .await
    .unwrap();
    assert_eq!(end, End::Exited(0));
}

#[test]
fn windows_permission_advice_keeps_real_output_and_exit_status() {
    let translations = STANDARD.encode(br#"["Zugriff verweigert.","Erhoehung erforderlich."]"#);
    for (output, code, permission, admin, expected) in [
        ("Zugriff verweigert.\n", 2, false, 1, "may need"),
        ("example\n", 740, false, 1, "Windows refused"),
        ("example\n", 1314, false, 1, "Windows refused"),
        ("example\n", 5, false, 1, ""),
        (
            "example\n",
            1,
            true,
            0,
            "may need Windows administrator rights. Ask ADM or DevOps",
        ),
        ("Zugriff verweigert.\n", 0, false, 1, ""),
        ("unrelated failure\n", 1, false, 1, ""),
    ] {
        let log = Log::new().unwrap();
        let mut r = reader(&log);
        let permission = if permission {
            "\nSF-1 permission\r\n"
        } else {
            ""
        };
        let stream = format!(
            "{output}{permission}\nSF-1 rights {admin} {translations}\r\n\nSF-1 {code}\r\n"
        );
        for byte in stream.as_bytes() {
            r.push(&[*byte]);
        }
        r.finish();
        assert_eq!(r.code, Some(code));
        log.finish();
        let actual = log.window(None, 1000).unwrap().text;
        if expected.is_empty() {
            assert_eq!(actual, output);
        } else {
            assert!(
                actual.starts_with(output) && actual.contains(expected),
                "{actual:?}"
            );
        }
    }
}
