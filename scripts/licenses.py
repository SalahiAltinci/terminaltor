#!/usr/bin/env python3
"""Writes assets/Licenses.txt: the notices of all libraries that are part of the app.

Run it again whenever Cargo.lock changes."""

import json
import re
import subprocess
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
NOTICE = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense)", re.IGNORECASE)


def cargo(*arguments):
    command = ["cargo", *arguments, "--locked"]
    return subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def address(package):
    source = package["source"]
    if source.startswith("git+"):
        repository, commit = source.removeprefix("git+").split("#")
        return f"{repository.split('?')[0]}/tree/{commit}"
    return f"https://crates.io/crates/{package['name']}/{package['version']}"


used = set()
for target in TARGETS:
    tree = cargo("tree", "--edges=normal", f"--target={target}", "--prefix=none", "--format={p}")
    for line in tree.splitlines():
        if line:
            name, version = line.split()[:2]
            used.add((name, version.removeprefix("v")))

packages = []
texts = defaultdict(list)
for package in json.loads(cargo("metadata", "--format-version=1"))["packages"]:
    name, version = package["name"], package["version"]
    if (name, version) not in used or name == "terminaltor":
        continue
    packages.append(package)
    folder = Path(package["manifest_path"]).parent
    for path in sorted(folder.iterdir()):
        if NOTICE.match(path.name) and path.is_file():
            text = path.read_text(encoding="utf-8", errors="replace").strip()
            texts["\n".join(line.rstrip() for line in text.splitlines())].append(f"{name} {version}")

packages.sort(key=lambda it: (it["name"], it["version"]))
line = "=" * 80
out = [
    "Terminaltor contains these libraries. Their source code is at the addresses below, unchanged.",
    "",
]
for it in packages:
    out.append(f"{it['name']} {it['version']}, {it['license'] or 'see below'}")
    out.append(f"    {address(it)}")
for text, names in sorted(texts.items(), key=lambda it: sorted(it[1])):
    out += ["", line, ", ".join(sorted(set(names))), line, "", text]
(ROOT / "assets/Licenses.txt").write_text("\n".join(out) + "\n", encoding="utf-8")
missing = [it["name"] for it in packages if not any(f"{it['name']} {it['version']}" in n for n in texts.values())]
print(f"{len(packages)} libraries, {len(texts)} different texts, without a text of their own: {', '.join(missing)}")
