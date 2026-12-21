//! The research sandbox: where a harness's native web tools run. It starts
//! from the same no-network base as OpenCode (`runner::opencode::offline`):
//! an empty network namespace with only `lo`, no capabilities, no further
//! user namespaces. The only way out is the forwarder (this daemon's own
//! executable as the entrypoint), which relays `127.0.0.1:EGRESS_PORT`
//! inside the sandbox to the research egress proxy's socket. The harness
//! gets `HTTPS_PROXY`/`HTTP_PROXY` pointing there with the run's lease
//! token as proxy credentials; no resolver configuration is bound, so it
//! cannot look names up or connect anywhere else, and the proxy refuses
//! loopback, private, CGNAT (tailnet) and link-local destinations.
//!
//! Inside: an empty read-only scratch directory as `/workspace` (no
//! checkout), the CA certificates and the harness binary read-only, a
//! generated passwd, and whatever the caller binds for the harness's own
//! sign-in state. The environment is cleared except for what is set here.
use crate::runner::opencode::{forward, offline};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;
use zeroize::Zeroizing;

/// The egress port on the sandbox's own loopback.
pub(crate) const EGRESS_PORT: u16 = 4320;
/// Where the egress proxy's socket is bound inside the sandbox.
pub(crate) const EGRESS_SOCKET: &str = "/run/subfloor/egress.sock";
/// The harness's working directory: an empty read-only scratch directory.
pub(crate) const WORKSPACE: &str = "/workspace";
/// Native research on a sandboxed harness is off on this host.
pub(crate) const UNAVAILABLE: &str = "This server cannot sandbox Claude Code for web research.";

/// CA bundles, bound read-only when present.
const CERTIFICATES: &[&str] = &["/etc/ssl", "/etc/ca-certificates", "/etc/pki"];

/// A host path bound at the same path inside the sandbox.
pub(crate) struct Bind {
    pub path: PathBuf,
    pub write: bool,
}

/// One research sandbox launch.
pub(crate) struct Sandbox<'a> {
    /// The daemon executable, bound read-only at `/h/forward`.
    pub forwarder: &'a Path,
    /// The egress proxy's socket on the host.
    pub egress: &'a Path,
    /// The harness executable (canonical), bound read-only at its own path.
    pub program: &'a Path,
    /// An empty directory, bound read-only as the working directory.
    pub workspace: &'a Path,
    /// A private directory for the generated passwd file.
    pub scratch: &'a Path,
    /// `HOME` inside the sandbox.
    pub home: &'a str,
    /// The harness's own state (sign-in), bound at the same paths.
    pub binds: &'a [Bind],
}

/// A host file or directory bound at another path inside the sandbox.
pub(crate) struct Mount<'a> {
    pub from: &'a Path,
    pub to: &'a str,
    pub write: bool,
}

/// What a harness adds to the research sandbox beyond the egress port: more
/// forwarded `port → host socket` pairs (each bound at its sandbox path),
/// files at other paths, and environment.
#[derive(Default)]
pub(crate) struct Extra<'a> {
    pub forwards: &'a [(u16, &'a Path, &'a str)],
    pub mounts: &'a [Mount<'a>],
    pub env: &'a [(&'a str, &'a str)],
}

/// `http://sf:<token>@127.0.0.1:4320`: the token travels as
/// `Proxy-Authorization: Basic` on every proxied request.
pub(crate) fn proxy_url(token: &str) -> Zeroizing<String> {
    Zeroizing::new(format!("http://sf:{token}@127.0.0.1:{EGRESS_PORT}"))
}

impl Sandbox<'_> {
    /// bwrap running `program args...` behind the forwarder. The token is
    /// set in the environment only, never on a command line.
    pub(crate) fn command(&self, args: &[&str], token: &str) -> std::io::Result<Command> {
        self.command_with(args, token, &Extra::default())
    }

    /// `command` plus a harness's own forwarded ports, mounts and
    /// environment.
    pub(crate) fn command_with(
        &self,
        args: &[&str],
        token: &str,
        extra: &Extra<'_>,
    ) -> std::io::Result<Command> {
        let passwd = self.scratch.join("passwd");
        // SAFETY: getuid/getgid take no arguments.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        fs::write(
            &passwd,
            format!("subfloor:x:{uid}:{gid}:Research:{}:/bin/sh\n", self.home),
        )?;
        let mut cmd = offline();
        cmd.args(["--dir", "/run/user", "--tmpfs", "/home", "--dir", self.home]);
        for path in CERTIFICATES {
            cmd.args(["--ro-bind-try", path, path]);
        }
        cmd.args(["--ro-bind-try", "/etc/localtime", "/etc/localtime"])
            .arg("--ro-bind")
            .arg(&passwd)
            .arg("/etc/passwd")
            .arg("--ro-bind")
            .arg(self.forwarder)
            .arg("/h/forward")
            .arg("--bind")
            .arg(self.egress)
            .arg(EGRESS_SOCKET)
            .arg("--ro-bind")
            .arg(self.program)
            .arg(self.program);
        for bind in self.binds {
            cmd.arg(if bind.write { "--bind" } else { "--ro-bind" })
                .arg(&bind.path)
                .arg(&bind.path);
        }
        for (_, socket, inside) in extra.forwards {
            cmd.arg("--bind").arg(socket).arg(inside);
        }
        for mount in extra.mounts {
            cmd.arg(if mount.write { "--bind" } else { "--ro-bind" })
                .arg(mount.from)
                .arg(mount.to);
        }
        cmd.arg("--ro-bind")
            .arg(self.workspace)
            .arg(WORKSPACE)
            .args(["--chdir", WORKSPACE, "--remount-ro", "/", "--"])
            .args(["/h/forward", forward::ARG])
            .arg(format!("{EGRESS_PORT}={EGRESS_SOCKET}"));
        for (port, _, inside) in extra.forwards {
            cmd.arg(format!("{port}={inside}"));
        }
        cmd.arg("--").arg(self.program).args(args);
        let proxy = proxy_url(token);
        cmd.env("HOME", self.home)
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", "/tmp")
            .env("XDG_RUNTIME_DIR", "/run/user");
        // Loopback is not exempt: everything leaves through the proxy, and
        // the proxy refuses loopback destinations.
        for key in ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"] {
            cmd.env(key, proxy.as_str());
        }
        for (key, value) in extra.env {
            cmd.env(key, value);
        }
        Ok(cmd)
    }
}

/// Whether native research can be sandboxed here now: the egress proxy is
/// running, this executable can be the forwarder, and bwrap can build the
/// no-network base (user namespaces allowed). The bwrap probe runs once.
pub(crate) async fn available() -> bool {
    static PROBE: tokio::sync::OnceCell<bool> = tokio::sync::OnceCell::const_new();
    if super::egress::socket().is_none() || crate::runner::opencode::forwarder().is_none() {
        return false;
    }
    *PROBE
        .get_or_init(|| async {
            let mut cmd = offline();
            cmd.args(["--", "/usr/bin/true"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            matches!(
                tokio::time::timeout(Duration::from_secs(5), cmd.status()).await,
                Ok(Ok(status)) if status.success()
            )
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(cmd: &Command) -> Vec<String> {
        cmd.as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn profile_has_no_network_and_only_the_egress_forwarder() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("ws");
        fs::create_dir(&workspace).unwrap();
        let token = "sfe_0123456789abcdefghijklmnopqrstuvwxyzABCDEFG";
        let binds = [Bind {
            path: "/home/someone/.claude".into(),
            write: true,
        }];
        let sandbox = Sandbox {
            forwarder: Path::new("/opt/subfloor/subfloord"),
            egress: Path::new("/state/research-egress.sock"),
            program: Path::new("/opt/claude/2.1.353"),
            workspace: &workspace,
            scratch: dir.path(),
            home: "/home/someone",
            binds: &binds,
        };
        let cmd = sandbox
            .command(&["--print", "--tools", "WebSearch,WebFetch"], token)
            .unwrap();
        let a = args(&cmd);
        let joined = a.join(" ");
        assert_eq!(cmd.as_std().get_program(), "/usr/bin/bwrap");
        for flag in [
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
        ] {
            assert!(a.iter().any(|x| x == flag), "{flag}");
        }
        assert!(joined.contains("--cap-drop ALL"));
        assert!(!joined.contains("--share-net") && !joined.contains("resolv.conf"));
        assert!(
            !joined.contains(token),
            "the token never goes on a command line"
        );
        assert!(joined.contains("--ro-bind-try /etc/ssl /etc/ssl"));
        assert!(joined.contains("--bind /state/research-egress.sock /run/subfloor/egress.sock"));
        assert!(joined.contains("--ro-bind /opt/claude/2.1.353 /opt/claude/2.1.353"));
        assert!(joined.contains("--bind /home/someone/.claude /home/someone/.claude"));
        assert!(joined.contains(&format!(
            "--ro-bind {} /workspace --chdir /workspace",
            workspace.display()
        )));
        assert!(joined.contains("/passwd /etc/passwd"));
        let entry = a.iter().rposition(|x| x == "/h/forward").unwrap();
        let tail = &a[entry - 1..];
        assert_eq!(
            tail,
            [
                "--",
                "/h/forward",
                "opencode-forward",
                "4320=/run/subfloor/egress.sock",
                "--",
                "/opt/claude/2.1.353",
                "--print",
                "--tools",
                "WebSearch,WebFetch"
            ]
        );
        // The key proxy is not reachable from a research sandbox.
        assert!(!joined.contains("proxy.sock") && !joined.contains("4319"));
        let env: Vec<(String, String)> = cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_owned(), v?.to_str()?.to_owned())))
            .collect();
        let get = |k: &str| {
            env.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        let url = format!("http://sf:{token}@127.0.0.1:4320");
        for key in ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"] {
            assert_eq!(get(key), Some(url.as_str()), "{key}");
        }
        assert_eq!(get("HOME"), Some("/home/someone"));
        assert_eq!(get("NO_PROXY"), None);
        assert!(
            env.iter()
                .all(|(k, _)| !k.starts_with("SF_") && k != "SSH_AUTH_SOCK"),
            "{env:?}"
        );
        let passwd = fs::read_to_string(dir.path().join("passwd")).unwrap();
        assert!(passwd.starts_with("subfloor:x:") && passwd.ends_with(":/home/someone:/bin/sh\n"));
    }
}
