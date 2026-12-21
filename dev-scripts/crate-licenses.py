"""Collects the licence texts of every Rust crate built into the programs.

  python dev-scripts/crate-licenses.py <output.txt>

Reads `cargo metadata` for this machine's target, so run it where you build.
Identical texts are printed once, with every crate they cover.
"""
import json
import pathlib
import re
import subprocess
import sys

host = re.search(r"host: (\S+)", subprocess.check_output(["rustc", "-vV"], text=True)).group(1)
meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", host]
    )
)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

# Everything reachable through normal dependencies: build and test tools
# aren't part of the programs.
todo, used = [meta["resolve"]["root"]], set()
while todo:
    at = todo.pop()
    if at in used:
        continue
    used.add(at)
    for dep in nodes[at]["deps"]:
        if any(k["kind"] is None for k in dep["dep_kinds"]):
            todo.append(dep["pkg"])

texts, bare = {}, []
for key in sorted(used, key=lambda k: packages[k]["name"]):
    p = packages[key]
    if p["source"] is None:
        continue  # part of this project
    name = f'{p["name"]} {p["version"]}'
    folder = pathlib.Path(p["manifest_path"]).parent
    files = [
        f
        for f in sorted(folder.iterdir())
        if f.is_file() and re.match(r"(licen[sc]e|copying|copyright|notice|unlicense)", f.name, re.I)
    ]
    if not files:
        bare.append(f'{name}: {p["license"]}, by {", ".join(p["authors"]) or "its contributors"}'
                    f' ({p["repository"] or "https://crates.io/crates/" + p["name"]})')
    for f in files:
        text = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
        texts.setdefault(text, []).append(f"{name} ({p['license']})")

with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as out:
    out.write("Licences of the Rust libraries built into Spice Launcher and touchHLE.\n")
    if bare:
        out.write("\nThese don't ship a licence file of their own; the standard text of the named\n"
                  "licence applies (each is also printed below or in this folder):\n\n")
        out.writelines(f"  {b}\n" for b in bare)
    for text, crates in texts.items():
        out.write("\n" + "=" * 78 + "\n" + "\n".join(dict.fromkeys(crates)) + "\n" + "-" * 78 + "\n\n" + text + "\n")
print(f"{len(used)} packages, {len(texts)} texts, {len(bare)} without a file")
