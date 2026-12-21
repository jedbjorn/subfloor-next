"""Published documentation links shared by disposable test fixtures."""
from pathlib import Path


def site_base():
    return (Path(__file__).resolve().parents[1] / "docs/site-url.txt").read_text().strip()


def docs_url(path=""):
    base = site_base()
    if "/blob/main/" in base:
        page, separator, anchor = path.partition("#")
        if page in ("", "index.html", "guide/index.html"):
            page = "docs/README.md"
        else:
            assert page.startswith("help/") and page.endswith(".html"), page
            page = "docs/" + page.removeprefix("help/").removesuffix(".html") + ".md"
        path = page + separator + anchor
    return base + path
