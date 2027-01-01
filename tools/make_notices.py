#!/usr/bin/env python3
"""Make THIRD-PARTY-NOTICES.txt: the notices of everything in emu that others wrote.

    python tools/make_notices.py [--check]

The first part (tables and fonts in this repository) is packaging/notices-own.txt. The
second lists the Rust crates that end up in the programs (desktop, web, Android and the
MCP server, on every platform), with the license texts that come with them, as cargo
has them on this computer (`cargo fetch` first). Run it again when Cargo.lock changes;
--check only tells whether the file lists the crates of the current Cargo.lock.
"""

import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-NOTICES.txt"
NAMES = re.compile(r"^(un)?licen[cs]e|^copying|^notice|^copyright|^(ofl|ufl)\b", re.I)
RULE = "=" * 78


def crates():
    """The crates that are linked in: normal dependencies, all targets."""
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT, check=True, capture_output=True).stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    members = set(meta["workspace_members"])
    seen, todo = set(), list(members)
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):
                todo.append(d["pkg"])
    return sorted((packages[i] for i in seen - members), key=lambda p: (p["name"], p["version"]))


def texts(package):
    """The license files of a crate, as text."""
    folder = Path(package["manifest_path"]).parent
    found = []
    for f in sorted(folder.rglob("*")):
        rel = f.relative_to(folder)
        if f.is_file() and NAMES.match(f.name) and f.suffix.lower() in ("", ".txt", ".md", ".mit", ".apache", ".apache2") \
                and not {"target", "tests", "examples"} & set(rel.parts):
            t = f.read_bytes().decode("utf-8", "replace").replace("\r\n", "\n").strip("\n")
            found.append("\n".join(line.rstrip() for line in t.split("\n")))
    return found


def key(text):
    return re.sub(r"\s+", " ", text).strip().lower()


def main():
    packages = crates()
    lines = [f"  {p['name']} {p['version']}  ({p['license'] or 'see its text'})" for p in packages]
    if "--check" in sys.argv[1:]:
        have = OUT.read_text(encoding="utf-8").split("\n")
        missing = [l for l in lines if l not in have]
        print("\n".join(["not in the file:"] + missing) if missing else "up to date")
        return 1 if missing else 0

    users, body, without = defaultdict(list), {}, []
    for p in packages:
        found = texts(p)
        if not found:
            without.append(p)
        for t in found:
            k = key(t)
            body.setdefault(k, t)
            if p["name"] not in users[k]:
                users[k].append(p["name"])

    out = [(ROOT / "packaging" / "notices-own.txt").read_text(encoding="utf-8").rstrip("\n"), "", RULE,
           "2. Rust crates", RULE, "",
           "Programs built from this repository contain these crates (which ones depends on the",
           "platform), each under the license given. The texts follow.", ""]
    out += lines
    if without:
        out += ["", "These come without a license file of their own. The license named above applies (the",
                "texts of all of them are below), and their authors are:", ""]
        for p in without:
            out.append(f"  {p['name']}: {', '.join(re.sub(r' *<[^>]*>', '', a) for a in p['authors']) or 'the ' + p['name'] + ' developers'}"
                       + (f"  {p['repository']}" if p["repository"] else ""))
    for k in sorted(users, key=lambda k: (-len(users[k]), users[k][0])):
        out += ["", "-" * 78, "Used by: " + ", ".join(users[k]), "-" * 78, "", body[k]]
    OUT.write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")
    print(f"{OUT.name}: {len(packages)} crates, {len(body)} texts, {len(without)} without a text, {OUT.stat().st_size} bytes")
    for p in without:
        print("  no text:", p["name"], p["license"])
    return 0


if __name__ == "__main__":
    sys.exit(main())
