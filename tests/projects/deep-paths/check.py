from pathlib import Path

example = Path(
    "example-first-level-of-the-project"
    "/example-second-level-of-the-project"
    "/example-third-level-of-the-project"
    "/example-fourth-level-of-the-project"
    "/example-input-with-a-long-file-name.txt"
)
assert example.read_text(encoding="utf-8").strip() == "example payload"
output = example.with_name("example-generated-output.txt")
output.write_text(example.read_text(encoding="utf-8"), encoding="utf-8")
assert output.read_bytes() == example.read_bytes()
