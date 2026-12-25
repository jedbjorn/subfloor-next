"""What a stand-in got of the files a person added (src/files.rs, tests/attach.py): the pictures in the message, the
folder its note names, and whether the server's own copies are out of reach. Asked for by `SHOW FILES` in a message or
by a file's name, for a message without words."""
import base64
import hashlib
import json
import os
from pathlib import Path
import re


def digest(data):
    return hashlib.sha256(data).hexdigest()[:16]


def picture(value):
    """One image block of any harness, as [type, digest]."""
    if "source" in value:
        kind, data = value["source"]["media_type"], value["source"]["data"]
    elif "url" in value:
        kind, data = value["url"].removeprefix("data:").split(";base64,", 1)
    else:
        kind, data = value["mimeType"], value["data"]
    assert value["type"] == "image", value["type"]
    return [kind, digest(base64.b64decode(data, validate=True))]


def seen(prompt, home):
    """For tests/redline.py: what a turn told of its spec's redlines finds in its folder, also in a step of
    reviewed work, whose answer must stay its own."""
    folder = re.search(r"Redlines attached to this feature's spec, in (\S+/files/)\.", prompt)
    found = {path.name: digest(path.read_bytes()) for path in sorted(Path(folder[1]).iterdir())}
    with (home / "redline-turns.jsonl").open("a") as log:
        log.write(json.dumps({"prompt": prompt, "files": found}) + "\n")


def final(prompt, request, blocks, updates, answer):
    said = "\n".join([request, *updates])
    if "SHOW FILES" not in said and "show-files" not in said:
        return answer
    note = re.findall(r"in (\S+/files/)\. (?:Look at them|Each is the person)", said)
    earlier = re.findall(r"earlier in this chat, in (\S+/files/): (.*)", prompt)
    folders = {*note, *(folder for folder, _ in earlier)}
    found = {}
    for folder in folders:
        for path in sorted(Path(folder).iterdir()):
            found[path.name] = digest(path.read_bytes())
            assert not path.is_symlink()
    state = re.search(r"SHOW FILES (\S+)", said)
    try:
        reached = bool(state) and bool(os.listdir(state[1]))
    except OSError:
        reached = False
    return json.dumps({"pictures": [picture(b) for b in blocks], "note": said.count("Files the person added to this message"),
                       "listed": re.findall(r"^- (.+)$", said, re.M), "earlier": [names for _, names in earlier],
                       "files": found, "reached": reached, "blind": "You cannot see pictures on this model" in said,
                       "described": "described them; it can be wrong" in said})
