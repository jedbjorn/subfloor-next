"""The runner's component operation in-process: request validation, the exact
Windows setup command line, and every refusal. Via integration.py --components.
No Windows program runs: the runner's execute is replaced by a recorder."""
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import socket
import sys
import tempfile
from unittest.mock import patch
import uuid

SIGNER = "AnJ Arch-Tech LLC"


def exercise(root):
    G = runpy.run_path(str(root / "scripts/subfloor-dev-runner"))["main"].__globals__
    setup_arguments, component_request = G["setup_arguments"], G["component_request"]

    # The quiet install, exactly; a port only as a number.
    win = Path("C:/Users/dev/candidate-x")
    assert setup_arguments(win / "dos-win-mcp-setup.exe", win / "setup.log") == [
        str(win / "dos-win-mcp-setup.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/MODE=quiet",
        "/LOG=" + str(win / "setup.log")]
    assert setup_arguments(win / "s.exe", win / "l", 9123)[-1] == "/PORT=9123"
    for bad in ("9123 /DIR=C:\\x", "x"):
        try:
            setup_arguments(win / "s.exe", win / "l", bad)
        except ValueError:
            continue
        raise AssertionError(bad)

    good = dict(protocol=1, operation="component", machine=str(uuid.uuid4()), id="dos-win-mcp",
                version="0.5.0", sha256="a" * 64, size=10, signer=SIGNER)
    with patch.dict(G, SYSTEM="windows"):
        component_request(good)
        for change in [dict(id="other"), dict(version="0.5"), dict(version="0.5.0 /DIR=C:\\x"),
                       dict(version="05.0.0"), dict(version=5), dict(sha256="A" * 64), dict(sha256="a" * 63),
                       dict(size=0), dict(size=True), dict(size="10"), dict(size=2 ** 40),
                       dict(signer='AnJ" /x'), dict(signer=""), dict(signer="x" * 101), dict(extra=1)]:
            try:
                component_request(dict(good, **change))
            except (ValueError, TypeError):
                continue
            raise AssertionError(change)
    for system in ("linux", "macos"):
        with patch.dict(G, SYSTEM=system):
            try:
                component_request(good)
            except ValueError:
                continue
            raise AssertionError(system)

    with tempfile.TemporaryDirectory(prefix="components-runner-") as tmp:
        local = Path(tmp) / "Local"
        record = local / "dos-win-mcp" / "install.json"
        ran = []

        def install(payload, *, sha=None, size=None, signature=(0, f"Valid\r\n{SIGNER}\r\n"), code=0, log=""):
            work = Path(tempfile.mkdtemp(dir=tmp))
            data = payload if isinstance(payload, bytes) else payload[0]
            request = dict(good, sha256=sha or hashlib.sha256(data).hexdigest(), size=size or len(data))
            ran.clear()

            def execute(command, cwd, env, *, stdin=None, limit=32768, timeout=900):
                ran.append(command)
                assert cwd == work and env["TEMP"] == str(work) and "SECRET" not in env
                if command[0] == "pwsh":
                    assert env["SF_COMPONENT"] == str(work / "dos-win-mcp-setup.exe")
                    assert (work / "dos-win-mcp-setup.exe").read_bytes() == data
                    return signature
                if command[0].endswith("dos-win-mcp-setup.exe"):
                    if log:
                        (work / "setup.log").write_text(log)
                    if code == 0:
                        record.parent.mkdir(parents=True, exist_ok=True)
                        record.write_text(json.dumps({"mode": "quiet", "version": "0.5.0"}))
                        python = local / "Programs/dos-win-mcp/python/python.exe"
                        python.parent.mkdir(parents=True, exist_ok=True)
                        python.touch()
                    return code, "private output"
                return 0, json.dumps({"state": "running", "elevated": False})

            stream = io.TextIOWrapper(io.BytesIO(payload if isinstance(payload, bytes) else b"".join(payload)))
            with patch.dict(G, SYSTEM="windows", SHELL="pwsh", execute=execute), \
                    patch.object(sys, "stdin", stream), \
                    patch.dict(os.environ, {"LOCALAPPDATA": str(local), "SECRET": "x"}):
                return G["install_component"](request, work)

        body = b"MZ installer bytes"
        assert install(body, size=len(body) + 1)["outcome"] == "failed" and not ran
        assert install((body, b"extra"), size=len(body))["outcome"] == "failed" and not ran
        assert install(body, sha="0" * 64)["outcome"] == "checksum" and not ran
        for signature in [(0, "Valid\r\nSomeone Else\r\n"), (0, "NotSigned\r\n"), (0, "HashMismatch\r\n" + SIGNER),
                          (1, f"Valid\r\n{SIGNER}\r\n"), (0, f"Valid\r\n{SIGNER}\r\nextra\r\n")]:
            result = install(body, signature=signature)
            assert result["outcome"] == "signer" and len(ran) == 1, (signature, result)
        busy = install(body, code=7)
        assert busy["outcome"] == "busy" and "error" not in busy
        failed = install(body, code=9, log="one\nERROR: Could not start the service.\nERROR: second\n")
        assert failed["outcome"] == "failed" and failed["error"] == "ERROR: Could not start the service."
        assert install(body, code=2)["error"] == "setup exit 2"
        done = install(body)
        assert done == dict(id="dos-win-mcp", version="0.5.0", outcome="installed", installed_version="0.5.0",
                            desktop="ready", elevated=False), done
        setup = ran[1]
        assert setup[1:5] == ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/MODE=quiet"] and len(setup) == 6
        # Status runs the installed Python directly, never a shell or .cmd.
        assert ran[2][1:] == ["-I", "-B", "-m", "dos_win_mcp", "service", "status", "--json"]
        assert ran[2][0] == str(local / "Programs/dos-win-mcp/python/python.exe") and len(ran) == 3

        # A first install picks another port only when the default one is taken.
        record.unlink()
        with socket.socket() as taken:
            taken.bind(("127.0.0.1", 0))
            taken.listen()
            with patch.dict(G, DESKTOP_PORT=taken.getsockname()[1]):
                port = G["spare_port"]()
                assert port and port != taken.getsockname()[1]
                install(body)
                assert ran[1][-1].startswith("/PORT=")
                install(body)
                assert not ran[1][-1].startswith("/PORT="), "an existing install keeps its port"
    print("✓ Runner component requests, refusals and the quiet setup command line", flush=True)


if __name__ == "__main__":
    exercise(Path(__file__).resolve().parents[1])
