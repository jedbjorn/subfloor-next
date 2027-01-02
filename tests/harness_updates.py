"""Only the two ELF fixtures built below may receive update in this suite."""
import json
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import platform
import shutil
import subprocess
import time
import uuid
from waiting import until

# Use a compiled stand-in so we exercise the production ELF / symlink checks
# and Bubblewrap without relaxing either for testing. All mutations stay in
# the disposable HOME. Only normal session traffic goes to the existing fakes.
SOURCE = r"""
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <assert.h>
#include <sys/stat.h>

#define BASE HOME "/.codex/packages/standalone"
#define VERSIONS HOME "/.local/share/claude/versions"
#define BIN HOME "/.local/bin"
#define SECOND BASE "/releases/0.179.0-" ARCH "-unknown-linux-musl"

static int mode(int codex, const char *want) {
    FILE *f=fopen(codex ? BIN "/codex-mode":BIN "/claude-mode","r");
    char buf[64]={0};
    if (f) { (void)fgets(buf,sizeof buf,f); fclose(f); }
    return strcmp(buf,want)==0;
}

int main(int argc, char **argv) {
    assert(argc>=2);
    char path[2048]={0};
    assert(readlink("/proc/self/exe",path,sizeof path-1)>0);
    int codex = strstr(path,BASE "/releases/") == path;
    assert(codex || strstr(path,VERSIONS "/")==path);
    int second = strstr(path,SECOND "/") != NULL || strstr(path,"/2.1.354")!=NULL;
    assert(!getenv("SF_STATE") && !getenv("SF_DATABASE_URL") && !getenv("PRIVATE_TEST"));
    if (!strcmp(argv[1],"update") || !strcmp(argv[1],"--version")
        || (!strcmp(argv[1],"--help") && !getenv("CODEX_HOME") && strcmp(getenv("HOME"),HOME))) {
        struct stat ns;
        assert(!stat("/proc/self/ns/net",&ns) && ns.st_ino != PARENT_NET);
        assert(access(HOME "/calculator/.test-repository", F_OK) == -1);
        assert(access(HOME "/state/postgres", F_OK) == -1);
        assert(access("/etc/resolv.conf", F_OK) == -1);
    }
    if (!strcmp(argv[1],"--version")) {
        assert(argc==2 && !getenv("CODEX_HOME"));
        puts(codex ? (second?"codex-cli 0.179.0":"codex-cli 0.178.0") :
                     (second?"2.1.354 (Claude Code)":"2.1.353 (Claude Code)"));
        return 0;
    }
    if (!strcmp(argv[1],"--help")) {
        assert(argc==2);
        if (strstr(path,"0.180.0-")) return 1;
        puts(codex?"  app-server  Run the app server\n  features  Feature flags\n  update  Update Codex":
             "  update|upgrade  Check for updates\n"
             "--print --verbose --input-format --replay-user-messages --output-format stream-json "
             "--restricted --safe-mode --resume --disable-slash-commands --strict-mcp-config "
             "--tools --permission-prompts --permission-mode --settings --no-chrome --model --effort");
        return 0;
    }
    if (!strcmp(argv[1],"update")) {
        char cwd[2048]={0};
        assert(argc==2 && !strcmp(getenv("HOME"),HOME));
        assert(strstr(getcwd(cwd,sizeof cwd),HOME "/state/runner-scratch/work-")==cwd);
        assert(!getenv("CODEX_HOME") && !strcmp(getenv("PATH"),"/usr/bin:/bin"));
        assert(getchar()==EOF);
        FILE *calls=fopen(codex ? BIN "/codex-calls" : BIN "/claude-calls","a");
        assert(calls);
        fputs("update\n",calls);
        fclose(calls);
        while (mode(codex,"hold")) usleep(30000);
        fprintf(stderr,"PRIVATE_UPDATER_ERROR\n");
        puts("PRIVATE_UPDATER_OUTPUT");
        if (mode(codex,"fail")) return 42;
        if (mode(codex,"change") || mode(codex,"incompatible")) {
            const char *link=codex ? BASE "/current": BIN "/claude";
            const char *next=codex ? (mode(codex,"incompatible") ?
                BASE "/releases/0.180.0-" ARCH "-unknown-linux-musl": SECOND) : VERSIONS "/2.1.354";
            if (unlink(link) || symlink(next,link)) return 3;
        }
        return 0;
    }
    if (!strcmp(argv[1],"external")) { sleep(30); return 0; }
    assert(!strcmp(argv[1],"login") || !strcmp(argv[1],"auth") || !strcmp(argv[1],"features")
           || !strcmp(argv[1],"app-server") || !strcmp(argv[1],"--print"));
    if (codex && mode(1,"probe") && !strcmp(argv[1],"login")) {
        fclose(fopen(HOME "/probe-started","w"));
        while (mode(1,"probe")) usleep(30000);
    }
    argv[0]=codex ? FIXTURES "/fixture-codex": FIXTURES "/fixture-claude";
    execv(argv[0],argv);
    return 127;
}
"""


def install(h, ui=False):
    home = Path(h.tmp)
    if (home.resolve() != home or home != Path(h.env["HOME"]) or
            not home.name.startswith("subfloor-") or home.stat().st_mode & 0o077):
        raise RuntimeError("A private disposable test home is required")
    binary = home / "stand-in"
    subprocess.run(["/usr/bin/cc", "-x", "c", "-", "-o", str(binary),
                    f'-DPARENT_NET={Path("/proc/self/ns/net").stat().st_ino}ULL',
                    f'-DHOME="{home}"', f'-DARCH="{platform.machine()}"',
                    f'-DFIXTURES="{h.ROOT}/tests"'], check=True, text=True, input=SOURCE,
                   cwd=home, env={"PATH":"/usr/bin:/bin","HOME":h.tmp,"TMPDIR":h.tmp})
    launchers = home/".local/bin"
    launchers.mkdir(mode=0o700,parents=True)
    root = home/".codex/packages/standalone"
    for minor in range(178,181):
        release = root/"releases"/f"0.{minor}.0-{platform.machine()}-unknown-linux-musl"
        (release/"bin").mkdir(parents=True)
        shutil.copy(binary, release/"bin/codex")
        if minor == 178:
            (root/"current").symlink_to(release)
    (launchers/"codex").symlink_to(root/"current/bin/codex")
    versions = home/".local/share/claude/versions"
    versions.mkdir(parents=True)
    for version in ("2.1.353","2.1.354"):
        shutil.copy(binary, versions/version)
    (launchers/"claude").symlink_to(versions/"2.1.353")
    for provider in ("codex","claude"):
        path = launchers/provider
        if not path.resolve().is_relative_to(home) or path.read_bytes() != binary.read_bytes():
            raise RuntimeError("Non-fixture CLI refused")
        h.env["SF_"+provider.upper()] = str(path)
        (home/(provider+"-mode")).symlink_to(launchers/(provider+"-mode"))
    h.env["PRIVATE_TEST"] = "PRIVATE_UPDATER_ENV"
    h.env["SF_HARNESS_UPDATES_OFFLINE"] = "1"
    if ui:
        h.env["SF_ALLOW_HARNESS_UPDATES"] = "codex"


def exercise(h, project, fresh):
    api = h.request
    url = "harness-updates"
    home = Path(h.tmp)
    mode = home/"codex-mode"
    calls = home/".local/bin/codex-calls"
    codex = home/".local/bin/codex"
    def count():
        return len(calls.read_text().splitlines()) if calls.exists() else 0
    def row(provider="codex"):
        return next(r for r in api(url)["providers"] if r["provider"] == provider)
    def intent(action, provider="codex"):
        return dict(provider=provider,action=action,revision=row(provider)["revision"])
    def wait(state, provider="codex", n=None):
        return until(lambda: (record := row(provider))["state"] == state and (n is None or count() == n) and record,
                     lambda: (state, row(provider), count()))
    assert not row()["allowed"] and not row("claude")["allowed"] and count()==0
    disabled = intent("update")
    api(url, disabled, status=403)
    for actor in (h.USER, h.OWNER):
        api(url, remote=actor,status=403)
        api(url, disabled, remote=actor,status=403)
    h.stop()
    h.env["SF_ALLOW_HARNESS_UPDATES"] = "codex,claude"
    h.launch()
    assert row()["eligible"] and row("claude")["eligible"]
    api(url,disabled,status=409)
    api(url,{**intent("update"),"provider":"opencode"},status=400)
    api(url,{**intent("update"),"argv":["update"]},status=422,raw=True)
    rev = h.cli("harness-updates")["providers"][0]["revision"]
    h.cli("harness-updates","check","codex","--revision",rev)
    assert wait("checked")["version"] == "0.178.0" and count()==0
    print("✓ Private native checks, host opt-in and local owner enforcement", flush=True)

    mode.write_text("probe")
    with ThreadPoolExecutor(max_workers=1) as pool:
        probe = pool.submit(api,"connections")
        until(lambda: (home/"probe-started").exists())
        assert (home/"probe-started").exists()
        api(url,intent("update"))
        time.sleep(.2)
        assert row()["state"]=="requested" and count()==0
        api(url,intent("cancel"))
        mode.write_text("unchanged")
        assert probe.result()["codex"]=="connected"

    job = api(f"projects/{project['id']}/jobs", {
        "label":"Inert check","argv":["sleep","20"],"timeout":25,"request_key":str(uuid.uuid4())})
    until(lambda: api(f"jobs/{job['id']}")["state"]=="running")
    assert api(f"jobs/{job['id']}")["state"]=="running"
    api(url,intent("update"))
    time.sleep(.2)
    assert row()["state"]=="requested" and count()==0
    api(url,intent("cancel"))
    api(f"jobs/{job['id']}/kill",{})
    external = subprocess.Popen([str(codex),"external"],cwd=home,env={"HOME":h.tmp,"PATH":"/usr/bin:/bin"})
    try:
        api(url,intent("update"))
        assert "external" in wait("failed")["detail"] and count()==0
    finally:
        external.terminate()
        external.wait(timeout=5)
    print("✓ Login probe, visible background work and observed external CLI prevent updates",flush=True)

    api("models/refresh",{})
    api(url,intent("update"))
    assert wait("unchanged", n=1)["version"]=="0.178.0"
    assert h.sql("SELECT codex_cache IS NOT NULL FROM operators WHERE login='local'")=="t"
    (home/"claude-mode").write_text("change")
    api(url,intent("update","claude"))
    assert wait("changed","claude")["version"]=="2.1.354"
    print("✓ Native unchanged and observed change in offline fixture",flush=True)

    # Claude Code replaces its own launcher in the background. The changed
    # fingerprint must trigger the same version check an operator would run.
    claude = home/".local/bin/claude"
    other = home/".local/share/claude/versions"/("2.1.353" if claude.readlink().name == "2.1.354" else "2.1.354")
    before = row("claude")
    claude.unlink()
    claude.symlink_to(other)
    checked = wait("checked","claude")
    assert checked["automatic"] and checked["version"]==other.name and not checked["blocked"]
    assert checked["revision"]!=before["revision"] and checked["eligible"]
    print("✓ A self-updated Claude launcher is re-checked automatically when idle",flush=True)

    def ask(p, text, **extra):
        return api(f"projects/{p['id']}/runs", {"kind":"ask","prompt":text,
            "selection":{"provider":"codex","workload":"question","model":"first"}, **extra})
    def finish(turn):
        api(f"runs/{turn['id']}/steer", h.update("finish now"))
        assert h.wait_for(turn, "complete")["inputs"][0]["status"] == "accepted"

    (home/"fresh/.test-repository").write_text("Subfloor integration test")
    first = ask(project, "Long running")
    h.await_input(first)
    mode.write_text("hold")
    queued = intent("update")
    api(url,queued)
    api(url,queued)
    assert row()["state"] == "requested" and api(url)["busy"]
    api(url,intent("update"),status=409)
    second = ask(fresh, "Long running")
    finish(first)
    h.await_input(second)
    assert row()["state"] == "requested" and count()==1
    api("models/refresh",{})
    assert h.sql("SELECT codex_cache IS NOT NULL FROM operators WHERE login='local'")=="t"
    windows = h.sql("SELECT count(*) FROM rate_windows")
    projects = h.sql("SELECT id,name,verify FROM projects ORDER BY id")
    finish(second)
    wait("running",n=2)
    api(url,intent("cancel"),status=409)
    api("models/refresh",{},status=409)
    api("connections/open",{"service":"codex"},status=409)
    assert api("connections")["codex"] == "unavailable"
    after = ask(project,"require resume",conversation_id=first["conversation_id"])
    h.wait_for(after,"queued")
    mode.write_text("change")
    updated = wait("changed")
    assert updated["previous"]=="0.178.0" and updated["version"]=="0.179.0"
    assert h.wait_for(after,"complete")["context_stats"]["resumed"]
    api(url,queued)
    assert count()==2 and row()["state"]=="changed"
    assert h.sql("SELECT codex_cache IS NULL FROM operators WHERE login='local'")=="t"
    assert h.sql("SELECT count(*) FROM rate_windows")==windows
    assert h.sql("SELECT id,name,verify FROM projects ORDER BY id")==projects
    print("✓ Live steering, two projects, queue priority, simultaneous submit, one native update and preserved resume",flush=True)

    def pause(value):
        h.sql(f"UPDATE machine_maintenance SET paused={value} WHERE machine_id='00000000-0000-0000-0000-000000000001'")
    pause(True)
    api(url,intent("update"))
    assert api(url)["paused"]
    cancelled = intent("cancel")
    api(url,cancelled)
    api(url,cancelled)
    assert row()["state"]=="cancelled" and count()==2
    mode.write_text("fail")
    pause(False)
    api(url,intent("update"))
    failed = wait("failed",n=3)
    assert failed["version"]=="0.179.0" and not failed["blocked"]
    assert "PRIVATE_UPDATER" not in json.dumps(api(url)) + h.sql("SELECT to_jsonb(h) FROM harness_updates h")
    print("✓ Pause, cancellation and private failure with verified surviving CLI",flush=True)

    stale = intent("update")
    old_target = codex.readlink()
    codex.unlink()
    codex.symlink_to(old_target)
    api(url,stale,status=409)
    assert row()["blocked"]
    api(url,intent("update"),status=409)
    api(url,intent("check"))
    wait("checked")
    pause(True)
    api(url,intent("update"))
    codex.unlink()
    codex.symlink_to(home/"stand-in")
    assert not row()["eligible"]
    pause(False)
    assert wait("failed")["blocked"] and count()==3
    codex.unlink()
    codex.symlink_to(old_target)
    codex.chmod(0o775)
    assert not row()["eligible"]
    codex.chmod(0o755)
    api(url,intent("check"))
    wait("checked")
    print("✓ Renamed launcher, changed installation during queue and writable binary refused",flush=True)

    mode.write_text("incompatible")
    api(url,intent("update"))
    assert wait("unknown",n=4)["blocked"]
    failed = h.wait_for(ask(project,"Do not run"),"failed")
    assert "Connections" in failed["progress"]
    current = home/".codex/packages/standalone/current"
    current.unlink()
    current.symlink_to(current.parent/"releases"/f"0.179.0-{platform.machine()}-unknown-linux-musl")
    example_job = api(f"projects/{project['id']}/jobs", {
        "label":"Example check","argv":["sleep","20"],"timeout":25,"request_key":str(uuid.uuid4())})
    until(lambda: api(f"jobs/{example_job['id']}")["state"]=="running")
    api(url,intent("check"))
    example_lead = {"provider":"codex","workload":"medium","model":"first"}
    example_build = api(f"projects/{project['id']}/runs", {"kind":"build","prompt":"Fix addition.",
        "selection":example_lead,"reviewer":example_lead})
    until(lambda: h.sql(f"SELECT held FROM runs WHERE parent_run='{example_build['id']}' AND status='queued'")
          == "Waiting for the Codex update")
    assert row()["state"]=="requested"
    api(f"runs/{example_build['id']}/cancel", {})
    h.wait_for(example_build,"cancelled")
    api(f"jobs/{example_job['id']}/kill",{})
    wait("checked")
    mode.write_text("hold")
    crash = intent("update")
    api(url,crash)
    wait("running",n=5)
    h.daemon.kill()
    h.daemon.wait(timeout=10)
    mode.write_text("unchanged")
    h.env["SF_STARTUP_HARNESS_UPDATES"] = "codex"
    h.launch()
    api(url,crash)
    recovered = wait("unknown")
    assert recovered["blocked"] and recovered["version"] is None and count()==5
    api(url,intent("check"))
    wait("checked")
    h.stop()
    h.launch()
    assert row()["state"]=="checked" and count()==5
    h.sql("UPDATE harness_updates SET at=now()-interval '25 hours' WHERE provider='codex'")
    h.stop()
    h.launch()
    assert wait("unchanged",n=6)["automatic"]
    h.stop()
    h.launch()
    assert row()["state"]=="unchanged" and count()==6
    pause(True)
    api(url,intent("update"))
    h.stop()
    h.env.pop("SF_ALLOW_HARNESS_UPDATES")
    h.launch()
    assert row()["state"]=="cancelled" and not row()["startup"] and count()==6
    print("✓ Unverified install blocked, crash without replay, opt-in idle restart, throttle and opt-out",flush=True)
