"""Offline adapters for --native-steering or --native-mixed.

The real CLIs run with empty test profiles in a private loopback-only network.
The application sees the same stdin/stdout pipes as it would in normal use.
The responses and credentials are synthetic. No external API or login is used.
"""
from http.server import ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import re
import runpy
import shlex
import shutil
import socket
import subprocess
import sys
import threading
import time

# The wrapper also runs under python -I, without the tests directory on sys.path.
delivery = runpy.run_path(str(Path(__file__).with_name("native_delivery.py")))
roles = runpy.run_path(str(Path(__file__).with_name("native_roles.py")))
helpers = runpy.run_path(str(Path(__file__).with_name("native_helpers.py")))
units = runpy.run_path(str(Path(__file__).with_name("native_units.py")))

FIRST = "Investigate the sample invoice 735."
UPDATE = "Use currency GBP for invoice 735."
SECOND = "Keep the original rounding for invoice 735."
NEXT = "Repeat my currency."
RESUMED = "Include the currency symbol for invoice 735."
JOB = "Exercise the offline command helper."
# What a new chat is told about the project's other work. Its titles are other
# scripts' requests, so no script reads it.
PLACE = re.compile(rb'Where you are \((?:[^"\\]|\\.)*?(?=Current operator request:)')
ASKED = "Start a long command and leave the files alone."


def setup(env, root, providers=("codex","claude")):
    if not __debug__:
        sys.exit("Run the native checks with Python assertions enabled")
    delivery["test_user_text"]()
    env["HOME"] = str(root/"operator")
    (root/"operator").mkdir(mode=0o700)
    for provider in providers:
        name = "SF_"+provider.upper()
        cli = shutil.which(os.environ.get(name,provider))
        if not cli:
            from suites import skip
            skip(f"{provider} is not installed. Install it or set {name}.")
        home = root/provider
        home.mkdir(mode=0o700)
        # The CLI's own data folder is the one place an Ask turn can write, so the
        # script keeps its markers and the recorded requests there too.
        env["CODEX_HOME" if provider=="codex" else "CLAUDE_CONFIG_DIR"] = str(home)
        if provider == "codex":
            # Exercise the installed CLI's login status probe with a dummy key.
            (home/"auth.json").write_text(json.dumps({"OPENAI_API_KEY":"sk-disposable-test-only"}))
        wrapper = root/("run-"+provider)
        args = ["unshare","--user","--map-root-user","--net","--",sys.executable,"-I",
                str(Path(__file__).absolute()),provider,str(Path(cli).absolute()),str(home)]
        wrapper.write_text("#!/bin/sh\nexec "+shlex.join(args)+' "$@"\n')
        wrapper.chmod(0o700)
        env[name] = str(wrapper)


def both(h,providers=("codex","claude")):
    h.env["CODEX_HOME"]=str(Path(h.tmp)/"no-codex-home")  # Its setup replaces this.
    setup(h.env,Path(h.tmp),providers)


def codex(h):
    both(h,("codex",))


def claude(h):
    both(h,("claude",))


def exercise(h):
    root, request, wait_for, await_input, update, sql = h.repo, h.request, h.wait_for, h.await_input, h.update, h.sql
    project=request("projects",{"name":"Calculator","path":str(root),
        "verify":"python3 -B -c 'from calculator import add; assert add(2, 3) == 5'"})
    url="projects/"+project["id"]
    for provider,model,key in (("codex","local-test","input"),("claude","sonnet","messages")):
        home=root.parent/provider
        selection={"provider":provider,"model":model,"workload":"question","effort":"medium"}
        def ask(prompt,**extra):
            return request(url+"/runs",{"kind":"ask","prompt":prompt,"selection":selection,**extra})
        first=ask(FIRST)
        await_input(first,lambda r:r["input_open"] and (home/"started").is_file(),25)
        primary=update(UPDATE)
        request("runs/"+first["id"]+"/steer",primary)
        await_input(first,lambda r:r["input_open"] and (home/"steered").is_file(),25)
        request("runs/"+first["id"]+"/steer",update(SECOND))
        receipt=wait_for(first,"complete")
        assert [(i["body"],i["status"]) for i in receipt["inputs"]]==[(UPDATE,"accepted"),(SECOND,"accepted")],receipt
        assert not receipt["input_open"]
        cid=first["conversation_id"]
        # A caller may reuse a retry key on another run. Native sessions
        # have a longer lifetime, so they must see a new message ID.
        following=ask(NEXT,conversation_id=cid)
        await_input(following,lambda r:r["input_open"] and (home/"resumed").is_file(),25)
        path="runs/"+following["id"]+"/steer"
        repeated={**primary,"body":RESUMED}
        request(path,repeated)
        request(path,repeated)
        second=wait_for(following,"complete")
        assert [(i["id"],i["body"],i["status"]) for i in second["inputs"]]==[(primary["id"],RESUMED,"accepted")]
        assert second["context_stats"]["resumed"]
        assert sql(f"SELECT count(distinct session_id) FROM runs WHERE conversation_id='{cid}'")=="1"
        calls=[json.loads(line) for line in (home/"calls").read_text().splitlines()]
        attempts=[call for call in calls if FIRST in json.dumps(call[key])]
        assert len(attempts)==5,[(UPDATE in str(t[key]),SECOND in str(t[key]),NEXT in str(t[key]),RESUMED in str(t[key])) for t in attempts]
        initial,steered,again,resumed,corrected=attempts
        assert UPDATE not in str(initial[key]) and str(steered[key]).count(UPDATE)==1
        assert SECOND not in str(steered[key]) and str(again[key]).count(SECOND)==1
        assert str(again[key]).count(UPDATE)==1 and str(resumed[key]).count(SECOND)==1
        assert NEXT in str(resumed[key][-1]) and str(resumed[key]).count(UPDATE)==1
        assert RESUMED not in str(resumed[key])
        assert all(str(corrected[key]).count(s)==1 for s in (FIRST,UPDATE,SECOND,NEXT,RESUMED))
        assert str(resumed[key]).count("Subfloor. Role")==1
        assert initial["tools"]==resumed["tools"]
        if provider=="codex":
            assert second["cached_input_tokens"]==7,second
            assert initial["prompt_cache_key"] and initial["prompt_cache_key"]==resumed["prompt_cache_key"]
            assert resumed["input"][:len(initial["input"])]==initial["input"]
        print(f"✓ Installed {provider} took two corrections, resumed the same session with one boot prefix, and accepted a reused retry key exactly once",flush=True)
    job=request(url+"/runs",{"kind":"build","selection":{"provider":"codex","model":"local-test","workload":"quick"},
                              "prompt":JOB})
    result=wait_for(job,"verified")
    assert "+    return a + b" in result["diff"] and "return a - b" in (root/"calculator.py").read_text()
    calls=[json.loads(line) for line in (root.parent/"codex"/"calls").read_text().splitlines()]
    response=[i for i in calls[-1]["input"] if i.get("type")=="function_call_output"]
    assert response and len(result["jobs"])==1,(response,[tool.get("name") for tool in calls[-1]["tools"]])
    assert result["cached_input_tokens"]==18,result["cached_input_tokens"]
    for _ in range(50):
        task=request("jobs/"+str(result["jobs"][0]["id"]))
        if task["state"] not in ("queued","running"): break
        time.sleep(.1)
    assert task["state"]=="succeeded" and task["log"]=="native command\n",task
    print("✓ Installed Codex fixed and verified the isolated candidate and used sc job inside the command sandbox",flush=True)
    asked=wait_for(request(url+"/runs",{"kind":"ask","selection":{"provider":"codex","model":"local-test","workload":"question"},
                                         "prompt":ASKED}),"complete")
    calls=[json.loads(line) for line in (root.parent/"codex"/"calls").read_text().splitlines()]
    response=str([i for i in calls[-1]["input"] if i.get("type")=="function_call_output"])
    assert "WRITE_DENIED" in response and len(asked["jobs"])==1,(response,asked["jobs"])
    print("✓ Installed Codex started a job from an Ask, which could not write the project",flush=True)
    delivery["exercise"](root,project,request,wait_for,await_input,update,sql)
    roles["exercise"](root,project,request,update,sql)
    helpers["exercise"](root,project,request,wait_for)
    # One unit after another: a sprint from before the sprint branch.
    h.earlier_flow()
    units["exercise"](root,project,request,wait_for,await_input,update,sql)


def command_response(body, cmd):
    """Ask the installed CLI to use its own sandbox, then observe the result."""
    tools=[tool.get("name") for tool in body["tools"]]
    if "exec_command" in tools:
        name,arguments="exec_command",{"cmd":cmd,"yield_time_ms":2000}
    elif "shell_command" in tools:
        name,arguments="shell_command",{"command":cmd}
    else:
        name,arguments="shell",{"command":["sh","-c",cmd]}
    item={"type":"function_call","name":name,"id":"fc_test","call_id":"call_local","arguments":json.dumps(arguments)}
    return item


REPAIR = "*** Begin Patch\n*** Update File: app.txt\n@@\n-initial\n+repaired\n*** End Patch\n"


def code_mode_repair(handler, data, inputs):
    """A code_mode_only model reaches the host shell and apply_patch only from exec."""
    shapes = runpy.run_path(str(Path(__file__).with_name("native_docs.py")))
    tools = shapes["tools"](data)
    assert {"exec", "shell", "apply_patch"} <= tools, tools
    assert not tools & (shapes["CLOSED"] | shapes["DELEGATION"] | {"exec_command", "shell_command", "write_stdin"}), tools
    done = shapes["outputs"](data).get("call_repair")
    if done is None:
        script = ("text(await tools.shell({command: ['sh', '-c', 'test ! -w . && test ! -s .git && cat app.txt']}));\n"
                  f"await tools.apply_patch({json.dumps(REPAIR)});")
        return delivery["codex_reply"](handler, {"type":"custom_tool_call", "name":"exec", "id":"ctc_repair",
            "status":"completed", "call_id":"call_repair", "input":script})
    assert done == "initial\n", done
    return delivery["codex_reply"](handler, {"type":"message", "id":"msg_done", "role":"assistant",
        "status":"completed", "phase":"final_answer", "content":[{"type":"output_text","text":"Updated app.txt."}]})


def wrapper(provider, executable, home, *args):
    if socket.if_nameindex()!=[(1,"lo")]:
        sys.exit("Expected a loopback-only test network")
    subprocess.run(["ip","link","set","lo","up"],check=True)
    claude=provider=="claude"
    base=Path(__file__).parent
    home=Path(home)
    env={k:os.environ[k] for k in ("PATH","TMPDIR","XDG_RUNTIME_DIR","NO_COLOR","LANG") if k in os.environ}
    # Keep the host's actual profile choice. Refuse to invoke a CLI on an
    # unexpected home, even if an earlier test selected the wrong operator.
    member=home.parent/"native-member"
    profile=home.parent/"operator"
    # The bot repair test in src/runner/tests.rs runs on an operator's profile.
    config=home if home!=profile else home/("."+provider)
    if member.exists():
        profile=Path(member.read_text())
        config=profile/("."+provider)
        if profile.parent!=home.parent/"state/profiles" or profile.resolve()!=profile:
            sys.exit("Unexpected native test member profile")
    key="CLAUDE_CONFIG_DIR" if claude else "CODEX_HOME"
    if os.environ.get("HOME")!=str(profile) or os.environ.get(key)!=str(config):
        sys.exit("Wrong native CLI profile")
    env.update(HOME=str(profile))
    env[key] = os.environ[key]
    if args in (("--help",),("features","list"),("login","status")):
        os.execve(executable,[executable,*args],env)
    fixture=runpy.run_path(str(base/("claude-continuity.py" if claude else "cli-continuity.py")))
    handler=fixture["Messages" if claude else "Responses"]
    mixed=runpy.run_path(str(base/"native_mixed.py")) if (home.parent/"native-mixed").exists() else None
    docs=runpy.run_path(str(base/"native_docs.py")) if (home.parent/"native-docs").exists() else None
    questions=runpy.run_path(str(base/"native_questions.py")) if (home.parent/"native-questions").exists() else None
    claude_questions=runpy.run_path(str(base/"native_claude_questions.py")) if (home.parent/"native-claude-questions").exists() else None

    log_lock=threading.Lock()

    class Recording(handler):
        def end_headers(self):
            for key, value in getattr(self,"unit_headers",{}).items():
                self.send_header(key,value)
            super().end_headers()

        def do_POST(self):
            if self.path.split("?")[0] not in ("/v1/messages","/v1/responses"):
                self.send_error(404)
                return
            raw=PLACE.sub(b"",self.rfile.read(int(self.headers["Content-Length"])))
            self.headers.replace_header("Content-Length",str(len(raw)))
            data=json.loads(raw)
            self.rfile=io.BytesIO(raw)
            inputs=data["messages" if claude else "input"]
            # A read-only turn can write only its own account's profile.
            with log_lock, ((config if member.exists() else home)/"calls").open("ab") as out:
                out.write(raw+b"\n")
            if (home/"native-bot-repair").exists() and (home/"native-code-mode").exists():
                assert not claude and "Authorization" not in self.headers
                return code_mode_repair(self, data, inputs)
            if (home/"native-bot-repair").exists():
                assert not claude and "Authorization" not in self.headers
                tools = {tool.get("name") for tool in data["tools"]}
                assert {"shell", "apply_patch"} <= tools
                assert not tools.intersection({"exec_command", "shell_command", "spawn_agent", "multi_agent"})
                if not any(i.get("type") == "function_call_output" for i in inputs):
                    return delivery["codex_reply"](self, command_response(data,
                        "test ! -w . && test ! -s .git && cat app.txt"))
                assert any("initial" in str(i.get("output")) for i in inputs)
                if not any(i.get("type") == "custom_tool_call_output" for i in inputs):
                    return delivery["codex_reply"](self, {
                        "type":"custom_tool_call", "name":"apply_patch", "id":"ctc_test",
                        "status":"completed", "call_id":"call_patch",
                        "input":"*** Begin Patch\n*** Update File: app.txt\n@@\n-initial\n+repaired\n*** End Patch\n"})
                return delivery["codex_reply"](self, {"type":"message", "id":"msg_done",
                    "role":"assistant", "status":"completed", "phase":"final_answer",
                    "content":[{"type":"output_text","text":"Updated app.txt."}]})
            if mixed:
                return mixed["respond"](self,data,home,claude,command_response,delivery)
            if docs:
                assert not claude and "Authorization" not in self.headers
                return docs["respond"](self,data,delivery)
            if questions:
                assert not claude and "Authorization" not in self.headers
                return questions["respond"](self,data,home,command_response,delivery)
            if claude_questions:
                assert claude and self.headers.get("x-api-key")=="disposable-test-only"
                return claude_questions["respond"](self,data,home,delivery)
            if (home.parent/"split-reply").exists() and "Subfloor. Role PLN. Stream split." in str(inputs):
                # A turn without a shell marks with the daemon's tool, one stream at a time.
                answer, _, block = (home.parent/"split-reply").read_text().partition("\n```json\n")
                children = json.loads(block.removesuffix("\n```"))["children"]
                done = str(inputs).count("tool_result" if claude else "'function_call_output'")
                if done < len(children):
                    child = children[done]
                    words = ["stream","split",child["name"],child["purpose"],*map(str,child["features"])]
                    return delivery["claude_reply"](self, data["model"], tool=("mcp__subfloor__sc",{"words":words},str(done))) if claude \
                        else delivery["codex_reply"](self, {"type":"function_call","name":"sc","id":f"fc_split{done}",
                            "call_id":f"split{done}","arguments":json.dumps({"words":words})})
                if claude:
                    return delivery["claude_reply"](self, data["model"], answer=answer)
                return delivery["codex_reply"](self, {"type":"message","id":"msg_split","role":"assistant",
                    "status":"completed","phase":"final_answer","content":[{"type":"output_text","text":answer}]})
            if units["REQUEST"] in str(inputs):
                units["respond"](self,data,home,claude,command_response,delivery)
                return
            if helpers["MARKER"] in str(inputs):
                helpers["respond"](self,data,command_response,delivery["codex_reply"])
                return
            if roles["REQUEST"] in str(inputs):
                roles["respond"](self,data,home,claude,command_response,delivery)
                return
            if delivery["SPRINT"] in str(inputs):
                delivery["respond"](self,data,home,claude,command_response)
                return
            if FIRST in str(inputs) and UPDATE not in str(inputs):
                (home/"started").touch()
                time.sleep(1.6)
            elif UPDATE in str(inputs) and SECOND not in str(inputs):
                (home/"steered").touch()
                time.sleep(1.6)
            elif NEXT in str(inputs) and RESUMED not in str(inputs):
                (home/"resumed").touch()
                time.sleep(1.6)
            if JOB in str(inputs) and not any(i.get("type")=="function_call_output" for i in inputs):
                cmd="sed -i 's/a - b/a + b/' calculator.py && sc job start --json --label 'Native job' -- echo 'native command'"
                delivery["codex_reply"](self,command_response(data,cmd))
                return
            if ASKED in str(inputs) and not any(i.get("type")=="function_call_output" for i in inputs):
                cmd="(echo x > unwanted) 2>/dev/null || echo WRITE_DENIED; sc job start --json --label 'Ask job' -- echo 'from an Ask'"
                delivery["codex_reply"](self,command_response(data,cmd))
                return
            try:
                super().do_POST()
            except (BrokenPipeError,ConnectionResetError):
                # Interrupting an in-flight Claude request closes its HTTP stream.
                pass

    with ThreadingHTTPServer(("127.0.0.1",0),Recording) as server:
        server.requests=[]
        threading.Thread(target=server.serve_forever,daemon=True).start()
        host=f"http://127.0.0.1:{server.server_port}"
        command=[executable,*args]
        if claude:
            env.update(ANTHROPIC_API_KEY="disposable-test-only",ANTHROPIC_BASE_URL=host,
                       CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1")
        else:
            assert args[0]=="app-server"
            for setting in ('model_provider="local_test"', 'model_providers.local_test.name="Local test"',
                f'model_providers.local_test.base_url="{host}/v1"', 'model_providers.local_test.wire_api="responses"',
                'model_providers.local_test.requires_openai_auth=false','model_providers.local_test.request_max_retries=0',
                'model_providers.local_test.stream_max_retries=0'):
                command+=["-c",setting]
            code_mode=home/"native-code-mode"
            if docs or code_mode.exists():
                # Shape these local models like the account catalog: code mode only.
                shapes=docs or runpy.run_path(str(base/"native_docs.py"))
                slugs=code_mode.read_text().split() if code_mode.exists() else shapes["CODE_MODE"]
                catalog=home/"catalog.json"
                catalog.write_text(json.dumps(shapes["catalog"](slugs)))
                command+=["-c",f"model_catalog_json={json.dumps(str(catalog))}"]
        return subprocess.call(command,env=env)


if __name__=="__main__":
    sys.exit(wrapper(*sys.argv[1:]))
