"""Checks a file made for the launcher's Workshop and adds it to the catalogue.

  python dev-scripts/workshop-add.py <file> --about "One line about it"
  python dev-scripts/workshop-add.py --remove <id>
  python dev-scripts/workshop-add.py --check

<file> is the .zip from the issue, or the file inside it. The name and the
nickname come from the file; --name and --author replace them in the
catalogue, and --id picks another id (default: made from the name). The same
id again replaces that item. --check checks the whole catalogue.

The rules are the ones in src/launcher/workshop.rs, themes.rs and
shared_save.rs. Nothing is uploaded: commit docs/workshop yourself.
"""
import argparse
import hashlib
import json
import pathlib
import re
import sys
import unicodedata
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent / "docs" / "workshop"
INDEX = ROOT / "index.json"
MAX_NAME, MAX_ABOUT, MAX_ITEMS, MAX_INDEX = 32, 160, 500, 512 * 1024


def need(ok, why):
    if not ok:
        sys.exit(f"Not accepted: {why}")


def plain(text, longest, what, empty_ok=False):
    need(isinstance(text, str), f"{what} is not text")
    need(text == text.strip() and len(text) <= longest, f"{what} is too long or has spaces around it")
    need(text or empty_ok, f"{what} is empty")
    odd = [c for c in text if unicodedata.category(c) in ("Cc", "Cf", "Co", "Cn", "Zl", "Zp")
           or "\ufe00" <= c <= "\ufe0f"]
    need(not odd, f"{what} has invisible characters")
    return text


def read_json(data, fmt):
    try:
        # Constants such as NaN are not JSON, and the launcher refuses them.
        v = json.loads(data.decode("utf-8"), parse_constant=lambda c: sys.exit(f"Not accepted: {c}"))
    except ValueError as e:
        sys.exit(f"Not accepted: not a JSON file ({e})")
    need(isinstance(v, dict) and v.get("format") == fmt and v.get("version") == 1, f"not a {fmt} file")
    plain(v.get("name"), MAX_NAME, "the name in the file")
    plain(v.get("author", ""), MAX_NAME, "the nickname in the file", True)
    return v


def check_theme(data):
    v = read_json(data, "spicetheme")
    colors = []
    for k in ("accent", "panel", "sidebar", "cards"):
        need(re.fullmatch(r"#[0-9a-fA-F]{6}", str(v.get(k))), f"the {k} colour is wrong")
        colors.append([int(v[k][i:i + 2], 16) for i in (1, 3, 5)])

    def light(c):
        c = [x / 255 for x in c]
        c = [x / 12.92 if x <= 0.03928 else ((x + 0.055) / 1.055) ** 2.4 for x in c]
        return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]

    r, g, b = colors[2]
    text = (0x1C, 0x1F, 0x25) if 0.299 * r + 0.587 * g + 0.114 * b > 140 else (0xE2, 0xE6, 0xEC)
    for c in colors[1:]:
        a, b = sorted((light(c), light(text)))
        need((b + 0.05) / (a + 0.05) >= 4.5, "text would be hard to read on these colours")
    return v


def check_save(data):
    v = read_json(data, "spicesave")
    player = v.get("player")
    need(isinstance(player, dict) and "xppoints" in player, "there is no progress in it")

    def number(n):
        return type(n) in (int, float) and 0 <= n <= 1e9

    def key(k):
        return isinstance(k, str) and re.fullmatch(r"[ -~]{1,48}", k) is not None

    for k, x in player.items():
        if k in ("xppoints", "spice", "specpoints", "specialability", "lastlocation") \
                or re.fullmatch(r"up_[a-z_]{0,45}", k):
            ok = number(x)
        elif k in ("stats", "medals", "earnedStars", "dress"):
            ok = isinstance(x, dict) and len(x) <= 2000 and all(key(a) and number(b) for a, b in x.items())
        elif k == "unlocks":
            ok = isinstance(x, list) and len(x) <= 2000 and all(map(key, x))
        else:
            ok = False
        need(ok, f"\"{k}\" does not belong in a shared save")
    return v


# Kind: (ending, most bytes, check). A new kind needs its check here too.
KINDS = {
    "theme": ("spicetheme", 4096, check_theme),
    "save": ("spicesave", 256 * 1024, check_save),
}


def from_file(path):
    """The file's ending and bytes, taken out of a .zip if it is in one."""
    biggest = max(k[1] for k in KINDS.values())
    if path.suffix.lower() == ".zip":
        with zipfile.ZipFile(path) as z:
            entries = z.infolist()
            need(len(entries) == 1, "the .zip must hold exactly one file")
            need(entries[0].file_size <= biggest, "the file is too big")
            with z.open(entries[0]) as f:
                data = f.read(biggest + 1)
            name = entries[0].filename
    else:
        with open(path, "rb") as f:
            data = f.read(biggest + 1)
        name = path.name
    need(len(data) <= biggest, "the file is too big")
    return name.rsplit(".", 1)[-1].lower(), data


def check_item(item, data):
    need(item.get("kind") in KINDS, "unknown kind")
    ext, most, check = KINDS[item["kind"]]
    ident = item.get("id")
    need(isinstance(ident, str) and re.fullmatch(r"[a-z0-9][a-z0-9-]{0,47}", ident)
         and not ident.startswith("own-"), f"\"{ident}\" can't be an id (a-z, 0-9 and -, not own-...)")
    need(item.get("file") == f"files/{ident}.{ext}", "wrong file path")
    plain(item.get("name"), MAX_NAME, "the name")
    plain(item.get("author"), MAX_NAME, "the nickname", True)
    plain(item.get("about"), MAX_ABOUT, "the description")
    need(0 < len(data) <= most, "the file is empty or too big")
    need(item.get("size") == len(data), "wrong size")
    need(item.get("sha256") == hashlib.sha256(data).hexdigest(), "wrong SHA-256")
    check(data)


def load():
    index = json.loads(INDEX.read_text("utf-8")) if INDEX.exists() else {"version": 1, "items": []}
    need(index.get("version") == 1, "unknown catalogue version")
    return index


def save(index):
    index["items"].sort(key=lambda i: (i["kind"] != "theme", i["kind"], i["name"].lower()))
    text = json.dumps(index, indent=2, ensure_ascii=False) + "\n"
    need(len(index["items"]) <= MAX_ITEMS and len(text.encode()) <= MAX_INDEX, "the catalogue is full")
    INDEX.write_bytes(text.encode())


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("file", nargs="?", type=pathlib.Path)
    p.add_argument("--about")
    p.add_argument("--name")
    p.add_argument("--author")
    p.add_argument("--id")
    p.add_argument("--remove", metavar="ID")
    p.add_argument("--check", action="store_true")
    a = p.parse_args()
    if sum(map(bool, (a.file, a.remove, a.check))) != 1:
        p.error("give a file, --remove or --check")
    index = load()

    if a.check:
        seen = set()
        for item in index["items"]:
            print(item.get("id"))
            need(item.get("id") not in seen, "the id is used twice")
            seen.add(item.get("id"))
            need(re.fullmatch(r"files/[a-z0-9-]+\.[a-z]+", str(item.get("file"))), "wrong file path")
            check_item(item, (ROOT / item["file"]).read_bytes())
        extra = {f"files/{f.name}" for f in (ROOT / "files").iterdir()} - {i["file"] for i in index["items"]}
        need(not extra, f"not in the catalogue: {', '.join(sorted(extra))}")
        print("The catalogue is fine.")
        return

    if a.remove:
        gone = [i for i in index["items"] if i["id"] == a.remove]
        need(gone, "there is no item with that id")
        index["items"].remove(gone[0])
        save(index)
        (ROOT / gone[0]["file"]).unlink(missing_ok=True)
        print(f"Removed {a.remove}.")
        return

    if not a.about:
        p.error("--about is needed")
    ext, data = from_file(a.file)
    kind = next((k for k, v in KINDS.items() if v[0] == ext), None)
    need(kind, f"the Workshop has no .{ext} files")
    inside = KINDS[kind][2](data)
    name = a.name or inside["name"]
    ident = a.id or re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")
    item = {
        "id": ident,
        "kind": kind,
        "name": name,
        "author": inside.get("author", "") if a.author is None else a.author,
        "about": a.about,
        "file": f"files/{ident}.{ext}",
        "size": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
    }
    check_item(item, data)
    old = [i for i in index["items"] if i["id"] == ident]
    need(not old or old[0]["kind"] == kind, "an item of another kind has this id: use --id")
    index["items"] = [i for i in index["items"] if i["id"] != ident] + [item]
    (ROOT / "files").mkdir(parents=True, exist_ok=True)
    (ROOT / item["file"]).write_bytes(data)
    save(index)
    print(("Replaced" if old else "Added") + f" {kind} \"{name}\" by \"{item['author']}\" as {ident}.")


main()
