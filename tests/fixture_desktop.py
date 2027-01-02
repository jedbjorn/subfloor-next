"""Stand-in for `dos-win-mcp attach` on a Windows machine, in the --ssh-broker
suite: MCP over stdio with the names and answers of dos-win-mcp 0.5. Run with
the machine's folder as the current one. `typed` is what the desktop received;
`.signed-out` makes it fail as it does without a desktop session."""
import base64
import json
import os
from pathlib import Path
import sys
import time

if Path(__file__).parent.name == "tests":
    sys.exit("The --ssh-broker suite runs a copy of this in its temporary folder, where it writes.")
if Path(".signed-out").exists():
    print("Connection details nobody should see", file=sys.stderr)
    sys.exit("Desktop startup failed on port 8765: no one is signed in to the desktop")
Path("attached").open("a").write(f"{os.getpid()}\n")
print("Microsoft Windows [Version 10.0.26100]\r")
PNG = b"\x89PNG\r\n\x1a\n"
TOOLS = [{"name": name, "description": about, "inputSchema": {"type": "object", "properties": fields}} for
         name, about, fields in (("execute_script", "Execute Python once.", {"source": {"type": "string"}}),
                                 ("observe", "Look at the Windows desktop.", {"window": {"type": "string"}}),
                                 ("act", "Do one thing, then look again.", {"action": {"type": "string"}}),
                                 ("wait", "Wait for something.", {"until": {"type": "string"}}))]


def send(**message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)


for line in sys.stdin:
    message = json.loads(line)
    if "id" not in message:
        assert message["method"] == "notifications/initialized", message
        continue
    params, error, content = message["params"], False, None
    if message["method"] == "initialize":
        send(method="notifications/message", params={"level": "info", "data": "starting"})
        result = {"protocolVersion": params["protocolVersion"], "capabilities": {"tools": {}},
                  "serverInfo": {"name": "dos-win-mcp", "version": "0.5.0"}}
    elif message["method"] == "tools/list":
        result = {"tools": TOOLS}
    else:
        assert message["method"] == "tools/call", message
        tool, args = params["name"], params["arguments"]
        if tool == "execute_script" and "Subfloor desktop check passed" in args.get("source", ""):
            assert "SendMessage" in args["source"]
            content = [{"type": "text", "text": "desktop click confirmed"}]
        elif tool == "observe":
            text = Path("typed").read_text() if Path("typed").exists() else ""
            content = [{"type": "text", "text": "1 edit Name " + text},
                       # As large as a full screenshot, over one line of any harness.
                       {"type": "image", "mimeType": "image/png",
                        "data": base64.b64encode(PNG + b"\0" * 900_000).decode()}]
        elif tool == "act" and args.get("action") == "type":
            with Path("typed").open("a") as typed:
                typed.write(args["text"])
            content = [{"type": "text", "text": "done"}]
        elif tool == "act" and args.get("action") == "crash":
            sys.exit(1)
        elif tool == "wait":
            Path("waiting").touch()
            time.sleep(60)
        else:
            error, content = True, [{"type": "text", "text": "Unknown action"}]
        result = {"content": content, "isError": error}
    send(id=message["id"], result=result)
