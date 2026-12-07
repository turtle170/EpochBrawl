#!/usr/bin/env python3
"""Write the licence notices for everything shipped inside a build.

Usage: notices.py <rust-target> <dotnet-publish-folder> <output-file>
"""
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NAMES = ("license", "licence", "copying", "notice", "unlicense", "third-party-notices")

MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
of the Software, and to permit persons to whom the Software is furnished to do
so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def licence_files(folder):
    return sorted(f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(NAMES))


def read(path):
    return path.read_text(encoding="utf-8", errors="replace").strip()


def field(spec, tag):
    found = re.search(rf"<{tag}[^>]*>(.*?)</{tag}>", spec, re.S)
    return found[1].strip() if found else ""


def entry(title, licence, holders, folder):
    """One section: the package's own licence files, or what its metadata says."""
    out = ["=" * 78, f"{title}  ({licence})", "=" * 78, ""]
    files = licence_files(folder)
    for f in files:
        out += [read(f), ""]
    if not files:
        out += [f"Copyright (c) {holders}", ""]
        if "MIT" in licence:
            out += [MIT, ""]
        elif "Apache-2.0" in licence:
            out += ["Licensed under the Apache License 2.0, reproduced at the end of this file.", ""]
        else:
            sys.exit(f"no licence text for {title}: {licence}")
    return out


def cargo(*args):
    return subprocess.run(["cargo", *args, "--manifest-path", str(ROOT / "engine" / "Cargo.toml")],
                          check=True, capture_output=True, text=True, encoding="utf-8").stdout


def rust(target):
    packages = {(p["name"], p["version"]): p for p in json.loads(cargo("metadata", "--format-version", "1"))["packages"]}
    tree = cargo("tree", "-e", "normal", "--target", target, "--prefix", "none", "-f", "{p}")
    used = set()
    for line in tree.splitlines():
        if line and "(proc-macro)" not in line:
            name, version = line.split()[:2]
            used.add((name, version.lstrip("v")))
    # Luau's C++ is compiled in by a build dependency, which the tree above leaves out.
    used |= {key for key in packages if key[0] == "luau0-src"}
    out = []
    for key in sorted(used):
        p = packages[key]
        if p["source"]:
            holders = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p["authors"]) or f"the {p['name']} authors"
            out += entry(f"{p['name']} {p['version']}", p["license"], holders, Path(p["manifest_path"]).parent)
    return out


def dotnet(publish):
    store = Path(os.environ.get("NUGET_PACKAGES") or Path.home() / ".nuget" / "packages")
    deps = json.loads((publish / "EpochBrawl.deps.json").read_text(encoding="utf-8-sig"))
    out = []
    for key, library in sorted(deps["libraries"].items()):
        if library["type"] not in ("package", "runtimepack"):
            continue
        name, version = key.split("/")
        name = name.removeprefix("runtimepack.")
        folder = store / name.lower() / version.lower()
        spec = read(folder / f"{name.lower()}.nuspec") if (folder / f"{name.lower()}.nuspec").exists() else ""
        licence = field(spec, "license") if 'type="expression"' in spec else "see the text below"
        out += entry(f"{name} {version}", licence, field(spec, "copyright") or field(spec, "authors"), folder)
    return out


def main():
    target, publish, output = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
    text = [
        "EpochBrawl includes the following third-party software.",
        "",
        "This software is based in part on the work of the Independent JPEG Group.",
        "",
        *rust(target),
        *dotnet(publish),
        "=" * 78,
        "Apache License 2.0",
        "=" * 78,
        "",
        read(ROOT / "LICENSE"),
        "",
    ]
    output.write_text("\n".join(text), encoding="utf-8")


if __name__ == "__main__":
    main()
