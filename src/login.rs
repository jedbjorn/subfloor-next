//! Launch the original sign-in program on this computer. Credentials, codes
//! and browser callbacks stay with the program and are never relayed by HTTP.
use std::{
    env, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn program(var: &str, default: &str) -> PathBuf {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| default.into())
}

pub fn terminal(
    executable: &Path,
    args: &[&str],
    permit: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
) -> io::Result<()> {
    let custom = env::var_os("SF_TERMINAL").map(PathBuf::from);
    let mut launcher = if let Some(program) = custom.filter(|p| p.is_absolute()) {
        Command::new(program)
    } else {
        let options: &[(&str, &[&str])] = &[
            ("/usr/bin/xdg-terminal-exec", &["--"]),
            ("/usr/bin/konsole", &["--separate", "--noclose", "-e"]),
            ("/usr/bin/gnome-terminal", &["--"]),
            ("/usr/bin/kitty", &["--hold"]),
            ("/usr/bin/alacritty", &["--hold", "-e"]),
            ("/usr/bin/xfce4-terminal", &["--hold", "-x"]),
            ("/usr/bin/foot", &["--hold"]),
            ("/usr/bin/xterm", &["-hold", "-e"]),
        ];
        let Some((path, flags)) = options.iter().find(|(path, _)| {
            Path::new(path).is_file()
                && (env::var_os("DISPLAY").is_some() || env::var_os("WAYLAND_DISPLAY").is_some())
        }) else {
            return Err(io::Error::other("No graphical terminal available"));
        };
        let mut command = Command::new(path);
        command.args(*flags);
        command
    };
    launcher.env_clear().current_dir("/");
    for key in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "XDG_CURRENT_DESKTOP",
        "XDG_RUNTIME_DIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_DIRS",
        "DBUS_SESSION_BUS_ADDRESS",
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "PATH",
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "GH_CONFIG_DIR",
    ] {
        if let Some(value) = env::var_os(key) {
            launcher.env(key, value);
        }
    }
    let mut child = launcher
        .arg(executable)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
        drop(permit);
    });
    Ok(())
}
