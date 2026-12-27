use super::Fingerprint;

/// Only repair an observed Linux display manager. Generic service aliases,
/// other desktops and headless guests keep the ordinary readiness path.
pub(super) fn needed(
    facts: &Fingerprint,
    managed: bool,
    previous: Option<&str>,
) -> Result<bool, &'static str> {
    let has = |group: &str, item: &str| facts.get(group).is_some_and(|set| set.contains(item));
    if has("access", "desktop") || has("access", "headless") || !has("os", "init=systemd") {
        return Ok(false);
    }
    if managed {
        return Err(
            "Automatic desktop login is missing from this managed guest. Configure it for the box account in the clean image and verify the session after reset.",
        );
    }
    if !["gdm", "gdm3", "sddm", "lightdm"]
        .iter()
        .any(|name| has("unit", &format!("{name}.service running")))
    {
        return Ok(false);
    }
    if previous.is_some_and(|outcome| outcome != "refused") {
        return Err(
            "Automatic desktop login is still unavailable. Check the display manager, desktop session and login policy for the box account.",
        );
    }
    Ok(true)
}

/// Report only the fixed outcomes of the host script, never guest output.
pub(super) fn failure(code: i32) -> Option<&'static str> {
    Some(match code {
        70 => {
            "Automatic desktop login needs Python 3 and a dedicated non-root box account with unattended sudo."
        }
        71 => {
            "Automatic desktop login needs a running GDM, LightDM or SDDM service and working systemd session information."
        }
        72 => {
            "The display manager was left alone because a graphical session is in use. Recheck automatic desktop login after sign-out."
        }
        73 => {
            "Automatic desktop login needs an installed desktop session. If SDDM has several, select one in its Autologin section."
        }
        74 => {
            "The host could not safely set automatic desktop login. Check the display manager configuration and its ownership."
        }
        75 => {
            "The display manager did not start an automatic desktop login for the box account. Check its session and login policy."
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    #[test]
    fn only_a_known_rolling_display_manager_needs_repair() {
        let mut fp = Fingerprint::new();
        fp.entry("os".into())
            .or_default()
            .insert("init=systemd".into());
        let access = |fp: &mut Fingerprint, flag: &str| {
            fp.insert("access".into(), [flag.to_owned()].into());
        };
        access(&mut fp, "admin");
        fp.entry("unit".into())
            .or_default()
            .insert("display-manager.service enabled".into());
        assert_eq!(needed(&fp, false, None), Ok(false));
        fp.get_mut("unit")
            .unwrap()
            .insert("gdm.service running".into());
        assert!(needed(&fp, true, None).unwrap_err().contains("clean image"));
        assert_eq!(needed(&fp, false, None), Ok(true));
        assert!(needed(&fp, false, Some("exited")).is_err());
        for flag in ["headless", "desktop"] {
            access(&mut fp, flag);
            assert_eq!(needed(&fp, false, None), Ok(false));
            assert_eq!(needed(&fp, true, None), Ok(false));
        }
    }

    #[test]
    fn isolated_login_managers_and_conflicting_sessions() {
        let mut child = Command::new("python3")
            .args(["-B", "tests/testbox_desktop.py"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(super::super::SCRIPT)
            .unwrap();
        assert!(child.wait().unwrap().success());
    }
}
