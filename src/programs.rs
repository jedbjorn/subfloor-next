//! What uses this computer's memory or a port, for an agent that cannot see
//! past its own sandbox: names, never a command line, and nothing to stop
//! them with. `sc programs` in a turn asks the host.
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Path,
};

const LISTED: usize = 15;
/// A socket is open, but no program of this account has it.
const OTHER: &str = "a program of another account";

#[derive(Default)]
struct Program {
    count: usize,
    /// Memory of its own.
    own: u64,
    /// The largest shared part: processes of one program often map the same.
    shared: u64,
    sockets: BTreeSet<u64>,
}

/// One process: its program's name, memory and sockets.
struct Process {
    name: String,
    own: u64,
    shared: u64,
    sockets: BTreeSet<u64>,
}

/// The executable's file name says more than a thread's, which a program
/// chooses. Neither carries arguments.
fn name(executable: Option<&str>, comm: &str) -> String {
    let file = executable
        .map(|path| path.trim_end_matches(" (deleted)"))
        .and_then(|path| path.rsplit('/').next())
        // A tool installed by version, such as `…/versions/2.1.3`.
        .filter(|file| file.chars().any(char::is_alphabetic));
    (file.unwrap_or(comm).trim().chars())
        .filter(|c| !c.is_control())
        .take(40)
        .collect()
}

fn status(text: &str) -> (u64, u64) {
    let field = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    (field("RssAnon:"), field("RssShmem:"))
}

fn process(dir: &Path) -> Option<Process> {
    let comm = fs::read_to_string(dir.join("comm")).ok()?;
    let (own, shared) = status(&fs::read_to_string(dir.join("status")).ok()?);
    let executable = fs::read_link(dir.join("exe")).ok();
    let sockets = fs::read_dir(dir.join("fd"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|fd| {
            let target = fs::read_link(fd.path()).ok()?;
            let inode = target
                .to_str()?
                .strip_prefix("socket:[")?
                .strip_suffix(']')?;
            inode.parse().ok()
        })
        .collect();
    Some(Process {
        name: name(executable.as_deref().and_then(Path::to_str), &comm),
        own,
        shared,
        sockets,
    })
}

/// Listening TCP and bound UDP sockets in one `/proc/net` table.
fn open(table: &str, tcp: bool) -> Vec<(u16, u64)> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let field: Vec<_> = line.split_whitespace().collect();
            let port = u16::from_str_radix(field.get(1)?.rsplit(':').next()?, 16).ok()?;
            let listens = if tcp {
                *field.get(3)? == "0A"
            } else {
                field.get(2)?.ends_with(":0000")
            };
            listens.then_some((port, field.get(9)?.parse().ok()?))
        })
        .collect()
}

fn read() -> (HashMap<String, Program>, Vec<(u16, u64)>) {
    let mut programs: HashMap<String, Program> = HashMap::new();
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !(entry.file_name().to_string_lossy().bytes()).all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some(found) = process(&entry.path()) else {
            continue;
        };
        let program = programs.entry(found.name).or_default();
        program.count += 1;
        program.own += found.own;
        program.shared = program.shared.max(found.shared);
        program.sockets.extend(found.sockets);
    }
    let sockets = [
        ("tcp", true),
        ("tcp6", true),
        ("udp", false),
        ("udp6", false),
    ]
    .into_iter()
    .flat_map(|(table, tcp)| {
        let text = fs::read_to_string(format!("/proc/net/{table}")).unwrap_or_default();
        open(&text, tcp)
    })
    .collect();
    (programs, sockets)
}

fn answer(programs: &HashMap<String, Program>, sockets: &[(u16, u64)], port: Option<u16>) -> Value {
    let owners = |inode: u64| -> Vec<&str> {
        let mut found: Vec<_> = programs
            .iter()
            .filter(|(_, p)| p.sockets.contains(&inode))
            .map(|(name, _)| name.as_str())
            .collect();
        found.sort_unstable();
        if found.is_empty() { vec![OTHER] } else { found }
    };
    let mut ports: BTreeMap<u16, BTreeSet<&str>> = BTreeMap::new();
    for (number, inode) in sockets {
        if port.is_none_or(|p| p == *number) {
            ports.entry(*number).or_default().extend(owners(*inode));
        }
    }
    if let Some(port) = port {
        return json!({"port": port, "programs": ports.get(&port)});
    }
    let mut by_memory: Vec<_> = programs.iter().collect();
    by_memory.sort_by_key(|(name, p)| (std::cmp::Reverse(p.own + p.shared), *name));
    let memory: Vec<_> = by_memory
        .into_iter()
        .filter(|(_, p)| p.own + p.shared > 0)
        .take(LISTED)
        .map(|(name, p)| json!({"name": name, "bytes": p.own + p.shared, "processes": p.count}))
        .collect();
    let ports: Vec<_> = ports
        .into_iter()
        .map(|(port, programs)| json!({"port": port, "programs": programs}))
        .collect();
    let info = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let total = |key: &str| {
        info.lines()
            .find_map(|line| line.strip_prefix(key)?.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok())
            .map(|n| n * 1024)
    };
    json!({"memory": memory, "ports": ports, "total": total("MemTotal:"), "available": total("MemAvailable:")})
}

pub(crate) async fn list(port: Option<u16>) -> Value {
    tokio::task::spawn_blocking(move || {
        let (programs, sockets) = read();
        answer(&programs, &sockets, port)
    })
    .await
    .unwrap_or_else(|_| json!({"error": "This computer's programs could not be read. Try again."}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_carry_no_arguments() {
        assert_eq!(name(Some("/usr/bin/node"), "MainThread\n"), "node");
        assert_eq!(name(Some("/opt/tool/versions/2.1.3"), "tool\n"), "tool");
        assert_eq!(name(Some("/usr/bin/vim (deleted)"), "vim"), "vim");
        assert_eq!(name(None, "postgres\n"), "postgres");
    }

    #[test]
    fn a_port_names_its_program() {
        let tcp = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
             0: 0100007F:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000 0 77 1\n\
             1: 0100007F:0BB9 0100007F:0050 01 00000000:00000000 00:00000000 00000000  1000 0 78 1\n\
             2: 0100007F:0BBA 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0 0 79 1\n";
        let sockets = open(tcp, true);
        assert_eq!(sockets, [(3000, 77), (3002, 79)]);
        let programs = HashMap::from([(
            "node".to_owned(),
            Program {
                count: 2,
                own: 10,
                shared: 5,
                sockets: BTreeSet::from([77]),
            },
        )]);
        let port = |n| answer(&programs, &sockets, Some(n))["programs"].clone();
        assert_eq!(port(3000), json!(["node"]));
        assert_eq!(port(3002), json!([OTHER]));
        assert_eq!(port(3001), Value::Null);
        let all = answer(&programs, &sockets, None);
        assert_eq!(
            all["memory"],
            json!([{"name":"node","bytes":15,"processes":2}])
        );
        assert_eq!(all["ports"].as_array().unwrap().len(), 2);
    }
}
