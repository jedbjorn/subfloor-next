use super::*;
use serde_json::json;
use std::{fs, process::Command};

const REPO: &str = "example/app";
const URL: &str = "https://api.github.com/repos/example/app";

fn manifest(version: &str, prefix: &str, package: &str) -> [Value; 2] {
    let name = package.rsplit('/').next().unwrap();
    let spec = format!("{prefix}{version}");
    let digest = STANDARD.encode([version.as_bytes()[4]; 64]);
    let root = json!({"name":"app","version":"0.0.1","devDependencies":{package:spec}});
    let mut pkg = root.clone();
    pkg["scripts"] = json!({"test":"node test.js"});
    let lock = json!({
        "name":"app","version":"0.0.1","lockfileVersion":3,"requires":true,
        "packages":{"":root, format!("node_modules/{package}"):{
            "version": version, "dev":true,
            "resolved":format!("https://registry.npmjs.org/{package}/-/{name}-{version}.tgz"),
            "integrity":format!("sha512-{digest}")}}
    });
    [pkg, lock]
}

fn files(input: &[Value; 2]) -> [Vec<u8>; 2] {
    input.each_ref().map(|value| {
        let mut bytes = serde_json::to_vec_pretty(value).unwrap();
        bytes.push(b'\n');
        bytes
    })
}

fn valid(old: &[Vec<u8>; 2], new: &[Vec<u8>; 2]) -> bool {
    npm::validate(
        old.each_ref().map(Vec::as_slice),
        new.each_ref().map(Vec::as_slice),
    )
    .is_some()
}

#[test]
fn one_stable_leaf_and_no_other_edits() {
    for name in ["foo", "@scope/foo-bar"] {
        for prefix in ["", "^", "~"] {
            let old = files(&manifest("1.2.3", prefix, name));
            let new = files(&manifest("1.2.4", prefix, name));
            assert!(valid(&old, &new));
            assert!(!valid(&new, &old));
        }
    }
    let old = files(&manifest("1.2.3", "^", "foo"));
    let new = manifest("1.2.4", "^", "foo");
    for (i, path, value) in [
        (0, "/scripts/test", json!("PRIVATE")),
        (0, "/devDependencies/foo", json!("github:foo/bar")),
        (0, "/devDependencies/foo", json!("^1.2.4 || 2")),
        (0, "/devDependencies/foo", json!("~1.2.4")),
        (1, "/packages//devDependencies/foo", json!("^1.2.3")),
        (1, "/lockfileVersion", json!(2)),
        (1, "/packages/node_modules~1foo/version", json!("1.2.3")),
        (
            1,
            "/packages/node_modules~1foo/resolved",
            json!("https://registry.npmjs.org.evil.test/foo/-/foo-1.2.4.tgz"),
        ),
        (
            1,
            "/packages/node_modules~1foo/integrity",
            json!("sha512-AAAA"),
        ),
    ] {
        let mut bad = new.clone();
        *bad[i].pointer_mut(path).unwrap() = value;
        assert!(!valid(&old, &files(&bad)), "{path}");
    }
    for (path, field) in [
        ("", "workspaces"),
        ("/packages/node_modules~1foo", "link"),
        ("/packages/node_modules~1foo", "hasInstallScript"),
        ("/packages/node_modules~1foo", "dependencies"),
    ] {
        let mut before = manifest("1.2.3", "^", "foo");
        let mut after = new.clone();
        for pair in [&mut before, &mut after] {
            pair[usize::from(!path.is_empty())]
                .pointer_mut(path)
                .unwrap()[field] = json!(true);
        }
        assert!(!valid(&files(&before), &files(&after)), "{field}");
    }
    let mut extra = new.clone();
    extra[1]["packages"]["node_modules/transitive"] = json!({"version":"2.0.0"});
    assert!(!valid(&old, &files(&extra)));
    let mut malformed = files(&new);
    for input in [
        br#"{"scripts":{"test":"PRIVATE","\u0074est":"node test.js"}}"#.to_vec(),
        vec![b'['; 100],
        vec![0xff; 100],
        vec![b' '; npm::MANIFEST + 1],
    ] {
        malformed[0] = input;
        assert!(!valid(&old, &malformed));
    }
    let mut oversized = files(&new);
    oversized[1].resize(npm::LOCK + 1, b' ');
    assert!(!valid(&old, &oversized));
}

fn locked(spec: &str, version: &str) -> [Vec<u8>; 2] {
    let mut baseline = manifest(version, "", "foo");
    baseline[0]["devDependencies"]["foo"] = json!(spec);
    baseline[1]["packages"][""]["devDependencies"]["foo"] = json!(spec);
    files(&baseline)
}

#[test]
fn refresh_and_range_upgrade_compare_actual_locked_versions() {
    for (spec, old, new, pass) in [
        ("~1.2.3", "1.2.4", "1.2.5", true),
        ("~1.2.3", "1.2.4", "1.3.0", false),
        ("^1.2.3", "1.2.4", "1.8.0", true),
        ("^1.2.3", "1.2.2", "1.3.0", false),
        ("^1.2.3", "1.2.4", "2.0.0", false),
        ("^0.2.5", "0.2.5", "0.2.6", true),
        ("^0.2.5", "0.2.5", "0.3.0", false),
        ("^0.0.4", "0.0.4", "0.0.5", false),
        ("1.2.3", "1.2.3", "1.2.4", false),
        ("^1.2.3", "1.2.3", "1.2.4-beta.1", false),
        ("^1.2.3 || 2", "1.2.3", "1.2.4", false),
    ] {
        let before = locked(spec, old);
        let after = locked(spec, new);
        assert_eq!(valid(&before, &after), pass, "{spec} {old} {new}");
    }
    let old = locked("^1.2.3", "1.2.4");
    let new = locked("^2.0.0", "2.0.1");
    let change = npm::validate(
        old.each_ref().map(Vec::as_slice),
        new.each_ref().map(Vec::as_slice),
    )
    .unwrap();
    assert_eq!(change.from, "1.2.4");
    assert_eq!(change.to, "2.0.1");
    assert!(!valid(&old, &locked("^1.2.5", "1.2.4")));
    assert!(!valid(&old, &locked("^1.2.2", "1.2.6")));
}

fn pr() -> Value {
    let repo = json!({"id":4,"full_name":REPO});
    json!({
        "number":7, "id":123, "url":format!("{URL}/pulls/7"),"state":"open","draft":false,"merged":false,
        "head":{"repo":repo,"sha":"a".repeat(40),"ref":"dependabot/npm/foo"},
        "base":{"repo":repo,"sha":"b".repeat(40),"ref":"main"},
        "user":{"id":49699333,"type":"Bot","login":"dependabot[bot]"},
        "title":"PRIVATE","body":"PRIVATE", "updated_at":"2026-12-01T10:20:30Z"
    })
}

fn source() -> Source {
    let raw = pr();
    let p = pull(REPO, 7, &raw, false).unwrap();
    Source {
        number: 7,
        id: p.id,
        repository_id: p.repository_id,
        repository: REPO.into(),
        base: p.base.into(),
        head: p.head.into(),
        refs: p.refs,
        tree: "c".repeat(40),
        manifest: "d".repeat(40),
        lock: "e".repeat(40),
        package: "foo".into(),
        section: "devDependencies".into(),
        from: "^1.2.3".into(),
        to: "^1.2.4".into(),
    }
}

#[test]
fn immutable_pull_and_parent_no_prose_or_instructions() {
    let source = source();
    assert!(source.matches(REPO, &pr(), false));
    assert!(!source.matches("example/else", &pr(), false));
    let safe = json!(source).to_string();
    assert!(!safe.contains("PRIVATE") && !safe.contains("dependabot/npm"));
    for (path, value) in [
        ("/number", json!(6)),
        ("/id", json!(1)),
        ("/url", json!("https://example.test/")),
        ("/head/repo/id", json!(5)),
        ("/base/repo/id", json!(5)),
        ("/head/repo/full_name", json!("other/app")),
        ("/head/ref", json!("$(PRIVATE)")),
        ("/base/ref", json!("other")),
        ("/base/sha", json!("f".repeat(40))),
        ("/user/id", json!(5)),
        ("/user/login", json!("other")),
        ("/user/type", json!("User")),
        ("/draft", json!(true)),
        ("/state", json!("closed")),
        ("/merged", json!(true)),
    ] {
        let mut value_pr = pr();
        *value_pr.pointer_mut(path).unwrap() = value;
        assert!(!source.matches(REPO, &value_pr, false), "{path}");
    }
    let mut raw = pr();
    raw["state"] = json!("closed");
    raw["merged"] = json!(true);
    raw["base"]["sha"] = json!("f".repeat(40));
    assert!(source.matches(REPO, &raw, true));
    raw["id"] = json!(9);
    assert!(!source.matches(REPO, &raw, true));
    let raw = pr();
    let pull = pull(REPO, 7, &raw, false).unwrap();
    let mut data = json!({"sha":source.head,"url":format!("{URL}/git/commits/{}",source.head),
        "tree":{"sha":source.tree}, "parents":[{"sha":source.base}]});
    assert_eq!(commit(REPO, &pull, &data), Some(source.tree.as_str()));
    data["parents"][0]["sha"] = json!(source.head);
    assert!(commit(REPO, &pull, &data).is_none());
    data["parents"] = json!([{"sha":source.base},{"sha":source.head}]);
    assert!(commit(REPO, &pull, &data).is_none());
}

#[test]
fn require_unambiguous_root_and_blob_responses() {
    let duplicate = br#"{"head":{"sha":"a","\u0073ha":"b"}}"#;
    assert!(crate::github::broker::json::parse(duplicate, None).is_err());
    let s = source();
    let manifest =
        json!({"path":"package.json","type":"blob","mode":"100644","sha":s.manifest,"size":2});
    let lock =
        json!({"path":"package-lock.json","type":"blob","mode":"100644","sha":s.lock,"size":2});
    let data = json!({"url":format!("{URL}/git/trees/{}",s.tree),"sha":s.tree,"truncated":false,"tree":[manifest,lock]});
    let tree = Tree::read(REPO, &s.tree, &data).unwrap();
    let blob = json!({"url":format!("{URL}/git/blobs/{}",s.manifest),"sha":s.manifest,"size":2,"content":"e30=\n","encoding":"base64"});
    assert_eq!(tree.manifest.decode(REPO, &blob).unwrap(), b"{}");
    for (field, value) in [
        ("size", json!(3)),
        ("encoding", json!("raw")),
        ("sha", json!(s.lock)),
        ("content", json!("----")),
    ] {
        let mut bad = blob.clone();
        bad[field] = value;
        assert!(tree.manifest.decode(REPO, &bad).is_none());
    }
    for (path, value) in [
        ("/tree/0/mode", json!("100755")),
        ("/tree/0/mode", json!("120000")),
        ("/tree/1/size", json!(npm::LOCK + 1)),
        ("/truncated", json!(true)),
        ("/sha", json!(s.lock)),
        ("/tree", json!([manifest, manifest, lock])),
    ] {
        let mut bad = data.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(Tree::read(REPO, &s.tree, &bad).is_none());
    }
    assert!(!tree.matches(&format!("100644 blob {}\tpackage.json\0", s.manifest)));
}

fn run(path: &Path, args: &[&str]) -> String {
    let result = Command::new("/usr/bin/git")
        .current_dir(path)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "protocol.allow=never",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?} {:?}", result.stderr);
    String::from_utf8(result.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

fn fixture(path: &Path, version: &str) -> [Vec<u8>; 2] {
    fs::create_dir(path).unwrap();
    run(
        path,
        &["init", "-q", "--template=", "--initial-branch=main"],
    );
    let data = files(&manifest(version, "^", "foo"));
    fs::write(path.join("package.json"), &data[0]).unwrap();
    fs::write(path.join("package-lock.json"), &data[1]).unwrap();
    fs::write(path.join("app"), "base").unwrap();
    run(path, &["add", "."]);
    run(path, &["commit", "-qm", "fixture"]);
    data
}

fn job(root: &Path) -> Job {
    Job {
        closing: false,
        bot_pr: true,
        repo: root.join("local"),
        worktree: root.join("worktree"),
        mixed: None,
        inbox: None,
        background: None,
        profile: None,
        kind: "build".into(),
        prompt: String::new(),
        verify: None,
        named_checks: None,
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
        provider: String::new(),
        session: None,
        codex: PathBuf::new(),
        claude: PathBuf::new(),
        opencode: None,
        model: None,
        effort: None,
        timeout: Some(Duration::from_secs(10)),
    }
}

#[tokio::test]
async fn proof_requires_the_entire_tree_then_writes_only_the_detached_copy() {
    let root = tempfile::tempdir().unwrap();
    let job = job(root.path());
    let path = &job.repo;
    let remote = root.path().join("remote");
    let original = fixture(path, "1.2.3");
    let files = fixture(&remote, "1.2.4");
    let mut source = source();
    source.base = run(path, &["rev-parse", "HEAD"]);
    source.tree = run(&remote, &["rev-parse", "HEAD^{tree}"]);
    source.manifest = run(&remote, &["rev-parse", "HEAD:package.json"]);
    source.lock = run(&remote, &["rev-parse", "HEAD:package-lock.json"]);
    let index = || fs::read(path.join(".git/index")).unwrap();
    let initial = index();
    let base = git::inspect(path, &source.base, npm::MANIFEST, npm::LOCK)
        .await
        .unwrap();
    assert_eq!(base.manifest, original[0]);
    assert_eq!(base.lock, original[1]);
    let raw = git::prove(path, &source, &files).await.unwrap();
    assert_eq!(raw, run(&remote, &["ls-tree", "-z", "HEAD"]));
    for sha in [&source.tree, &source.manifest, &source.lock] {
        assert!(
            !path
                .join(".git/objects")
                .join(&sha[..2])
                .join(&sha[2..])
                .exists()
        );
    }
    let mut wrong = files.clone();
    wrong[1].push(b' ');
    assert!(git::prove(path, &source, &wrong).await.is_err());
    let mut hidden = source.clone();
    run(&remote, &["update-index", "--chmod=+x", "app"]);
    hidden.tree = run(&remote, &["write-tree"]);
    assert!(git::prove(path, &hidden, &files).await.is_err());
    run(&remote, &["update-index", "--chmod=-x", "app"]);
    fs::write(remote.join("extra"), "PRIVATE").unwrap();
    run(&remote, &["add", "extra"]);
    hidden.tree = run(&remote, &["write-tree"]);
    assert!(git::prove(path, &hidden, &files).await.is_err());
    assert_eq!(index(), initial);
    let result = Verified {
        source: source.clone(),
        path: path.clone(),
        base,
        files: files.clone(),
    }
    .prepare(&job)
    .await
    .unwrap();
    assert_eq!(result.tree, source.tree);
    assert_eq!(result.base, source.base);
    assert!(result.diff.contains("1.2.4"));
    assert_eq!(
        fs::read(job.worktree.join("package-lock.json")).unwrap(),
        files[1]
    );
    assert_eq!(
        fs::read(path.join("package-lock.json")).unwrap(),
        original[1]
    );
    assert_eq!(index(), initial);
}

#[tokio::test]
async fn local_edits_staged_changes_and_filters_hold_without_overwriting() {
    let root = tempfile::tempdir().unwrap();
    let job = job(root.path());
    let path = &job.repo;
    fixture(path, "1.2.3");
    let id = run(path, &["rev-parse", "HEAD"]);
    let inspect = || git::inspect(path, &id, npm::MANIFEST, npm::LOCK);
    let initial = fs::read(path.join(".git/index")).unwrap();
    fs::write(path.join("app"), "dirty").unwrap();
    assert!(inspect().await.is_err());
    assert_eq!(fs::read(path.join(".git/index")).unwrap(), initial);
    run(path, &["add", "app"]);
    fs::write(path.join("app"), "base").unwrap();
    let staged = fs::read(path.join(".git/index")).unwrap();
    assert!(inspect().await.is_err());
    assert_eq!(fs::read(path.join(".git/index")).unwrap(), staged);
    run(path, &["restore", "--staged", "app"]);
    fs::write(path.join("untracked"), "extra").unwrap();
    assert!(inspect().await.is_err());
    fs::remove_file(path.join("untracked")).unwrap();
    let base = inspect().await.unwrap();
    let remote = root.path().join("remote");
    let next = fixture(&remote, "1.2.4");
    let mut source = source();
    source.base = id.clone();
    source.tree = run(&remote, &["rev-parse", "HEAD^{tree}"]);
    fs::create_dir_all(path.join(".git/info")).unwrap();
    fs::write(
        path.join(".git/info/attributes"),
        "*.json filter=external\n",
    )
    .unwrap();
    assert!(inspect().await.is_err());
    assert!(git::prepare(&job, &source, &base, &next).await.is_err());
    assert!(!job.worktree.exists());
    fs::write(path.join(".git/info/attributes"), "*.json text eol=crlf\n").unwrap();

    assert!(git::prepare(&job, &source, &base, &next).await.is_err());
}
