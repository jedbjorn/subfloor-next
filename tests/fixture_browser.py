"""Stand-in for FAI Browser's MCP server, in the --ssh-broker suite. Its folder
keeps what it saw: `started`, one line per connection, and `released`, written
a moment after its input closes, as the real one gives back its tab."""
import base64
import json
import os
from pathlib import Path
import sys
import time

if Path(__file__).parent.name == "tests":
    sys.exit("The --ssh-broker suite runs a copy of this in its temporary folder, where it writes.")
here = Path(__file__).parent
(here / "started").open("a").write(f"{os.getpid()}\n")
assert not [k for k in os.environ if k.startswith(("SF_", "PG"))], "the server's own environment came along"
opened = False
for line in sys.stdin:
    message = json.loads(line)
    if "id" not in message:
        continue
    params, error, content = message["params"], False, None
    if message["method"] == "initialize":
        assert params["clientInfo"]["name"] == "subfloor", params
        result = {"protocolVersion": params["protocolVersion"], "capabilities": {"tools": {}},
                  "serverInfo": {"name": "fai-browser", "version": "0.13.0"}}
    elif message["method"] == "tools/list":
        result = {"tools": [{"name": name, "description": about, "inputSchema": {"type": "object", "properties": {}}}
                            for name, about in (("fai_browser_open", "Request the user's tab."),
                                                ("fai_browser_act", "Run one offered action."))]}
    else:
        if params["name"] == "fai_browser_open":
            opened = True
            content = [{"type": "text", "text": "Orders " + params["arguments"].get("task", "")},
                       {"type": "image", "mimeType": "image/jpeg",
                        "data": base64.b64encode(b"\xff\xd8\xff\xe0" + b"\0" * 5000).decode()}]
        else:
            error, content = not opened, [{"type": "text", "text": "Clicked" if opened else "Open a tab first"}]
        result = {"content": content, "isError": error}
    print(json.dumps({"jsonrpc": "2.0", "id": message["id"], "result": result}), flush=True)
time.sleep(1)
(here / "released").open("a").write("tab\n")
