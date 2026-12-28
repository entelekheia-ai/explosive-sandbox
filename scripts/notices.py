#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Prints the licences of what is linked into the app: every crate of the binding for the Mac, with the texts that it came with.

    scripts/notices.py > Licenses.txt

Fails when a crate has no licence text and none is given for it here, so that a new dependency cannot come in without one.
"""
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
PACKAGE = "explosive-sandbox-ffi"
TARGET = "aarch64-apple-darwin"
# The texts of the projects whose crates come with none, from their repositories.
GIVEN = {
    "https://github.com/mozilla/uniffi-rs": "scripts/licences/uniffi.txt",
    "https://github.com/Nugine/simd": "scripts/licences/simd.txt",
    "https://github.com/entelekheia-ai/ref-id": "LICENSE",
}


def cargo(*arguments):
    done = subprocess.run(["cargo", *arguments, "--locked"], cwd=ROOT, check=True, capture_output=True, text=True)
    return done.stdout


def built():
    """Every crate that a feature that is on asks for, as `name version`. What `metadata` gives has the others too."""
    lines = cargo("tree", "-p", PACKAGE, "--target", TARGET, "-e", "normal", "--prefix", "none", "--format", "{p}").splitlines()
    return {" ".join(line.split()[:2]).replace(" v", " ") for line in lines if line}


def linked(metadata):
    """The packages in the program: what the binding needs at run time, without the crates that only compile."""
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    ours = set(metadata["workspace_members"])
    left = [i for i in ours if packages[i]["name"] == PACKAGE]
    found = {}
    while left:
        one = left.pop()
        if one in found or any("proc-macro" in t["kind"] for t in packages[one]["targets"]):
            continue
        found[one] = packages[one]
        left += [d["pkg"] for d in nodes[one]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    on = built()
    found = {i: p for i, p in found.items() if i not in ours and f"{p['name']} {p['version']}" in on}
    return sorted(found.values(), key=lambda p: (p["name"], p["version"]))


def texts(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    names = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT", "UNLICENSE")
    files = [f for f in folder.iterdir() if f.is_file() and f.name.upper().startswith(names)]
    return [f.read_text(errors="replace").strip() for f in sorted(files)]


def main():
    packages = linked(json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET)))
    # A crate with no text has that of another of its project.
    of_project = {p["repository"]: found for p in packages if (found := texts(p))}
    of_project |= {project: [(ROOT / file).read_text().strip()] for project, file in GIVEN.items()}
    shared, bare = {}, []
    for package in packages:
        found = texts(package) or of_project.get((package["repository"] or "").removesuffix("/"))
        if not found:
            bare.append(package)
        # Many crates come with the same text, which is printed once.
        for text in found:
            shared.setdefault(text, []).append(package)
    if bare:
        for p in bare:
            print(f"{p['name']} {p['version']} ({p['license']}) has no licence text: {p['repository']}", file=sys.stderr)
        sys.exit(1)
    print("Explosive Sandbox has these libraries in it. Each is under its own licence.\n")
    print("Sparkle: MIT, with the parts that its text names, https://github.com/sparkle-project/Sparkle")
    for p in packages:
        print(f"{p['name']} {p['version']}: {p['license']}, {p['repository'] or 'crates.io'}")
    print(f"\n{'-' * 78}\nSparkle\n\n{(ROOT / 'scripts/licences/sparkle.txt').read_text().strip()}")
    for text, of in shared.items():
        print(f"\n{'-' * 78}\n{', '.join(sorted({p['name'] for p in of}))}\n\n{text}")


main()
