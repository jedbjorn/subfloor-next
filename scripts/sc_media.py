"""Local staging for trusted presentation-pipeline builds and finished video.

No renderer, network client or plugin code runs here. This packages a narrow
static format. The supplied deck.js is active code when viewed. Never treat a
packed file as sanitized or open an untrusted download outside the viewer.
"""
import base64
from contextlib import contextmanager
import hashlib
import html
from html.parser import HTMLParser
import importlib.util
import os
from pathlib import Path
import re
import shutil
import stat
import sys

MIB = 1024 * 1024
MAX = 32 * MIB
IMAGES = {"png": "image/png", "jpg": "image/jpeg", "jpeg": "image/jpeg",
          "webp": "image/webp", "gif": "image/gif"}
FONTS = {ext: "font/" + ext for ext in ("woff", "woff2", "ttf", "otf")}
VIDEOS = {"mp4": "video/mp4", "webm": "video/webm"}
MIMES = IMAGES | FONTS | VIDEOS

# Reviewed presentation-pipeline siblings in assets/fonts. Pin the full
# notice (SHA-256 with LF endings) so unrelated text cannot enter a deck.
FONT_NOTICES = {
    "DMMono": ("DM Mono", "febfd2b42308d5327ade2884aed777da3d2decd2c53d574c43e603443d70c5b2"),
    "InstrumentSans": ("Instrument Sans", "9e27a72ed30eb49a08678f6a5d6ed98ec7ba5368f541637ee0683ec9134ef966"),
    "InstrumentSerif": ("Instrument Serif", "129ed7618959716959f2941fdd5b49e0ad6e6c1d78726761786a00253d865521"),
    "Manrope": ("Manrope", "58172e0c0fac2cda8a37b348164bb55e44b0e69051e557e92b1d3f6910141f7b"),
}


@contextmanager
def directory(path, root=None):
    """Anchor reads and creates at open directories. Refuse links at every step."""
    path = Path(path)
    if ".." in path.parts or (root is not None and path.is_absolute()):
        raise ValueError("use a direct path without ..")
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    fd = os.open(path.anchor or ".", flags) if root is None else os.dup(root)
    try:
        for part in (path.parts[1:] if path.anchor else path.parts):
            child = os.open(part, flags, dir_fd=fd)
            os.close(fd)
            fd = child
        yield fd
    finally:
        os.close(fd)


def read(root, name, limit):
    path = Path(name)
    with directory(path.parent, root) as parent:
        fd = os.open(path.name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
        with os.fdopen(fd, "rb") as file:
            info = os.fstat(fd)
            if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
                raise ValueError(f"{name!r} must be a regular file without links")
            if not 0 < info.st_size <= limit:
                raise ValueError(f"{name!r} is empty or too large (maximum {limit} bytes)")
            data = file.read(info.st_size + 1)
            if len(data) != info.st_size:
                raise ValueError(f"{name!r} changed during packing")
            return data


def write(path, data):
    if not re.fullmatch(r"[\w-][\w.-]{0,178}", path.name):
        raise ValueError("use a short output name with letters, digits, dots, _ or -")
    with directory(path.parent) as parent:
        if path.absolute().parent.parent.name == ".subfloor-outputs":
            total = len(data)
            with os.scandir(parent) as entries:
                for count, item in enumerate(entries, start=1):
                    total += item.stat(follow_symlinks=False).st_size
                    if count >= 24 or total > 64 * MIB:
                        raise ValueError("staging exceeds 24 files or 64 MiB total")
        fd = os.open(path.name, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=parent)
        try:
            with os.fdopen(fd, "wb") as file:
                file.write(data)
        except OSError:
            os.unlink(path.name, dir_fd=parent)
            raise
    print(f"Created {path.name} ({len(data)} bytes). Check playback before sharing.")


def media_type(name, data):
    """File signatures only. Do not feed project-controlled input to a decoder."""
    signatures = {
        "mp4": data[4:8] == b"ftyp" and b"moov" in data and b"mdat" in data and b"vide" in data,
        "webm": data.startswith(b"\x1aE\xdf\xa3") and b"webm" in data[:128]
                and any(codec in data for codec in (b"V_VP8", b"V_VP9", b"V_AV1")),
        "png": data.startswith(b"\x89PNG\r\n\x1a\n") and data[12:16] == b"IHDR",
        "jpg": data.startswith(b"\xff\xd8\xff"),
        "gif": data.startswith((b"GIF87a", b"GIF89a")),
        "webp": data.startswith(b"RIFF") and data[8:12] == b"WEBP",
        "woff": data.startswith(b"wOFF"), "woff2": data.startswith(b"wOF2"),
        "ttf": data.startswith(b"\x00\x01\x00\x00"), "otf": data.startswith(b"OTTO"),
    }
    ext = Path(name).suffix[1:].lower()
    if not signatures.get("jpg" if ext == "jpeg" else ext):
        raise ValueError(f"unrecognized media in {name!r}, check the format and extension")
    return MIMES[ext]


def asset(name, allowed):
    parts = name.split("/")
    if (len(parts) < 2 or parts[0] != "assets" or len(parts) > 16 or len(name) > 1024
            or any(not re.fullmatch(r"[\w-][\w .-]*", p) for p in parts)
            or Path(name).suffix[1:].lower() not in allowed):
        raise ValueError("use plain relative paths under assets/ with matching media extensions, "
                         "no links, hidden files, URL escapes or parent paths")
    return name


# No active HTML apart from a single local deck.js. Keep inline diagram elements.
TAGS = set("""html head meta title link script style body header aside main nav section article footer
    a div span button kbd br p h1 h2 h3 h4 h5 h6 ul ol li b i strong em small sub sup code pre
    blockquote figure figcaption img video source table thead tbody tr th td
    svg g path rect circle ellipse line polyline polygon desc text tspan defs marker clippath
    use symbol lineargradient radialgradient stop""".split())
VOID = {"link", "meta", "img", "source", "br"}
CSP = """<meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; media-src data:; font-src data:; base-uri 'none'; form-action 'none'">"""
# Reuse a single embedded data URL for a clip, its fallback link and any repeat
# appearances. Populate sources before the deferred deck engine initializes.
CLIPS = """
document.querySelectorAll('[data-sc-clip]').forEach(el => {
  el.setAttribute(el.localName === 'a' ? 'href' : 'src', clips[el.dataset.scClip]);
});
document.querySelectorAll('video').forEach(el => el.load());
"""
URL = re.compile(r"\burl\(([^()]*)\)", re.I)


class Deck(HTMLParser):
    def __init__(self, root):
        super().__init__()
        self.root = root
        self.out = bytearray()
        self.stack = []
        self.omit = None
        self.engine = None
        self.clips = {}
        self.fonts = set()
        self.left = MAX
        self.assets = 0
        self.sections = []
        self.video_source = False

    def emit(self, text):
        self.out.extend(text.encode("utf-8"))
        if len(self.out) > MAX:
            raise ValueError("packed deck exceeds 32 MiB, trim or compress media")

    def text(self, path):
        text = read(self.root, path, MIB).decode("utf-8-sig")
        if "\0" in text:
            raise ValueError("expected UTF-8 markup, CSS or script")
        return text

    def url(self, name):
        self.assets += 1
        if self.assets > 512:
            raise ValueError("too many assets (maximum 512)")
        data = read(self.root, name, self.left)
        mime = media_type(name, data)
        if mime.startswith("font/") and Path(name).parent == Path("assets/fonts"):
            self.fonts.add(Path(name).stem.split("-", 1)[0])
        self.left -= 4 * ((len(data) + 2) // 3)
        if self.left < 0:
            raise ValueError("embedded media exceeds 32 MiB, trim or compress media")
        return f"data:{mime};base64," + base64.b64encode(data).decode("ascii")

    def font_notices(self):
        for stem, (family, digest) in FONT_NOTICES.items():
            if stem not in self.fonts:
                continue
            name = f"assets/fonts/{stem}-OFL.txt"
            try:
                data = read(self.root, name, 8192)
            except FileNotFoundError:
                continue
            except (OSError, ValueError) as exc:
                raise ValueError(f"Restore {name} as a regular file without links, up to 8192 bytes.") from exc
            if hashlib.sha256(data.replace(b"\r\n", b"\n")).hexdigest() != digest:
                raise ValueError(f"Unrecognized font notice. Review {name} and restore the matching pipeline copy.")
            # Keep original line endings and make the notice recoverable from
            # source without adding slides or controls to the audience view.
            self.emit(f'<template data-sc-font-notice="{family}">')
            self.emit(html.escape(data.decode("utf-8"), quote=False))
            self.emit("</template>\n")

    def css(self, css, base=""):
        # Only simple url(...) references, including fragment IDs in diagrams.
        if (re.search(r"\\|</style|@import|image-set\s*\(|\bsrc\s*\(", css, re.I)
                or re.search(r"\burl\s*\(", URL.sub("", css), re.I)):
            raise ValueError("unsupported CSS, use simple local url(...) without escapes or imports")

        def inline(match):
            value = match[1].strip()
            if len(value) >= 2 and value[0] in "'\"" and value[0] == value[-1]:
                value = value[1:-1]
            if re.fullmatch(r"#[\w-]+", value):
                return match[0]
            # Validate the literal URL before any path normalization.
            return "url(" + self.url(asset(base + value, IMAGES | FONTS)) + ")"

        return URL.sub(inline, css)

    def handle_starttag(self, tag, attrs):
        if tag not in TAGS or len(self.stack) > 128:
            raise ValueError(f"unsupported deck element or nesting at <{tag}>")
        fields = dict(attrs)
        if len(fields) != len(attrs):
            raise ValueError("duplicate HTML attribute")
        if tag in ("html", "head", "body"):
            self.sections.append(tag)
        elif self.stack in ([], ["html"]):
            raise ValueError("put all content inside head or body")
        if tag == "video":
            if "video" in self.stack:
                raise ValueError("unexpected nested video")
            self.video_source = "src" in fields
        if tag in ("source", "img") and not fields.get("src"):
            raise ValueError(f"missing local src on <{tag}>")
        if tag == "source":
            mime = VIDEOS.get(Path(fields["src"]).suffix[1:].lower())
            if self.stack[-1:] != ["video"] or fields.get("type", mime) != mime:
                raise ValueError("use a matching MP4 or WebM source inside video")
            self.video_source = True
        if tag not in VOID:
            self.stack.append(tag)
        if self.omit is not None:
            return
        if ((tag == "button" and fields.get("id") == "notes-toggle")
                or (tag == "div" and "speaker-notes" in (fields.get("class") or "").split())):
            self.omit = len(self.stack)
            return
        if tag == "script":
            if (self.stack[-2:] != ["head", "script"] or fields.get("src") != "deck.js"
                    or set(fields) != {"src", "defer"} or self.engine is not None):
                raise ValueError("only one deferred local deck.js is supported")
            self.engine = self.text("deck.js")
            if "</script" in self.engine.lower():
                raise ValueError("deck.js contains an HTML closing tag")
            return
        if tag == "link":
            href = fields.get("href") or ""
            if fields.get("rel") == "icon" and href == "assets/favicon.svg":
                return  # The viewer supplies its own icon.
            if fields.get("rel") != "stylesheet" or set(fields) != {"rel", "href"}:
                raise ValueError("only local stylesheets are supported")
            if href not in ("brand.css", "deck.css"):
                asset(href, {"css"})
            base = href[:href.rfind("/") + 1]
            self.emit("<style>" + self.css(self.text(href), base) + "</style>")
            return
        self.emit("<" + tag)
        for key, raw in attrs:
            value = raw or ""
            if (not re.fullmatch(r"[\w:-]+", key) or key.startswith("on")
                    or key in ("srcset", "ping", "http-equiv", "formaction", "target", "manifest",
                               "background", "data-sc-clip", "attributionsrc")):
                raise ValueError(f"unsupported attribute {key!r}")
            if key in ("style", "fill", "stroke", "clip-path", "filter", "mask",
                       "marker-start", "marker-mid", "marker-end"):
                value = self.css(value)
            elif (tag, key) in (("img", "src"), ("video", "poster")):
                value = self.url(asset(value, IMAGES))
            elif tag == "a" and key == "href" and re.match(r"(?i)^(?:https?://|mailto:)", value):
                continue  # Contact text survives. External links cannot navigate the frame.
            elif (tag, key) in (("video", "src"), ("source", "src"), ("a", "href")) and not value.startswith("#"):
                name = asset(value, VIDEOS)
                if name not in self.clips:
                    self.clips[name] = (len(self.clips), self.url(name))
                key, value = "data-sc-clip", str(self.clips[name][0])
            elif key in ("src", "poster", "href", "xlink:href"):
                if not (tag in ("a", "use") and key.endswith("href") and value.startswith("#")):
                    raise ValueError(f"unsupported {key} on <{tag}>")
            self.emit(f' {key}="{html.escape(value)}"')
        self.emit(">")
        if tag == "head":
            self.emit(CSP)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if tag not in VOID:
            self.handle_endtag(tag)

    def handle_data(self, data):
        if self.omit is not None:
            return
        if self.stack[-1:] == ["script"]:
            if data.strip():
                raise ValueError("inline scripts are unsupported")
        elif self.stack[-1:] == ["style"]:
            self.emit(self.css(data))
        else:
            self.emit(html.escape(data, quote=False))

    def handle_endtag(self, tag):
        if not self.stack or self.stack.pop() != tag:
            raise ValueError(f"unbalanced deck markup at </{tag}>")
        if self.omit is not None:
            if len(self.stack) < self.omit:
                self.omit = None
            return
        if tag == "script":
            return
        if tag == "video" and not self.video_source:
            raise ValueError("missing local video source")
        if tag == "body":
            self.font_notices()
            if self.clips:
                self.emit("<script>(()=>{const clips=[")
                for _, url in self.clips.values():
                    self.emit("'" + url + "',")
                self.emit("];" + CLIPS + "})();</script>")
            if self.engine:
                self.emit("<script>" + self.engine + "\n</script>")
        self.emit("</" + tag + ">")

    def pack(self):
        self.emit("<!doctype html>\n")
        self.feed(self.text("index.html"))
        self.close()
        if self.stack or self.sections != ["html", "head", "body"]:
            raise ValueError("expected a complete index.html with head and body")
        return self.out


def check(plugins):
    print("Local inventory only. Tools and plugins are not executed.")
    print("Python", sys.version.split()[0])
    print("Pillow", "found" if importlib.util.find_spec("PIL") else "missing")
    for name in ("ffmpeg", "ffprobe", "rsvg-convert", "chromium", "google-chrome"):
        print(name, "found" if shutil.which(name) else "missing")
    if plugins is None:
        print("Optional pipelines unchecked. Use --plugins with an explicit ai-plugins root.")
        return
    base = plugins if plugins.name == "arch-linux" else plugins / "plugins/arch-linux"
    found = False
    for name, tools in (("presentation-pipeline", ("deck", "build", "check")),
                        ("video-pipeline", ("title_card", "cutlist", "kit"))):
        missing = [tool for tool in tools if not (base / name / "tools" / (tool + ".py")).is_file()]
        print(name, "tools found" if not missing else "missing " + ", ".join(missing))
        found |= not missing
    if not found:
        raise ValueError("supply the ai-plugins checkout or its plugins/arch-linux directory")


def run(args):
    if args.action == "check":
        return check(args.plugins)
    path, out = args.source, args.output
    if args.action == "pack-deck":
        if out.suffix.lower() != ".html":
            raise ValueError("use an .html output")
        with directory(path) as root:
            data = Deck(root).pack()
        print("Audience copy only. No presenter, external contact links or speaker notes.")
    else:
        if path.suffix[1:].lower() not in VIDEOS or path.suffix.lower() != out.suffix.lower():
            raise ValueError("use matching .mp4 or .webm files")
        data = read(None, path, MAX)
        media_type(path.name, data)
    write(out, data)
