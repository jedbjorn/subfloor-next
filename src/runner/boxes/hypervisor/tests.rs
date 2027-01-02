use super::*;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

const FAKE: &str = include_str!("../../../../tests/ops_transport.py");

fn fixture(domains: Value) -> (tempfile::TempDir, LibvirtLocal) {
    let tmp = tempfile::tempdir().unwrap();
    let program = tmp.path().join("virsh");
    fs::write(&program, FAKE).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(tmp.path().join("libvirt")).unwrap();
    fs::write(tmp.path().join("libvirt/domains.json"), domains.to_string()).unwrap();
    let virsh = limited(&tmp, Duration::from_secs(60));
    (tmp, virsh)
}

fn limited(tmp: &tempfile::TempDir, change: Duration) -> LibvirtLocal {
    let limits = Limits {
        read: Duration::from_secs(60),
        change,
        poll: Duration::from_millis(50),
    };
    LibvirtLocal::with(tmp.path().join("virsh"), limits)
}

fn inject(dir: &Path, effects: Value) {
    fs::write(dir.join("libvirt/inject.json"), effects.to_string()).unwrap();
}

fn calls(dir: &Path) -> Vec<Vec<String>> {
    fs::read_to_string(dir.join("libvirt/calls.log"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn domain(name: &str) -> Domain {
    Domain::parse(name).unwrap()
}

#[test]
fn names_are_validated_before_any_command() {
    for good in ["testbox1", "box.v2_a-b", "A", &"a".repeat(64)] {
        assert!(Domain::parse(good).is_some(), "{good}");
        assert!(Snapshot::parse(good).is_some(), "{good}");
    }
    for bad in [
        "",
        "-c",
        "--domain",
        "a b",
        "a;b",
        "$(reboot)",
        "a\nb",
        "../x",
        "x/y",
        ".hidden",
        "_x",
        "é",
        &"a".repeat(65),
    ] {
        assert!(Domain::parse(bad).is_none(), "{bad:?}");
        assert!(Snapshot::parse(bad).is_none(), "{bad:?}");
        assert!(Owned::parse(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn only_server_names_can_be_created_or_deleted() {
    assert_eq!(Owned::fresh(1).as_str(), "sf-fresh-1");
    assert_eq!(Owned::fresh(0).as_str(), "sf-fresh-1");
    let project = Uuid::parse_str("abcdef12-3456-7890-abcd-ef1234567890").unwrap();
    assert_eq!(Owned::ready(project, 2).as_str(), "sf-ready-abcdef12-2");
    for owned in [
        "sf-fresh-1",
        "sf-fresh-42",
        "sf-ready-abcdef12-3",
        "sf-scratch-00ff00ff",
    ] {
        assert!(Owned::parse(owned).is_some(), "{owned}");
        assert!(Snapshot::parse(owned).unwrap().server_owned());
    }
    for adopted in [
        "clean",
        "clean-20261221",
        "sf-fresh-0",
        "sf-fresh-01",
        "sf-fresh-",
        "sf-fresh-1x",
        "sf-ready-ABCDEF12-1",
        "sf-ready-abcdef12",
        "sf-scratch-xyz",
        "sf-other-1",
        "sf-fresh-1234567890",
    ] {
        assert!(Owned::parse(adopted).is_none(), "{adopted}");
    }
    assert!(!Snapshot::parse("clean").unwrap().server_owned());
    assert_eq!(Owned::generation("sf-fresh-7", None), Some(7));
    assert_eq!(Owned::generation("clean", None), None);
    let project = Uuid::from_u128(0xabcdef12 << 96);
    let ready = Owned::ready(project, 3);
    assert_eq!(ready.as_str(), "sf-ready-abcdef12-3");
    assert_eq!(Owned::generation(ready.as_str(), Some(project)), Some(3));
    assert_eq!(Owned::generation(ready.as_str(), Some(Uuid::nil())), None);
    assert_eq!(Owned::generation(ready.as_str(), None), None);
}

#[test]
fn every_argument_is_fixed_or_a_validated_name() {
    let d = domain("testbox1");
    let s = Snapshot::parse("clean").unwrap();
    let o = Owned::fresh(3);
    let ops = [
        Op::Domains,
        Op::State(&d),
        Op::Facts(&d),
        Op::Start(&d),
        Op::Shutdown(&d),
        Op::Destroy(&d),
        Op::Snapshots(&d),
        Op::Info(&d, &s),
        Op::Create(&d, &o),
        Op::Revert(&d, &s),
        Op::Delete(&d, o.snapshot()),
    ];
    let fixed = [
        "list",
        "domstate",
        "dumpxml",
        "start",
        "shutdown",
        "destroy",
        "snapshot-list",
        "snapshot-dumpxml",
        "snapshot-create-as",
        "snapshot-revert",
        "snapshot-delete",
        "--all",
        "--name",
        "--atomic",
        "--domain",
        "--snapshotname",
    ];
    let mut verbs = Vec::new();
    for op in &ops {
        let argv = op.argv();
        assert_eq!(&argv[..2], ["-c", "qemu:///system"]);
        verbs.push(argv[2].clone());
        for (i, word) in argv.iter().enumerate().skip(2) {
            if fixed.contains(&word.as_str()) {
                continue;
            }
            // A value: always right after its option, always a checked name.
            assert!(
                ["--domain", "--snapshotname", "--name"].contains(&argv[i - 1].as_str()),
                "{argv:?}"
            );
            assert!(valid_name(word) && !word.starts_with('-'), "{word}");
            assert!(["testbox1", "clean", "sf-fresh-3"].contains(&word.as_str()));
        }
        assert!(
            !argv
                .iter()
                .any(|w| w == "--live" || w == "--force" || w == "--running")
        );
    }
    assert_eq!(verbs, fixed[..11]);
    // Only the five reads are reads.
    let reads: Vec<_> = ops
        .iter()
        .filter(|op| !op.changes())
        .map(|op| op.argv()[2].clone())
        .collect();
    assert_eq!(
        reads,
        [
            "list",
            "domstate",
            "dumpxml",
            "snapshot-list",
            "snapshot-dumpxml"
        ]
    );
}

#[test]
fn outcomes_separate_refused_from_unknown() {
    assert_eq!(classify(Some(0), ""), Outcome::Done(()));
    assert_eq!(classify(None, ""), Outcome::Unknown);
    assert_eq!(
        classify(
            Some(1),
            "error: Disconnected from qemu:///system due to end of file"
        ),
        Outcome::Unknown
    );
    assert_eq!(
        classify(
            Some(1),
            "error: Requested operation is not valid: domain is not running"
        ),
        Outcome::Refused
    );
}

#[test]
fn snapshot_facts_come_from_the_snapshot_not_the_domain() {
    let offline = "<domainsnapshot><name>clean</name><state>shutoff</state>\
        <creationTime>1766300000</creationTime><memory snapshot='no'/>\
        <disks><disk name='vda' snapshot='internal'/><disk name='hdc' snapshot='no'/></disks>\
        <domain type='kvm'><state>running</state><disks><disk name='vda' snapshot='external'/></disks></domain>\
        </domainsnapshot>";
    assert_eq!(
        parse_info(offline),
        Some(Info {
            offline: true,
            internal: true,
            created: Some(1_766_300_000)
        })
    );
    let live = offline
        .replace("<state>shutoff</state>", "<state>running</state>")
        .replace("<memory snapshot='no'/>", "<memory snapshot='internal'/>");
    assert!(!parse_info(&live).unwrap().offline);
    let external = offline.replacen("snapshot='internal'", "snapshot='external'", 1);
    assert!(!parse_info(&external).unwrap().internal);
    assert_eq!(parse_info("not xml"), None);
}

#[test]
fn a_vm_is_read_by_its_id_and_memory() {
    let xml = "<domain type='kvm' id='3'>\n  <name>testbox1</name>\n\
        <uuid>0a1b2c3d-0000-4000-8000-000000000001</uuid>\n\
        <memory unit='KiB'>8388608</memory>\n<currentMemory unit='KiB'>4194304</currentMemory>\n\
        </domain>";
    let facts = parse_facts(xml).unwrap();
    assert_eq!(facts.uuid.as_u128() & 0xffff, 1);
    assert_eq!(facts.name.as_str(), "testbox1");
    assert_eq!(facts.memory_mb, 8192);
    assert_eq!(parse_facts("not xml"), None);
}

fn box_domains() -> Value {
    json!({"testbox1": {"state": "shut off", "snapshots": {
        "clean": {"state": "shutoff", "created": 1_766_300_000, "location": "internal"},
        "live": {"state": "running", "created": 1_766_300_100, "location": "internal"}}},
        "other": {"state": "running"}})
}

#[tokio::test]
async fn the_operation_set_against_the_fake() {
    let (tmp, virsh) = fixture(box_domains());
    let d = domain("testbox1");
    let clean = Snapshot::parse("clean").unwrap();
    assert_eq!(
        virsh.domains().await,
        Outcome::Done(vec!["other".into(), "testbox1".into()])
    );
    assert_eq!(virsh.state(&d).await, Outcome::Done(Power::Off));
    assert_eq!(
        virsh.snapshots(&d).await,
        Outcome::Done(vec!["clean".into(), "live".into()])
    );
    let info = virsh.info(&d, &clean).await;
    assert!(matches!(
        info,
        Outcome::Done(Info {
            offline: true,
            internal: true,
            ..
        })
    ));
    let live = virsh.info(&d, &Snapshot::parse("live").unwrap()).await;
    assert!(matches!(live, Outcome::Done(Info { offline: false, .. })));
    assert_eq!(virsh.start(&d).await, Outcome::Done(()));
    // Never a live snapshot: refused before virsh is asked.
    let before = calls(tmp.path()).len();
    assert_eq!(virsh.create(&d, &Owned::fresh(1)).await, Outcome::Refused);
    let asked = &calls(tmp.path())[before..];
    assert!(asked.iter().all(|c| c[2] == "domstate"), "{asked:?}");
    assert_eq!(
        virsh.shutdown(&d, Duration::from_secs(60)).await,
        Outcome::Done(true)
    );
    assert_eq!(virsh.create(&d, &Owned::fresh(1)).await, Outcome::Done(()));
    assert_eq!(virsh.create(&d, &Owned::fresh(1)).await, Outcome::Refused);
    assert_eq!(virsh.revert(&d, &clean).await, Outcome::Done(()));
    assert_eq!(virsh.delete(&d, &Owned::fresh(1)).await, Outcome::Done(()));
    assert_eq!(
        virsh.snapshots(&d).await,
        Outcome::Done(vec!["clean".into(), "live".into()])
    );
    // An unknown domain is a refusal, not a guess.
    assert_eq!(virsh.state(&domain("missing")).await, Outcome::Refused);
    // Shutting down a VM that is already off is done at once.
    assert_eq!(
        virsh.shutdown(&d, Duration::from_secs(60)).await,
        Outcome::Done(true)
    );
}

#[tokio::test]
async fn refusals_timeouts_and_lost_connections() {
    let (tmp, virsh) = fixture(box_domains());
    let d = domain("testbox1");
    let clean = Snapshot::parse("clean").unwrap();
    inject(tmp.path(), json!({"snapshot-revert": "refuse"}));
    assert_eq!(virsh.revert(&d, &clean).await, Outcome::Refused);
    inject(tmp.path(), json!({"snapshot-revert": "unknown"}));
    assert_eq!(virsh.revert(&d, &clean).await, Outcome::Unknown);
    inject(tmp.path(), json!({"snapshot-revert": "kill"}));
    assert_eq!(virsh.revert(&d, &clean).await, Outcome::Unknown);
    inject(tmp.path(), json!({"snapshot-revert": "hang"}));
    let short = limited(&tmp, Duration::from_millis(1500));
    assert_eq!(short.revert(&d, &clean).await, Outcome::Unknown);
    // A guest that ignores the shutdown request is reported, not forced.
    assert_eq!(virsh.start(&d).await, Outcome::Done(()));
    inject(tmp.path(), json!({"shutdown": "ignore"}));
    assert_eq!(
        virsh.shutdown(&d, Duration::from_millis(300)).await,
        Outcome::Done(false)
    );
    assert_eq!(virsh.state(&d).await, Outcome::Done(Power::Running));
    assert!(!calls(tmp.path()).iter().any(|c| c[2] == "destroy"));
    assert_eq!(virsh.destroy(&d).await, Outcome::Done(()));
    assert_eq!(virsh.state(&d).await, Outcome::Done(Power::Off));
    // A missing program is a refusal: nothing ran.
    let none = LibvirtLocal::with("/nonexistent/virsh".into(), Limits::default());
    assert_eq!(none.domains().await, Outcome::Refused);
}
