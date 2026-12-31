use super::*;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    process::Command,
};

// Exercise the actual CLI contract, including capability detection, stdin,
// mode selection, JSONL progress, early exit and process-group cancellation.
const FAKE: &str = include_str!("../../tests/fixture-codex");

struct Fixture(tempfile::TempDir);

fn git(path: &Path, args: &[&str]) {
    let result = Command::new("/usr/bin/git")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(path)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

/// One file with a name that is not UTF-8 does not hide the lockfiles.
#[tokio::test]
async fn lockfiles_are_read_beside_any_file_name() {
    use std::os::unix::ffi::OsStrExt;
    let f = Fixture::new();
    let repo = f.0.path().join("test repo");
    fs::create_dir(repo.join("web")).unwrap();
    fs::write(repo.join("web/package-lock.json"), "{}").unwrap();
    fs::write(repo.join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt")), "").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "names"]);
    assert_eq!(
        lockfiles(&repo, "HEAD^{tree}").await.unwrap(),
        [("web/package-lock.json".to_owned(), "{}".to_owned())]
    );
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("test repo");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        fs::write(repo.join("app.txt"), "initial\n").unwrap();
        fs::write(repo.join(".gitignore"), "ignored\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "base"]);
        fs::write(repo.join("app.txt"), "dirty\n").unwrap();
        fs::create_dir_all(dir.path().join("home/.codex")).unwrap();
        fs::create_dir(dir.path().join("home/.claude")).unwrap();
        let cli = dir.path().join("mock codex");
        fs::write(&cli, FAKE).unwrap();
        fs::set_permissions(cli, fs::Permissions::from_mode(0o700)).unwrap();
        Self(dir)
    }

    fn job(&self, kind: &str, task: &str, script: Option<&str>) -> Job {
        Job {
            closing: false,
            bot_pr: false,
            mixed: None,
            inbox: None,
            background: None,
            profile: Some(self.0.path().join("home")),
            repo: self.0.path().join("test repo"),
            worktree: self.0.path().join("worktrees/chat"),
            provider: "codex".into(),
            session: None,
            codex: self.0.path().join("mock codex"),
            claude: self.0.path().join("mock claude"),
            opencode: None,
            kind: kind.into(),
            prompt: task.into(),
            named_checks: None,
            verify: script.map(String::from),
            remote: None,
            packs: vec![],
            research: None,
            lead_research: None,
            records: None,
            machines: None,
            verifying: false,
            browser: None,
            questions: None,
            commands: Default::default(),
            scope: Vec::new(),
            full: None,
            pictures: Vec::new(),
            rules: None,
            author: None,
            model: Some("sample".into()),
            effort: Some("high".into()),
            timeout: Some(Duration::from_secs(10)),
            test_files: None,
        }
    }
}

async fn perform(job: Job) -> Result<Outcome> {
    let (progress, mut events) = mpsc::channel(16);
    let (_keep, cancel) = watch::channel(false);
    let (result, ()) = tokio::join!(
        run(&job, Phase::Direct, progress, Default::default(), cancel),
        async {
            while let Some(event) = events.recv().await {
                match event {
                    Activity::Stage(message) | Activity::Message(message) => {
                        assert!(!message.contains("private tool arguments"));
                    }
                    Activity::Check(ack) => {
                        let _ = ack.send(());
                    }
                    Activity::Quiet { .. } | Activity::Moving => {}
                }
            }
        }
    );
    result
}

#[tokio::test]
async fn ask_reads_source_then_conversation_without_verifying() {
    let f = Fixture::new();
    let ask = f.job("ask", "ask", Some("exit 1"));
    validate_repo(&ask.repo).await.unwrap();
    let path = ask.worktree.clone();
    let result = perform(ask).await.unwrap();
    assert_eq!(result.answer, "dirty");
    assert!(result.success && result.verification.is_empty() && !path.exists());
    let result = perform(f.job("build", "edit", None)).await.unwrap();
    assert!(result.success && !result.verified);
    let result = perform(f.job("ask", "ask", None)).await.unwrap();
    assert_eq!(result.answer, "changed");
}

// Exercise the installed app-server against a scripted Responses endpoint.
// The wrapper creates the endpoint after entering a loopback-only namespace.
#[tokio::test]
#[ignore = "requires installed Codex, unshare and iproute2"]
async fn native_bot_repair_boundaries() {
    bot_repair(false).await;
}

// Current catalog models call the host shell and apply_patch through exec.
#[tokio::test]
#[ignore = "requires installed Codex, unshare and iproute2"]
async fn native_bot_repair_in_code_mode() {
    bot_repair(true).await;
}

async fn bot_repair(code_mode: bool) {
    let f = Fixture::new();
    let mut job = f.job("build", "Repair the sample by editing app.txt.", None);
    fs::write(job.repo.join("package.json"), "{}").unwrap();
    git(&job.repo, &["add", "package.json"]);
    git(&job.repo, &["commit", "-qm", "add npm"]);
    let home = f.0.path().join("operator");
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::write(home.join("native-bot-repair"), "").unwrap();
    if code_mode {
        fs::write(home.join("native-code-mode"), "gpt-5.5").unwrap();
    }
    symlink(
        std::env::current_dir().unwrap().join("tests"),
        home.join("tests"),
    )
    .unwrap();
    fs::write(&job.codex, r#"#!/bin/sh
set -eu
cli=$(command -v codex)
exec unshare --user --map-root-user --net -- python3 -I -B "$HOME/tests/native_steering.py" codex "$cli" "$HOME" "$@"
"#).unwrap();
    job.bot_pr = true;
    job.model = Some("gpt-5.5".into());
    job.profile = Some(home);
    job.timeout = Some(Duration::from_secs(30));
    let (progress, _receiver) = mpsc::channel(16);
    let (_keep, cancel) = watch::channel(false);
    let out = run(&job, Phase::Develop, progress, Default::default(), cancel)
        .await
        .unwrap();
    assert!(out.diff.contains("+repaired"));
    assert_eq!(
        fs::read_to_string(job.repo.join("app.txt")).unwrap(),
        "dirty\n"
    );
    assert_eq!(
        fs::read_to_string(job.worktree.join("app.txt")).unwrap(),
        "repaired\n"
    );
}

#[tokio::test]
async fn patch_survives_commits_and_preserves_source() {
    let f = Fixture::new();
    let first = f.job("build", "edit", None);
    let path = first.worktree.clone();
    let repo = first.repo.clone();
    let out = perform(first).await.unwrap();
    assert!(!out.diff.contains("ignored") && !out.diff.contains(".subfloor-outputs"));
    assert!(out.diff.contains("+created") && out.diff.contains("-initial"));
    git(&path, &["add", "new file"]);
    git(&path, &["commit", "-qm", "helper"]);
    let out = perform(f.job("sprint", "more", None)).await.unwrap();
    assert!(out.diff.contains("+extended") && out.diff.contains("+created"));
    assert_eq!(fs::read_to_string(repo.join("app.txt")).unwrap(), "dirty\n");
    assert!(!repo.join("new file").exists());
    fs::write(f.0.path().join("result.patch"), &out.diff).unwrap();
    git(&repo, &["apply", "--cached", "--check", "../result.patch"]);
    git(&path, &["switch", "-qc", "manual"]);
    let err = perform(f.job("build", "edit", None)).await.unwrap_err();
    assert!(err.to_string().contains("branch"));
}

#[tokio::test]
async fn saved_check_is_private_and_bound_to_the_tree() {
    let f = Fixture::new();
    let script = format!(
        r#"
        set -eu
        test "$PWD" = /workspace
        test "$HOME" = /home/subfloor
        test -d "$HOME"
        test "$(cut -d: -f1 /etc/passwd)" = subfloor
        test "$(cut -d: -f6 /etc/passwd)" = "$HOME"
        test -z "${{DATABASE_URL+x}}${{SF_STATE+x}}${{CODEX_HOME+x}}"
        test ! -e "{}/test repo/app.txt"
        test "$(cat app.txt)" = changed
        test ! -e ignored
        test ! -e .subfloor-outputs
        mkdir .subfloor-outputs
        echo fresh >.subfloor-outputs/proof.txt
        echo generated >ignored
        echo exercised
    "#,
        f.0.path().display()
    );
    let result = perform(f.job("sprint", "edit", Some(&script)))
        .await
        .unwrap();
    assert!(result.verified && result.success, "{}", result.verification);
    assert!(result.verification.contains("exercised"));
    let job = f.job("build", "more", Some("echo stale > app.txt"));
    let path = job.worktree.clone();
    assert_eq!(
        fs::read_to_string(path.join("ignored")).unwrap(),
        "ignored\n"
    );
    assert_eq!(
        fs::read_to_string(path.join(".subfloor-outputs/proof.txt")).unwrap(),
        "proof\n"
    );
    let result = perform(job).await.unwrap();
    assert!(result.blocked && !result.success && !result.verified);
    assert!(result.diff.contains("+extended") && !result.diff.contains("+stale"));
    assert_eq!(
        fs::read_to_string(path.join("app.txt")).unwrap(),
        "extended\n"
    );
    assert!(result.verification.contains("changed project files"));
    let result = perform(f.job("build", "more", Some("echo failed >&2; false; echo stale")))
        .await
        .unwrap();
    assert!(
        !result.blocked && !result.success && !result.verified && result.diff.contains("+extended")
    );
    assert!(result.verification.contains("failed"));
    assert!(!result.verification.contains("stale"));
}

#[tokio::test]
async fn cancellation_stops_child_group_and_timeout_is_bounded() {
    let f = Fixture::new();
    let job = f.job("build", "wait", None);
    let path = job.worktree.clone();
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(async move {
        run(
            &job,
            Phase::Direct,
            mpsc::channel(1).0,
            Default::default(),
            cancel,
        )
        .await
    });
    timeout(Duration::from_secs(5), async {
        while !path.join("started").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    assert!(
        task.await
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!path.join("orphan").exists());
    let mut job = f.job("build", "wait", None);
    job.timeout = Some(Duration::from_millis(100));
    let err = perform(job).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("ran past the 0 s limit and was stopped")
    );
}

#[tokio::test]
async fn reject_redirected_workspaces() {
    let f = Fixture::new();
    let job = f.job("build", "edit", None);
    fs::create_dir(job.worktree.parent().unwrap()).unwrap();
    symlink(&job.repo, &job.worktree).unwrap();
    assert!(perform(job).await.is_err());
}

#[tokio::test]
async fn resumed_edits_never_recreate_the_worktree() {
    let f = Fixture::new();
    for kind in ["build", "sprint"] {
        let mut job = f.job(kind, "edit", None);
        job.session = Some(Uuid::new_v4());
        let path = job.worktree.clone();
        let err = perform(job).await.unwrap_err();
        assert!(err.to_string().contains("checkout is missing"));
        assert!(!path.exists());
    }
}

#[tokio::test]
async fn hide_provider_errors() {
    let f = Fixture::new();
    let err = perform(f.job("ask", "fail", None))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("login") && !err.contains("secret"));
}

// Claude Code reports API failures in-band, then exits 1. Each allowlisted
// code selects a fixed message. Provider text and stderr never surface.
#[tokio::test]
async fn claude_api_failures_map_to_fixed_messages() {
    let f = Fixture::new();
    let repo = f.0.path().join("test repo");
    fs::write(repo.join(".test-repository"), "Subfloor integration test").unwrap();
    git(&repo, &["add", ".test-repository"]);
    git(&repo, &["commit", "-qm", "marker"]);
    let model = "Claude Code cannot use the model sample.";
    for (fault, expected) in [
        (
            "error=authentication_failed api_error=no_credential",
            claude::SIGNED_OUT,
        ),
        (
            "api_error_status=401 api_error_type=authentication_error",
            claude::SIGNED_OUT,
        ),
        (
            "error=model_not_found api_error_status=404 api_error_type=not_found_error",
            model,
        ),
        (
            "error=rate_limit api_error_status=429 api_error_type=rate_limit_error",
            claude::LIMITED,
        ),
        ("error=billing_error api_error_status=400", claude::BILLING),
        (
            "error=server_error api_error_status=529 api_error_type=overloaded_error",
            claude::OVERLOADED,
        ),
        (
            "api_error_status=403 api_error_type=permission_error",
            claude::DENIED,
        ),
        (
            "error=server_error api_error_status=500 api_error_type=api_error",
            claude::UNAVAILABLE,
        ),
        (
            "error=invalid_request api_error_status=400 api_error_type=invalid_request_error",
            claude::INCOMPLETE,
        ),
        ("error=unknown", claude::INCOMPLETE),
        // The CLI recovered after the error frame. A later, unrelated failure
        // must not be labelled with the stale cause.
        (
            "error=authentication_failed api_error=no_credential recovered",
            claude::INCOMPLETE,
        ),
        (
            "error=rate_limit api_error_status=429 recovered",
            claude::INCOMPLETE,
        ),
    ] {
        let mut job = f.job("ask", &format!("PROVIDER_FAULT {fault}"), None);
        job.provider = "claude".into();
        job.claude = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture-claude");
        let err = perform(job).await.unwrap_err().to_string();
        assert!(err.starts_with(expected), "{fault}: {err}");
        assert!(
            !err.contains("secret") && !err.contains("exited"),
            "{fault}: {err}"
        );
    }
}

#[tokio::test]
async fn sandbox_search_result_does_not_override_successful_turn() {
    let f = Fixture::new();
    let result = perform(f.job("build", "sandbox-search", None))
        .await
        .unwrap();
    assert!(result.success);
    assert_eq!(result.answer, "initial");
}

#[tokio::test]
async fn sandbox_error_overrides_successful_turn() {
    let f = Fixture::new();
    let err = perform(f.job("build", "sandbox", Some("true")))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("socket directory"));
}

#[tokio::test]
async fn oversized_events_do_not_lose_the_final_answer() {
    let f = Fixture::new();
    let result = perform(f.job("ask", "noisy", None)).await.unwrap();
    assert_eq!(result.answer, "dirty");
}

#[tokio::test]
async fn claude_uses_the_same_checkout_and_verification_across_a_provider_switch() {
    let f = Fixture::new();
    let mut ask = f.job("ask", "repeat context", None);
    ask.provider = "claude".into();
    ask.claude = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixture-claude");
    let cli = ask.claude.clone();
    let tree = ask.worktree.clone();
    let repo = ask.repo.clone();
    fs::write(repo.join(".test-repository"), "Subfloor integration test").unwrap();
    fs::write(repo.join("calculator.py"), "def add(a,b): return a - b\n").unwrap();
    git(&repo, &["add", ".test-repository", "calculator.py"]);
    git(&repo, &["commit", "-qm", "calculator"]);
    assert_eq!(perform(ask).await.unwrap().answer, "repeat context");
    assert!(!tree.exists());

    perform(f.job("build", "edit", None)).await.unwrap();
    let mut build = f.job("sprint", "fix", Some("grep -q 'a + b' calculator.py"));
    build.provider = "claude".into();
    build.claude = cli;
    let result = perform(build).await.unwrap();
    assert!(result.verified && result.diff.contains("+created") && result.diff.contains("a + b"));
    assert_eq!(
        perform(f.job("ask", "ask", None)).await.unwrap().answer,
        "changed"
    );
    assert!(
        fs::read_to_string(repo.join("calculator.py"))
            .unwrap()
            .contains("a - b")
    );
}

#[tokio::test]
async fn fails_closed_for_unknown_provider_or_unrestricted_cli() {
    let f = Fixture::new();
    let mut job = f.job("build", "edit", None);
    job.provider = "unknown".into();
    let path = job.worktree.clone();
    assert!(
        perform(job)
            .await
            .unwrap_err()
            .to_string()
            .contains("Unknown provider")
    );
    assert!(!path.exists());
    let mut job = f.job("ask", "ask", None);
    job.provider = "claude".into();
    fs::write(&job.claude, "#!/bin/sh\necho --print\n").unwrap();
    fs::set_permissions(&job.claude, fs::Permissions::from_mode(0o700)).unwrap();
    let err = perform(job).await.unwrap_err();
    assert!(err.to_string().contains("--restricted"));
}

#[tokio::test]
async fn both_providers_resume_exact_ids_and_report_only_native_compaction() {
    let f = Fixture::new();
    for provider in ["codex", "claude"] {
        let job = |prompt: &str, session| {
            let mut j = f.job("ask", prompt, None);
            let tests = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests");
            j.codex = tests.join("fixture-codex");
            j.claude = tests.join("fixture-claude");
            j.provider = provider.to_string();
            j.session = session;
            j
        };
        let first = job("require fresh", None);
        fs::write(
            first.repo.join(".test-repository"),
            "Subfloor integration test",
        )
        .unwrap();
        let fresh = perform(first).await.unwrap();
        assert!(fresh.session.is_some() && !fresh.compacted);
        let resumed = perform(job("require resume native compact", fresh.session))
            .await
            .unwrap();
        assert_eq!(resumed.session, fresh.session);
        assert!(resumed.compacted && !resumed.answer.contains("prior notification"));
        // Both test providers return a different session for this UUID.
        let mismatched = Some(Uuid::from_u128(1));
        let err = perform(job("require resume mismatch session", mismatched))
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("different session"), "{err:#}");
    }
}

// On the runtime's own clock, which stands still while the processes are read:
// a busy computer changes nothing.
#[tokio::test(start_paused = true)]
async fn a_silent_step_is_reported_and_only_a_clock_of_its_own_ends_it() {
    let (channel, mut shown) = mpsc::channel(16);
    let progress = Progress::new(channel, Default::default());
    let every = Duration::from_millis(100);
    let started = process::Started::default();
    tokio::select! {
        _ = progress.silence(every, &started) => unreachable!(),
        _ = progress.expired(None, || Duration::ZERO) => panic!("stopped without a clock"),
        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
    }
    let mut lines = 0;
    while let Ok(activity) = shown.try_recv() {
        match activity {
            Activity::Stage(line) => {
                assert_eq!(line, "Nothing new for 0 s. Still running.");
                lines += 1;
            }
            // Nothing it started works.
            Activity::Quiet { stalled } => assert!(stalled),
            _ => panic!("went on"),
        }
    }
    assert!((1..=9).contains(&lines), "{lines}");
    // Any sign of progress starts the count again.
    tokio::select! {
        _ = progress.silence(Duration::from_millis(500), &started) => unreachable!(),
        _ = async {
            for _ in 0..12 {
                progress.touch();
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        } => {}
    }
    assert!(shown.try_recv().is_err());
    // Waiting for the person is not the step's time.
    let limited = Progress::quiet();
    let limit = Some(Duration::from_millis(100));
    let start = tokio::time::Instant::now();
    limited.expired(limit, || Duration::from_millis(100)).await;
    assert!(start.elapsed() >= Duration::from_millis(190));
    assert_eq!(span(Duration::from_secs(7200)), "2 h");
    assert_eq!(span(Duration::from_secs(40)), "40 s");
    assert_eq!(span(Duration::from_secs(5400)), "90 min");
}

#[tokio::test]
async fn a_dead_process_is_noticed_while_its_output_is_still_held_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = process::command(Path::new("/bin/sh"), dir.path());
    // Something in a session of its own keeps the pipe.
    cmd.args(["-c", r#"setsid sleep 60 & echo '{"type":"last"}'"#]);
    let mut session = process::Interactive::spawn(&mut cmd).unwrap();
    let ended = async {
        assert_eq!(session.recv().await.unwrap()["type"], "last");
        session.recv().await.unwrap_err()
    };
    let error = tokio::time::timeout(Duration::from_secs(20), ended)
        .await
        .unwrap();
    assert!(error.to_string().contains("closed before completing"));
}

// The answer is complete before the harness closes, whatever its exit says.
#[tokio::test]
async fn closing_badly_after_the_answer_is_only_noted() {
    let dir = tempfile::tempdir().unwrap();
    let close = async |script: &str| {
        let mut cmd = process::command(Path::new("/bin/sh"), dir.path());
        cmd.args(["-c", script]);
        process::Interactive::spawn(&mut cmd)
            .unwrap()
            .finish()
            .await
    };
    let (well, failed, hung) = tokio::join!(
        close("cat >/dev/null"),
        close("cat >/dev/null; exit 3"),
        close("exec sleep 60"),
    );
    assert_eq!((well, failed, hung), (true, false, false));
}

#[test]
fn earlier_answers_stand_above_the_last() {
    let done = Outcome {
        earlier: below("First.", "Second."),
        answer: "Third.".into(),
        ..Outcome::default()
    };
    assert_eq!(done.whole().answer, "First.\n\nSecond.\n\nThird.");
    assert_eq!(below("", "Only."), "Only.");
}

// Nothing in it is acted on: not one block or instruction stays, and a
// release's live drive reads only the last verdict.
#[test]
fn an_earlier_answer_keeps_its_words_alone() {
    let ask = test_job("ask", "codex", false);
    let launch = "Agreed.\n```subfloor-launch\n{\"kind\":\"sprint\",\"request\":\"x\"}\n```";
    assert_eq!(ask.words(launch), "Agreed.");
    let verdict = |answer: &str| {
        format!(
            "Used it.\n```live-drive\n{{\"answer\":\"{answer}\",\"fixes\":[],\"flags\":[]}}\n```"
        )
    };
    let both = below(&ask.words(&verdict("go")), &verdict("go"));
    assert!(crate::releases::drive::clear(&both));
    assert!(!crate::releases::drive::clear(&below(
        &verdict("go"),
        &verdict("go")
    )));
}
