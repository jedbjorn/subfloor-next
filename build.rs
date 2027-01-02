fn main() {
    // sqlx::migrate! tracks known files, but a new migration must also trigger a rebuild.
    println!("cargo:rerun-if-changed=migrations");
    let runner = "scripts/subfloor-dev-runner";
    let start = "src/runner/remote/start.ps1";
    let wrapper = "src/runner/remote/run.ps1";
    let helper = "scripts/windows-command.ps1";
    for path in [runner, start, wrapper, helper] {
        println!("cargo:rerun-if-changed={path}");
    }
    let mut source = std::fs::read_to_string(runner).expect("paired runner source");
    for (name, path) in [
        ("WINDOWS_START", start),
        ("WINDOWS_WRAPPER", wrapper),
        ("WINDOWS_HELPER", helper),
    ] {
        let script = std::fs::read_to_string(path).expect("Windows command script");
        assert!(!script.contains("\"\"\""));
        source = source.replace(
            &format!("{name} = None"),
            &format!("{name} = r\"\"\"{script}\"\"\""),
        );
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out.join("subfloor-dev-runner"), source).expect("bundle paired runner");
}
