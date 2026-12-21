//! Built-in setup checks run through the same sandbox and pack setup as a
//! local verification. Only the empty scratch directory is mounted writable.
//! The private PID namespace and tmpfs also cover cancellation and timeouts.
use super::{check_dev, process};
use anyhow::{Context, Result, bail, ensure};

pub(super) async fn test(pack: &str) -> Result<Option<String>> {
    let script = match pack {
        "linux" => {
            r#"
test "$(uname -s)" = Linux
git -C /tmp init -q smoke
test "$(git -C /tmp/smoke rev-parse --is-inside-work-tree)" = true
version=$(git --version)
printf 'observed %s\n' "$version"
"#
        }
        "postgres" => {
            r#"
test "$(psql -XqAt -v ON_ERROR_STOP=1 -c 'CREATE TEMP TABLE smoke(n int); INSERT INTO smoke VALUES (42); SELECT n FROM smoke')" = 42
version=$(psql -XAt -v ON_ERROR_STOP=1 -c 'SHOW server_version')
pg_ctl -D "$PGHOST/data" -m fast -w -t 5 stop >/dev/null
trap - EXIT
printf 'observed PostgreSQL %s\n' "${version%% *}"
"#
        }
        "pm2" => {
            r#"
mkdir -m 700 "$PM2_HOME"
trap 'pm2 kill >/dev/null 2>&1 || true' EXIT
echo "require('fs').writeFileSync('/tmp/result',String(6*7))" > /tmp/smoke.js
pm2 start /tmp/smoke.js --no-autorestart >/dev/null
for i in 1 2 3 4 5; do
    test -s /tmp/result && break
    sleep 1
done
test "$(cat /tmp/result)" = 42
version=$(pm2 --version)
version=$(printf '%s\n' "$version" | tail -1)
node=$(node --version)
pm2 kill >/dev/null
trap - EXIT
printf 'observed PM2 %s / Node %s\n' "$version" "$node"
"#
        }
        // Chrome's shared libraries, read with ldd. No browser is started.
        "browser" => {
            r#"
test -x "$SF_CHROME"
for f in "$SF_CHROME" "$PLAYWRIGHT_BROWSERS_PATH"/chromium_headless_shell-*/*/chrome-headless-shell; do
    test -e "$f" || continue
    if ldd "$f" 2>/dev/null | grep -q 'not found'; then echo missing; exit 3; fi
done
echo 'observed ok'
"#
        }
        _ => bail!("Unsupported local setup test"),
    };
    let tmp = process::scratch()?;
    std::fs::write(tmp.path().join(".git"), "")?;
    let (passed, log) = check_dev(tmp.path(), script, &[pack.into()]).await?;
    if !passed {
        return Ok(None);
    }
    let observed = log
        .lines()
        .find_map(|s| s.strip_prefix("observed "))
        .context("Missing version from local setup test")?;
    if pack == "browser" {
        let p = crate::components::browser::local().context("Missing browsers")?;
        ensure!(observed == "ok", "Unexpected browser test result");
        return Ok(Some(format!(
            "Playwright {} / Chrome {}",
            p.version, p.chrome_version
        )));
    }
    Ok(Some(observed.into()))
}

// Only version fields cross project boundaries. Reject logs, paths, extra
// text and receipts for a different product or Revit installation.
pub(super) fn version(value: &str) -> bool {
    value
        .split('.')
        .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn valid_observation(pack: &str, s: &str, year: &str) -> bool {
    if s.len() > 160 {
        return false;
    }
    match (pack, s.split(' ').collect::<Vec<_>>().as_slice()) {
        ("linux", ["git", "version", git]) => version(git),
        ("postgres", ["PostgreSQL", db]) => version(db),
        ("pm2", ["PM2", pm, "/", "Node", node]) => {
            version(pm) && node.strip_prefix('v').is_some_and(version)
        }
        ("windows", ["PowerShell", shell, "/", "Git", git]) => {
            version(shell) && version(&git.replace(".windows.", "."))
        }
        // v2 also names the installed desktop control, when there is one.
        (
            "windows",
            [
                "PowerShell",
                shell,
                "/",
                "Git",
                git,
                "/",
                "dos-win-mcp",
                desktop,
            ],
        ) => {
            version(shell)
                && version(&git.replace(".windows.", "."))
                && crate::components::catalog::Version::parse(desktop).is_some()
        }
        ("macos", ["Xcode", "tools", "/", "Apple", "clang", clang]) => version(clang),
        ("browser", ["Playwright", playwright, "/", "Chrome", chrome]) => {
            crate::components::catalog::Version::parse(playwright).is_some()
                && crate::components::catalog::dotted(chrome)
        }
        ("revit", ["Revit", found, build, "/", ".NET", "SDK", sdk]) => {
            super::dev::valid_year(found)
                && (year.is_empty() || *found == year)
                && build
                    .strip_prefix('(')
                    .and_then(|v| v.strip_suffix(')'))
                    .is_some_and(version)
                && version(sdk)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_observed_versions_can_be_shared() {
        let revit = "Revit 2025 (25.1.0.23) / .NET SDK 8.0.100";
        assert!(valid_observation("revit", revit, "2025"));
        assert!(!valid_observation("revit", revit, "2024"));
        assert!(valid_observation(
            "windows",
            "PowerShell 7.5.0 / Git 2.50.0.windows.1",
            ""
        ));
        assert!(valid_observation(
            "windows",
            "PowerShell 7.5.0 / Git 2.50.0.windows.1 / dos-win-mcp 0.5.0",
            ""
        ));
        assert!(!valid_observation(
            "windows",
            "PowerShell 7.5.0 / Git 2.50.0.windows.1 / dos-win-mcp 0.5.0-rc.1",
            ""
        ));
        assert!(!valid_observation(
            "windows",
            "PowerShell 7.5.0 / Git 2.50.0.windows.1 / other 0.5.0",
            ""
        ));
        assert!(valid_observation(
            "macos",
            "Xcode tools / Apple clang 16.0.0",
            ""
        ));
        assert!(!valid_observation("pm2", "PM2  / Node v24.22.3", ""));
        assert!(valid_observation(
            "browser",
            "Playwright 1.57.0 / Chrome 143.0.7499.4",
            ""
        ));
        assert!(!valid_observation(
            "browser",
            "Playwright 1.57.0-beta / Chrome 143.0.7499.4",
            ""
        ));
        assert!(!valid_observation(
            "browser",
            "Playwright 1.57.0 / Chrome libnss3.so => not found",
            ""
        ));
        assert!(!valid_observation(
            "postgres",
            "PostgreSQL 18.7\nprivate",
            ""
        ));
    }
}
