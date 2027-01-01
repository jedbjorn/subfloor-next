use super::*;
use crate::vault::detect::samples;
use std::{path::Path, process::Command};

const VAULT: &str = "correct-horse-battery";

fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=tester@example.com",
            "-c",
            "core.quotePath=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success() || args[0] == "merge",
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn write(dir: &Path, name: &str, body: impl AsRef<[u8]>) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn commit(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "--allow-empty", "-m", message]);
}

/// The same `git log` the push script prints.
async fn log(dir: &Path, range: &str, checker: &Checker) -> Vec<Finding> {
    let script = include_str!("../../runner/push.sh");
    let format = "--format=%x00%H%x00%an <%ae>%x00%cn <%ce>%x00%B%x00";
    assert!(script.contains(&format.replace("--format=", "--format='")));
    let out = git(
        dir,
        &[
            "log",
            "--reverse",
            "-p",
            "-c",
            "-M",
            "--text",
            "-U3",
            "--no-color",
            "--src-prefix=",
            "--dst-prefix=",
            format,
            range,
        ],
    );
    let mut scan = Scan::new(checker);
    scan.read(out.as_slice()).await.unwrap();
    scan.findings
}

fn places(found: &[Finding]) -> Vec<String> {
    found
        .iter()
        .map(|f| format!("{}:{}", f.place, f.line.unwrap_or(0)))
        .collect()
}

#[tokio::test]
async fn every_part_of_every_commit_is_read_with_its_file_and_line() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let checker = Checker::sample(&[VAULT]);
    git(dir, &["init", "-q", "-b", "main"]);
    write(dir, "old.txt", format!("one\ntwo\nthree {VAULT}\n"));
    write(dir, "plain.txt", "x\n".repeat(30));
    commit(dir, "start");
    git(dir, &["tag", "sent"]);

    // Around a value GitHub already has, only what is added counts.
    write(dir, "old.txt", format!("one\n2\nthree {VAULT}\n"));
    commit(dir, "beside an old value");
    assert!(log(dir, "sent..", &checker).await.is_empty());

    write(dir, "src/a b.txt", format!("\n\nkey = {VAULT}\n"));
    write(
        dir,
        "bin/\"q\".dat",
        [b"\0\x01\n\xff\n".as_slice(), VAULT.as_bytes()].concat(),
    );
    commit(dir, "adds");
    std::fs::remove_file(dir.join("src/a b.txt")).unwrap();
    commit(dir, "takes it out");
    let found = log(dir, "sent..", &checker).await;
    assert_eq!(places(&found), ["bin/\\\"q\\\".dat:3", "src/a b.txt:3"]);
    assert!(
        found
            .iter()
            .all(|f| f.commit.is_some() && f.entry.is_some())
    );

    // Two-byte text, and a key.
    git(dir, &["tag", "-f", "sent"]);
    let wide: Vec<u8> = format!("a\nb {}\n", samples::github())
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    write(dir, "wide.txt", wide);
    commit(dir, "wide");
    let found = log(dir, "sent..", &checker).await;
    assert_eq!(places(&found), ["wide.txt:2"]);
    assert_eq!(found[0].kind.as_deref(), Some("GitHub token"));
    assert!(found[0].digest.is_some());

    // Messages, authors, names, renames and empty files.
    git(dir, &["tag", "-f", "sent"]);
    commit(
        dir,
        &format!("subject\n\nbody\nwith {VAULT}\n\n@@ -1 +1 @@\n+++ b/x"),
    );
    git(dir, &["mv", "plain.txt", &format!("{VAULT}.txt")]);
    commit(dir, "rename");
    write(dir, &format!("empty/{VAULT}"), "");
    commit(dir, "empty");
    let who = format!("{VAULT} <tester@example.com>");
    write(dir, "z", "z");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "--author", &who, "-m", "who"]);
    let found = log(dir, "sent..", &checker).await;
    assert_eq!(
        places(&found),
        [
            "commit message:4",
            "a file name:0",
            "a file name:0",
            "commit author:0"
        ]
    );
    // What a person, an agent or a log gets never holds the value.
    for text in [
        serde_json::to_string(&found).unwrap(),
        receipt(&found),
        refused(&found),
        format!("{found:?}"),
    ] {
        assert!(!text.contains(VAULT) && !text.contains(&samples::github()));
    }
}

#[tokio::test]
async fn a_merge_counts_only_for_what_it_adds_itself() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let checker = Checker::sample(&[VAULT]);
    git(dir, &["init", "-q", "-b", "main"]);
    write(dir, "a", "1\n2\n3\n");
    commit(dir, "start");
    git(dir, &["checkout", "-q", "-b", "side"]);
    write(dir, "a", format!("1\n{VAULT}\n3\n"));
    commit(dir, "on GitHub already");
    git(dir, &["checkout", "-q", "main"]);
    write(dir, "a", "1\nmine\n3\n");
    commit(dir, "mine");
    git(dir, &["merge", "-q", "side"]);
    write(dir, "a", format!("1\n{VAULT}\n3\n"));
    commit(dir, "merge");
    assert!(log(dir, "side..", &checker).await.is_empty());
    git(dir, &["checkout", "-q", "HEAD~1", "."]);
    git(dir, &["reset", "-q", "--hard", "HEAD~1"]);
    git(dir, &["merge", "-q", "side"]);
    write(dir, "a", format!("1\nx{VAULT}x\n3\n"));
    commit(dir, "merge with more");
    assert_eq!(places(&log(dir, "side..", &checker).await), ["a:2"]);
}

#[tokio::test]
async fn long_lines_and_large_files_are_read_whole() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let checker = Checker::sample(&[VAULT]);
    git(dir, &["init", "-q", "-b", "main"]);
    // Across the piece and window cuts, in one line and over many.
    for (name, pad) in [("one", "a b c "), ("many", "a b c\n")] {
        for at in [(1 << 20) - 10, WINDOW - 7, WINDOW + OVERLAP - 5, 9 << 20] {
            let mut body = pad.repeat((at / pad.len()) + 1);
            body.truncate(at - 1);
            let line = 1 + body.matches('\n').count();
            body += &format!(" {VAULT} {}", pad.repeat(2000));
            write(dir, "f", &body);
            git(dir, &["add", "-A"]);
            let patch = String::from_utf8(git(dir, &["diff", "--cached", "--no-color"])).unwrap();
            let found = checker.patch(&patch).await.unwrap();
            assert_eq!(places(&found), [format!("f:{line}")], "{name} at {at}");
        }
    }
}

#[tokio::test]
async fn content_cannot_pass_for_the_end_of_a_file_or_another_commit() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let checker = Checker::sample(&[VAULT]);
    git(dir, &["init", "-q", "-b", "main"]);
    let id = "a".repeat(40);
    write(
        dir,
        "trap",
        format!(
            "x\n\0{id}\0a\0b\0c\0\ndiff --git a b\n+++ /dev/null\n@@ -1 +0,0 @@\n\\ No newline\n{VAULT}\n"
        ),
    );
    commit(dir, "trap");
    assert_eq!(places(&log(dir, "HEAD", &checker).await), ["trap:7"]);
    // Cut short, it is an error and never "nothing found".
    let whole = git(
        dir,
        &["diff", "--text", "4b825dc642cb6eb9a060e54bf8d69288fbee4904"],
    );
    let mut scan = Scan::new(&checker);
    assert!(scan.read(&whole[..whole.len() - 30]).await.is_err());
}

#[test]
fn composed_text_loses_values_and_keeps_the_rest() {
    let checker = Checker::sample(&[VAULT]);
    let key = samples::github();
    let text = format!("Used {key} and {VAULT}. Placeholder sk-your-key-here stays.");
    assert_eq!(
        checker.redact(&text),
        format!("Used {REDACTED} and {REDACTED}. Placeholder sk-your-key-here stays.")
    );
    assert!(
        checker
            .text("pull request body", &checker.redact(&text))
            .is_empty()
    );
    assert_eq!(
        checker.text("pull request body", &format!("a\n{key}"))[0].line,
        Some(2)
    );
}

#[test]
fn an_allowed_value_passes_in_its_repository_only_and_a_vault_value_never() {
    let key = samples::github();
    let mut checker = Checker::sample(&[VAULT]);
    checker
        .allowed
        .insert(detect::allow_digest("Example/Calculator", &key));
    checker
        .allowed
        .insert(detect::allow_digest("example/calculator", VAULT));
    assert!(checker.text("x", &key).is_empty());
    assert_eq!(checker.text("x", VAULT).len(), 1);
    checker.repository = "example/other".into();
    assert_eq!(checker.text("x", &key).len(), 1);
    // A key the vault holds is a vault value, whatever was allowed before.
    checker.repository = "example/calculator".into();
    checker.needles = Checker::sample(&[&key]).needles;
    let found = checker.text("x", &key);
    assert!(found[0].entry.is_some() && found[0].digest.is_none());
}

#[test]
fn the_receipt_names_place_kind_and_repair() {
    let found = |line, commit: Option<&str>, kind: Option<&str>, name: Option<&str>| Finding {
        place: "src/app.ts".into(),
        line: Some(line),
        commit: commit.map(str::to_owned),
        kind: kind.map(str::to_owned),
        entry: None,
        name: name.map(str::to_owned),
        holder: None,
        digest: None,
        stand_in: None,
    };
    let text = receipt(&[
        found(12, None, Some("Stripe key"), None),
        found(3, Some("0123456789ab"), None, Some("Deploy key")),
    ]);
    assert!(text.contains("- src/app.ts:12: looks like a real Stripe key. For a made-up one write sk_live_example0000\n"));
    assert!(text.contains(
        "- src/app.ts:3 in unsent commit 0123456789ab: the vault value \"Deploy key\"\n"
    ));
    assert!(text.contains("You cannot."));
    let only = receipt(&[found(3, None, None, Some("Deploy key"))]);
    assert!(!only.contains("allow"));
    assert!(!refused(&[found(3, None, None, Some("Deploy key"))]).contains("Deploy key"));
}

/// The check of a public repository, with made-up details.
fn public() -> Checker {
    let mut checker = Checker::sample(&[VAULT]);
    checker.private = Some(Arc::new(private::tests::known()));
    checker
}

#[tokio::test]
async fn details_are_found_in_what_is_added_with_one_stand_in_each() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let checker = public();
    git(dir, &["init", "-q", "-b", "main"]);
    write(dir, "old.md", "see /home/cquill/a\nend\n");
    commit(dir, "start");
    git(dir, &["tag", "sent"]);
    write(dir, "old.md", "see /home/cquill/a\nthe end\n");
    write(dir, "src/a.py", "x = 1\nroot = '/home/cquill/a'\n");
    write(dir, "src/b.py", "h = 'marmot'\nu = 'cquill@marmot'\n");
    commit(dir, "from kestrel.vole-fathom.ts.net");
    let who = "Casey <casey.quill@fernhill.internal>";
    write(dir, "empty-acme", "");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "--author", who, "-m", "who"]);
    let found = log(dir, "sent..", &checker).await;
    let seen: Vec<_> = found
        .iter()
        .map(|f| {
            (
                f.place.as_str(),
                f.line.unwrap_or(0),
                f.kind.as_deref().unwrap(),
                f.stand_in.as_deref().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("commit message", 1, "machine name", "server.example.ts.net"),
            ("src/a.py", 2, "home folder", "/home/example"),
            ("src/b.py", 2, "machine name", "example@server-2.example"),
            ("commit author", 0, "email address", "example@example.com"),
            ("a file name", 0, "private word", "example"),
        ]
    );
    let told = receipt(&found);
    assert!(told.starts_with("GitHub check: not sent, it holds private details.\n"));
    assert!(told.contains("- src/a.py:2 in unsent commit"));
    assert!(told.contains("home folder, use /home/example\n") && told.contains("You cannot."));
    for text in [
        serde_json::to_string(&found).unwrap(),
        told,
        refused(&found),
        format!("{found:?}"),
    ] {
        let text = text.to_lowercase();
        for value in ["cquill", "marmot", "vole", "kestrel", "fernhill", "acme"] {
            assert!(!text.contains(value), "{value}: {text}");
        }
    }
    // A repository GitHub calls private has no such check.
    assert!(
        log(dir, "sent..", &Checker::sample(&[VAULT]))
            .await
            .is_empty()
    );
}

#[test]
fn texts_lose_details_and_secrets_and_keep_what_was_allowed_or_is_there() {
    let checker = public();
    let text = format!("cquill@marmot has {VAULT} in /home/cquill/x");
    assert_eq!(
        checker.redact(&text),
        format!("example@server.example has {REDACTED} in /home/example/x")
    );
    let found = checker.text("x", &text);
    assert_eq!(held(&found), "secrets and private details");
    // Allowed here, for this one value.
    let mut allowed = checker.clone();
    allowed.allowed.insert(found[2].digest.clone().unwrap());
    assert_eq!(
        allowed.redact("/home/cquill/x cquill@marmot"),
        "/home/cquill/x example@server.example"
    );
    // On the page already: nothing is gained by changing it. A secret goes.
    let beside = checker.beside(&format!("my box is cquill@marmot {VAULT}"));
    assert_eq!(
        beside.redact(&text),
        format!("cquill@marmot has {REDACTED} in /home/example/x")
    );
    // The repository as GitHub describes it just before a push.
    let holds = |described| {
        let fitting = checker.fitting(&described).unwrap();
        fitting.redact("/home/cquill/x") == "/home/example/x"
    };
    assert!(holds(json!({"private": false})) && holds(json!({})));
    assert!(!holds(json!({"private": true})));
    let hidden = Checker::sample(&[]);
    assert!(hidden.fitting(&json!({"private": true})).is_some());
    for described in [json!({"private": false}), json!({})] {
        assert!(hidden.fitting(&described).is_none());
    }
}

#[tokio::test]
async fn a_cut_makes_no_detail_of_half_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let checker = public();
    git(dir, &["init", "-q", "-b", "main"]);
    // One long line, with a detail across each place the text is cut.
    for at in [WINDOW - 14, WINDOW - 4, WINDOW + OVERLAP - 9] {
        for (value, found) in [("/home/cquillan", 0), ("100.72.31.99", 1)] {
            let mut body = "a b c ".repeat(at / 6 + 1);
            body.truncate(at - 1);
            body += &format!(" {value} {}", "a b c ".repeat(200_000));
            write(dir, "f", &body);
            git(dir, &["add", "-A"]);
            let patch = String::from_utf8(git(dir, &["diff", "--cached", "--no-color"])).unwrap();
            assert_eq!(
                checker.patch(&patch).await.unwrap().len(),
                found,
                "{value} {at}"
            );
        }
    }
}

#[tokio::test]
async fn the_host_changes_added_lines_of_prose_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let checker = public();
    git(dir, &["init", "-q", "-b", "main"]);
    write(dir, "README.md", "in /home/cquill/a\n\nend\n");
    commit(dir, "start");
    write(
        dir,
        "README.md",
        "in /home/cquill/a\r\n\nRun it on marmot: `ssh cquill@marmot`, é, /home/cquill/b\nend\n",
    );
    write(dir, "run.sh", "cd /home/cquill/a\n");
    write(
        dir,
        "wide.txt",
        [b"\xff /home/cquill/a\n".as_slice()].concat(),
    );
    std::os::unix::fs::symlink("/home/cquill/a", dir.join("link.md")).unwrap();
    git(dir, &["add", "-A"]);
    let patch = |_: ()| {
        String::from_utf8_lossy(&git(dir, &["diff", "--cached", "--no-color"])).into_owned()
    };
    let found = checker.patch(&patch(())).await.unwrap();
    let (ours, left) = prose::split(dir, &checker, found).await;
    assert_eq!(places(&left), ["link.md:1", "run.sh:1", "wide.txt:1"]);
    let replaced = prose::replace(dir, &checker, ours).await.unwrap();
    assert!(replaced.iter().all(|f| f.place == "README.md"));
    let text = std::fs::read_to_string(dir.join("README.md")).unwrap();
    // The first line changed too, by its ending.
    assert_eq!(
        text,
        "in /home/example/a\r\n\nRun it on marmot: `ssh example@server.example`, é, /home/example/b\nend\n"
    );
    assert_eq!(
        std::fs::read(dir.join("run.sh")).unwrap(),
        b"cd /home/cquill/a\n"
    );
    git(dir, &["add", "-A"]);
    let after = checker.patch(&patch(())).await.unwrap();
    assert!(after.iter().all(|f| f.place != "README.md"));
}

#[tokio::test]
async fn a_word_in_a_command_a_link_or_a_licence_is_devs_to_change() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let checker = public();
    git(dir, &["init", "-q", "-b", "main"]);
    let body = "Acme uses it, and Acme's team too.\n\n```sh\nnpm i acme\n```\n\
                See [notes](docs/acme.md).\nRun `acme build` for Acme.\nacme.md, @acme/ui\n\
                Ask casey.quill@fernhill.internal, `cd /home/cquill/x`. (acme)\n";
    write(dir, "docs/a.md", body);
    let mit = "Copyright (c) 2026 Casey <casey.quill@fernhill.internal>\n";
    write(dir, "LICENSE", mit);
    git(dir, &["add", "-A"]);
    let patch = String::from_utf8(git(dir, &["diff", "--cached", "--no-color"])).unwrap();
    let found = checker.patch(&patch).await.unwrap();
    let (ours, left) = prose::split(dir, &checker, found).await;
    assert_eq!(
        places(&left),
        [
            "LICENSE:1",
            "docs/a.md:4",
            "docs/a.md:6",
            "docs/a.md:7",
            "docs/a.md:8"
        ]
    );
    prose::replace(dir, &checker, ours).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("docs/a.md")).unwrap(),
        body.replace("Acme uses", "example uses")
            .replace("Acme's", "example's")
            .replace("casey.quill@fernhill.internal", "example@example.com")
            .replace("/home/cquill", "/home/example")
            .replace("(acme)", "(example)")
    );
    assert_eq!(std::fs::read_to_string(dir.join("LICENSE")).unwrap(), mit);
}

#[test]
fn a_reminder_names_no_value_and_asks_why() {
    let found = public().text("src/a.py", "x = '/home/cquill/a'");
    assert_eq!(
        reminder(&found),
        "GitHub check: not sent, these private details are still there.\n\
         - src/a.py:1: home folder, use /home/example\n\
         Put the stand-ins in. If one has to stay, leave it and say why with sc work keep \"WHY\", in a sentence or two: \
         a person reads that and decides. Never print the detail.\n"
    );
}

/// The detector over a whole repository, for its false positives: every
/// commit and message, as for a public repository. Prints counts by kind,
/// never a value.
/// `SF_SCAN_REPO=/path cargo test scan_a_repository -- --ignored --nocapture`
#[tokio::test]
#[ignore = "reads the repository named by SF_SCAN_REPO"]
async fn scan_a_repository() {
    let dir = std::env::var("SF_SCAN_REPO").unwrap();
    let mut checker = Checker::sample(&[]);
    checker.private = Some(Arc::new(Known::here()));
    let started = std::time::Instant::now();
    let found = log(Path::new(&dir), "HEAD", &checker).await;
    let commits =
        String::from_utf8(git(Path::new(&dir), &["rev-list", "--count", "HEAD"])).unwrap();
    let mut kinds = std::collections::BTreeMap::<_, usize>::new();
    for finding in &found {
        *kinds.entry(finding.kind.clone()).or_default() += 1;
    }
    println!(
        "{} commits in {:?}: {kinds:?}",
        commits.trim(),
        started.elapsed()
    );
    for f in found {
        println!(
            "{}:{:?} {:?} {:?}",
            f.place,
            f.line,
            f.kind,
            f.commit.map(|c| c[..8].to_owned())
        );
    }
}

#[tokio::test]
async fn a_large_windows_file_full_of_details_is_read_in_seconds() {
    let line = "2026-12-24 /home/cquill/app started\r\n";
    let count = (2 << 20) / line.len();
    let patch = format!(
        "diff --git a/x.log b/x.log\nnew file mode 100644\n--- /dev/null\n+++ b/x.log\n@@ -0,0 +1,{count} @@\n{}",
        format!("+{line}").repeat(count)
    );
    let started = private::tests::busy();
    let found = public().patch(&patch).await.unwrap();
    let took = private::tests::busy() - started;
    assert!(found.len() == 1000 && took.as_secs() < 10, "{took:?}");
}
