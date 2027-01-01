//! Every name, address and word here is made up.
use super::*;

const MAIL: &str = "casey.quill@fernhill.internal";

pub(crate) fn known() -> Known {
    let mut known = Known {
        emails: vec![MAIL.into(), "rowan@fernhill.internal".into()],
        accounts: ["cquill", "alice"].map(String::from).into(),
        repository: "cquill-labs/calculator".into(),
        words: vec![
            ("project heron".into(), Some("the project".into())),
            ("acme".into(), None),
        ],
        ..Known::default()
    };
    for name in [
        "marmot",
        "harbor",
        "kestrel.vole-fathom.ts.net",
        "192.168.77.12",
        "box.rowanberry.corp",
    ] {
        known.machine(name);
    }
    known
}

fn replaced(text: &str) -> String {
    replaced_by(&known(), text)
}

fn replaced_by(known: &Known, text: &str) -> String {
    let mut out = text.to_owned();
    for hit in known.find(text, &mut StandIns::default()).iter().rev() {
        out.replace_range(hit.range.clone(), &hit.stand_in);
    }
    out
}

/// Replaced as said, and what comes out has nothing left to replace.
fn becomes(text: &str, want: &str) {
    let out = replaced(text);
    assert_eq!(out, want, "{text}");
    assert_eq!(replaced(&out), out, "again: {text}");
}

fn stays(text: &str) {
    becomes(text, text);
}

#[test]
fn details_become_real_looking_examples() {
    becomes(
        &format!("Mail {MAIL}, please."),
        "Mail example@example.com, please.",
    );
    becomes(
        "From Casey.Quill@Fernhill.internal.",
        "From example@example.com.",
    );
    for (text, want) in [
        ("cd /home/cquill", "cd /home/example"),
        ("open('/home/cquill/x.py')", "open('/home/example/x.py')"),
        ("/Users/cquill/x", "/Users/example/x"),
        ("file:///home/cquill/a", "file:///home/example/a"),
        ("C:\\Users\\cquill\\a.txt", "C:\\Users\\example\\a.txt"),
        (
            "\"C:\\\\Users\\\\cquill\\\\a\"",
            "\"C:\\\\Users\\\\example\\\\a\"",
        ),
        ("C:/Users/cquill/a", "C:/Users/example/a"),
        ("/mnt/c/Users/wren/a", "/mnt/c/Users/example/a"),
        (
            "~/.tool/-home-cquill-Repos-x/",
            "~/.tool/-home-example-Repos-x/",
        ),
        // Accounts nobody told the server about, where it must be a folder.
        ("/home/wren/.config/app", "/home/example/.config/app"),
        ("/Users/wren/Library/Logs", "/Users/example/Library/Logs"),
        (
            "C:\\Users\\Wren Lark\\Desktop",
            "C:\\Users\\example\\Desktop",
        ),
        // An example name counts when this server has that account.
        ("/home/alice/x", "/home/example/x"),
    ] {
        becomes(text, want);
    }
    for (text, want) in [
        (
            "ssh cquill@marmot uptime",
            "ssh example@server.example uptime",
        ),
        ("git@marmot:app.git", "git@server.example:app.git"),
        ("http://marmot:8080/x", "http://server.example:8080/x"),
        ("ping marmot.local", "ping server.example.local"),
        ("box.rowanberry.corp is up", "server.example is up"),
        (
            "https://kestrel.vole-fathom.ts.net:443/",
            "https://server.example.ts.net:443/",
        ),
        ("any.other-tail.ts.net", "server.example.ts.net"),
        (
            "wren@any.other-tail.ts.net",
            "example@server.example.ts.net",
        ),
        ("on the tailnet vole-fathom", "on the tailnet example"),
        ("host 192.168.77.12:5432", "host 192.0.2.10:5432"),
        ("cquill@192.168.77.12", "example@192.0.2.10"),
        ("ip:100.72.31.9", "ip:192.0.2.10"),
        ("[fd7a:115c:a1e0::ab12:4843]:80", "[2001:db8::a]:80"),
    ] {
        becomes(text, want);
    }
    for (text, want) in [
        ("Project Heron ships", "the project ships"),
        ("for ACME.", "for example."),
        (
            "let acmeClient = my_acme_key",
            "let exampleClient = my_example_key",
        ),
    ] {
        becomes(text, want);
    }
}

#[test]
fn one_value_gets_one_stand_in_and_two_get_two() {
    becomes(
        &format!("{MAIL} and rowan@fernhill.internal, then {MAIL}"),
        "example@example.com and example-2@example.com, then example@example.com",
    );
    becomes(
        "/home/cquill /Users/cquill /home/alice cquill@marmot x@harbor",
        "/home/example /Users/example /home/example-2 example@server.example example-3@server-2.example",
    );
    becomes(
        "100.72.31.9 100.72.31.10 100.72.31.9",
        "192.0.2.10 192.0.2.11 192.0.2.10",
    );
}

#[test]
fn ordinary_words_examples_and_public_names_stay() {
    for text in [
        // Names by themselves, and a host in no host's form.
        "The marmot sat in the harbor with cquill.",
        "harbor.rs, src/harbor/mod.rs, marmot-tools, harbor.example.com",
        "import harbor from '@harbor/ui'",
        // The repository's own address.
        "https://github.com/cquill-labs/calculator/pull/7",
        "git@github.com:cquill-labs/calculator.git",
        "cquill-labs is the owner",
        // Homes nobody lives in, and pages of a web app.
        "/home/you/x /home/user/.config /home/runner/work /Users/me/Library /home/you2/.ssh /home/example-2/.ssh",
        "/home/$USER/.config /home/<name>/.ssh C:\\Users\\Public\\Desktop C:\\Users\\%USERNAME%\\x",
        "/home/bob/.config /home/dashboard /home/settings/profile /Users/42 /Users/Edit/5",
        "https://shop.example.com/home/wren/bin and src/home/index.ts",
        // Addresses for examples, for everyone, or whole networks.
        "you@example.com tester@example.test noreply@fernhill.internal 1+cquill@users.noreply.github.com",
        "192.0.2.10 198.51.100.4 203.0.113.9 127.0.0.1 0.0.0.0 192.168.77.13 10.0.0.5",
        "100.64.0.7 100.70.1.1 100.101.102.103 100.127.255.254 100.64.0.0/10 100.96.0.0/12 100.100.100.100 1.2.3.4",
        "2001:db8::1 ::1 fd7a:115c:a1e0::/48 std::fs::read a::b",
        "M100.72.5.3-4.2 v100.72.5.3 100.72.5.3.1 100.72.5",
        "box.example.ts.net <name>.ts.net *.ts.net your-tailnet.ts.net box.tail0000.ts.net box.tail0.ts.net other.ts.net .ts.net",
        // Parts of longer words.
        "macmeal, acmes and PACMEN",
        "ssh you@my-server, example-2@server-2.example, http://server.example:8080",
        "npm i left-pad@latest postgres://user:pass@localhost/db me@laptop",
    ] {
        stays(text);
    }
    // Without anything known, only what cannot be anything else counts.
    assert_eq!(
        replaced_by(
            &Known::default(),
            "wren@marmot /home/wren/.ssh at.vole-fathom.ts.net"
        ),
        "wren@marmot /home/example/.ssh server.example.ts.net"
    );
}

#[test]
fn a_word_like_the_owner_leaves_the_repositorys_address_alone() {
    let mut known = known();
    known.words = vec![("cquill".into(), Some("me".into()))];
    assert_eq!(
        replaced_by(&known, "cquill at github.com/cquill-labs/calculator"),
        "me at github.com/cquill-labs/calculator"
    );
}

#[test]
fn common_machine_names_and_tailnets_of_one_word_never_count() {
    let mut known = Known::default();
    for name in [
        "server",
        "next",
        "desk.harbor.ts.net",
        "Office PC",
        "192.168.1.1",
        "127.0.0.1",
    ] {
        known.machine(name);
    }
    let text = "app@server left@next the harbor 192.168.1.1 127.0.0.1";
    assert_eq!(replaced_by(&known, text), text);
    assert_eq!(replaced_by(&known, "me@desk"), "me@server.example");
}

#[test]
fn the_public_owners_name_stays_where_it_is_the_owner() {
    let mut known = known();
    known.words = vec![("cquill-labs".into(), None)];
    for text in [
        "https://github.com/cquill-labs/other",
        "git clone git@github.com:cquill-labs/other.git",
        "npm i @cquill-labs/ui",
        "docker pull ghcr.io/cquill-labs/app",
        "https://cquill-labs.github.io/calculator",
        "* @cquill-labs",
    ] {
        assert_eq!(replaced_by(&known, text), text);
    }
    assert_eq!(replaced_by(&known, "cquill-labs pays"), "example pays");
}

#[test]
fn emphasis_and_line_ends_hide_nothing() {
    becomes(
        &format!("ask _{MAIL}_ or \"Hi\\n{MAIL}\""),
        "ask _example@example.com_ or \"Hi\\nexample@example.com\"",
    );
    becomes(
        "_kestrel.vole-fathom.ts.net_ _100.72.31.9_ _/home/cquill_",
        "_server.example.ts.net_ _192.0.2.10_ _/home/example_",
    );
    becomes("The Project\nHeron ships", "The the project ships");
}

/// What this thread has worked so far, however busy the computer is.
pub(crate) fn busy() -> std::time::Duration {
    // SAFETY: fills the one struct it is given.
    let now = unsafe {
        let mut now = std::mem::zeroed::<libc::timespec>();
        libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now);
        now
    };
    std::time::Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

#[test]
fn a_large_file_full_of_details_is_read_in_seconds() {
    let line = "2026-12-24 /home/cquill/app started\r\n";
    let text = line.repeat((4 << 20) / line.len());
    let started = busy();
    known().find(&text, &mut StandIns::default());
    let took = busy() - started;
    assert!(took.as_secs() < 5, "{took:?}");
}
