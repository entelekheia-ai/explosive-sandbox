#!/usr/bin/env python3
"""Prints the hashes `src/packages/npm/pnpm.rs` knows pnpm's scripts by, from the scripts in the files given.

Install a package with a command and one with a program with the pnpm to add, then give their files in `node_modules/.bin`.
A script is hashed with its folders, its target and its last comment taken out, as `template` in `src/packages/npm/pnpm.rs` does.
"""
import hashlib
import re
import sys

START = 'if [ -z "$NODE_PATH" ]; then\n  export NODE_PATH='
ELSE = "\nelse\n  export NODE_PATH="
TARGETS = [('"$basedir_abs"/\'', "'"), ('"$basedir_abs/', '"'), ('"$basedir/', '"')]


def forms(folders):
    def at(f, wrap):
        return f'"$basedir_abs"/\'{f[len("$basedir_abs/"):]}\'' if wrap and f.startswith("$basedir_abs/") else f

    whole = ":".join(folders)
    joined = ":".join(at(f, True) for f in folders)
    return [
        ("a", f'"{whole}"', f'"{whole}:$NODE_PATH"'),
        ("b", f"'{whole}'", f"'{whole}':\"$NODE_PATH\""),
        ("c", joined, f'{joined}:"$NODE_PATH"'),
    ]


def template(text):
    head, rest = text.split(START, 1)
    first, rest = rest.split("\n", 1)
    folders = re.sub(r"[\"']", "", first).split(":")
    form, one, two = next(f for f in forms(folders) if f[1] == first)
    before = ELSE[1:] + two + "\n"
    if not rest.startswith(before):
        raise ValueError("another second line")
    rest = rest[len(before):]
    comment = re.search(r"# cmd-shim-target=(.*)\n\Z", rest)
    if comment:
        rest = rest[: comment.start(1)] + "\x03\n"
    at, close = max(((rest.rfind(p) + len(p), c) for p, c in TARGETS if p in rest))
    target = rest[at : rest.index(close, at)]
    return head + f"\x01{form}" + rest.replace(target, "\x02")


if __name__ == "__main__":
    for path in sys.argv[1:]:
        print(hashlib.sha256(template(open(path).read()).encode()).hexdigest(), path)
