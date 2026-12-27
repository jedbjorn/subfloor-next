"""Browser fixtures for integration.py --bridge-ui. Only the disposable dev runner is paired."""
import json
import os
import subprocess
import testbox


def exercise(h, project, fresh):
    pid, other = project["id"], fresh["id"]
    h.request(f"projects/{other}", {**fresh, "name": "Invoices"})
    previous = h.wait_for(h.cli("run", pid, "build", "Verify private baseline"), "verified")

    def machine(name, address):
        return h.cli("env", "register", other, "--platform", "linux",
                     "--name", name, "--address", address, "--runner", "runner-fixture" if address == "linux-dev" else address)["id"]

    vm = machine("Shared Linux", "linux-dev")
    spare = machine("Build lab", "build-lab")
    paused = machine("Tooling VM", "tooling")
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", vm], check=True,
                   env={"PATH": os.environ["PATH"], "HOME": str(h.state / "dev-home")})
    assert h.cli("machine", "check", project["machine_id"])["observation"]["runner"]
    missing = h.cli("machine", "check", vm)["observation"]
    assert not missing["runner"] and "identity" in missing["detail"], missing
    # As in bridge.py, compare historical observations while this target
    # is private. A live shared guest cannot be offered as a private machine.
    historical = json.dumps({"available": True, "runner": True, "tools": ["linux"]})
    h.sql(f"UPDATE dev_machines SET observation='{historical}',checked_at=now() WHERE id='{vm}'")
    h.cli("env", "configure", other, vm, "--revision", "1", "--pack", "linux", "--activate",
          "--verify", "echo private-other", "--live-drive", "echo private-scenario")
    h.cli("machine", "pause", paused, "--revision", "1", "--pause-revision", "1",
          "--note", "Installing the toolchain")

    # Two synthetic runner readings and an assignment keep the comparison deterministic.
    h.sql(f"""UPDATE dev_machines SET checked_at=now(),
                observation=jsonb_set((SELECT observation FROM dev_machines WHERE id='{vm}'),
                '{{tools}}',CASE WHEN id='{paused}' THEN '[]'::jsonb ELSE '["linux"]'::jsonb END)
              WHERE id IN ('{spare}','{paused}');
              WITH chat AS (
                INSERT INTO conversations(project_id,owner_login,role,title)
                VALUES ('{other}','local','DEV','private-title') RETURNING id)
              INSERT INTO runs(conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,status)
              SELECT chat.id,'build','private-prompt',p.dev,p.verify,p.machine_id,p.environment_revision,'running'
              FROM chat,projects p WHERE p.id='{other}'""")
    held = h.sql(f"SELECT to_jsonb(r) FROM runs r WHERE machine_id='{vm}'")
    # Comparing machines and answering a request never start a model turn.
    used = "SELECT count(*) FROM model_usage"
    usage = h.sql(used)
    fixture = dict(project=pid, other=other, guest=h.USER, repo=str(h.repo),
                   vm=vm, spare=spare, local=project["machine_id"], check=h.CHECK)
    subprocess.run(["node", "tests/bridge.mjs", str(h.port), json.dumps(fixture)], check=True)
    assert testbox.designate(h, "linux-dev") == vm
    observed = h.cli("machine", "check", vm)["observation"]
    assert observed["runner"] and "linux" in observed["tools"], observed
    assert h.sql(used) == usage
    assert h.sql(f"SELECT to_jsonb(r) FROM runs r WHERE machine_id='{vm}'") == held
    assert h.wait_for(previous, "verified") == previous
    assert previous["machine_id"] == project["machine_id"]
    active = h.request(f"projects/{pid}/environments")["environments"][0]
    assert active["id"] == vm and active["active"] and active["packs"] == ["linux"]
    other_target = h.request(f"projects/{other}/environments")["environments"][0]
    assert other_target["id"] == vm and other_target["verify"] == "echo private-other"
    print("✓ Unchanged usage, in-flight work, previous Local receipt and other project settings", flush=True)
