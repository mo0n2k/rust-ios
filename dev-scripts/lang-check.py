#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Checks the translations in res/lang/<code>.txt against the source.

  python dev-scripts/lang-check.py            what is missing and left over
  python dev-scripts/lang-check.py --missing  only the missing strings, as
                                              "English == " lines to fill in
  python dev-scripts/lang-check.py --list     every string found, with where
  python dev-scripts/lang-check.py lt pl      only these languages

It finds texts by reading the string literals in the Rust source, so it
guesses. res/lang/ignore.txt lists literals that need no translation, and after
a "+" texts that the code puts together, which do. New strings: run --missing,
fill in the lines and append them to each table (above its [game] line). Choose
{n} for numbers, {s} for names, {t} for text that has a translation itself.
Exits with 1 if anything is missing or broken.
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LANG = ROOT / "res" / "lang"
# Files outside the launcher whose text is translated too.
GAME = ["src/perf_overlay/waves.rs", "src/perf_overlay/combat/endless.rs", "src/perf_overlay/combat/towers.rs", "src/save_status.rs", "src/quit_prompt.rs", "src/custom_levels.rs", "src/custom_play.rs", "src/season.rs", "src/p2p/watch.rs", "src/p2p/game.rs", "src/p2p/room.rs", "src/p2p/proto.rs", "src/p2p/net.rs", "src/p2p/replay.rs", "src/looks.rs"]
# Crash reports are for the developers, and stay English.
SKIP = ["src/launcher/crash/"]

TOKEN = re.compile(
    r'//[^\n]*|/\*.*?\*/|b"(?:\\.|[^"\\])*"|c"(?:\\.|[^"\\])*"'
    r'|r(#*)"(?P<raw>.*?)"\1|"(?P<str>(?:\\.|[^"\\])*)"|'
    r"'(?:\\.[^']*|[^'\\])'",
    re.S,
)
# Text for logs, files, the system and tests, not for the screen.
NOT_SHOWN = re.compile(
    r"(?:\b(?:log|echo|println|eprintln|print|eprint|panic|assert|assert_eq|assert_ne|debug_assert"
    r"|unreachable|todo|log_dbg|concat|include_str|include_bytes|include_dir|env|option_env"
    r"|write|writeln|matches)!\s*\((?:[^()\"]|\([^()]*\))*"
    r"|\b(?:expect|args|arg|env|env_remove|var|var_os|set_var|join|strip_prefix|strip_suffix"
    r"|split_once|rsplit_once|starts_with|ends_with|contains|find|split|trim_start_matches"
    r"|trim_end_matches|header|get|extension|with_extension|remove|cfg|derive|feature|new_command|cfg_attr"
    r"|allow|raw)\(\s*&?)$"
)


def unescape(s):
    s = re.sub(r"\\\r?\n\s*", "", s)
    s = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda m: chr(int(m[1], 16)), s)
    for a, b in ((r"\n", "\n"), (r"\t", "\t"), (r"\"", '"'), (r"\'", "'"), ("\\\\", "\\")):
        s = s.replace(a, b)
    return s


def shape(s):
    """The text with every placeholder written the same way."""
    return re.sub(r"\{[^{}]*\}", "{}", s).replace("\n", "\\n").strip()


def shown(s):
    """Whether a literal reads like text for the player."""
    s = re.sub(r"\{[^{}]*\}", "{}", s)
    if not re.search(r"[A-Za-z]{2}", s) or s.startswith("http"):
        return False
    if re.search(r"[A-Za-z]_[A-Za-z]|::|^[./#-]|[<>]|=\{|\.(?:exe|txt|json|png|ipa|zip|rs)$", s):
        return False
    return bool(re.match(r"[A-Z\"0-9{(]", s) or " " in s)


def strip_tests(src):
    return re.split(r"\n#\[cfg\(test\)\]\s*\n\s*mod \w+ \{", src)[0]


def source_strings():
    files = [p for p in sorted((ROOT / "src/launcher").glob("**/*.rs")) if "_tests" not in p.name]
    for g in GAME:
        p = ROOT / g
        files += [p] if p.is_file() else sorted(p.glob("**/*.rs")) if p.is_dir() else []
    out = {}
    for p in files:
        if any(p.relative_to(ROOT).as_posix().startswith(s) for s in SKIP):
            continue
        src = strip_tests(p.read_text("utf-8"))
        for m in TOKEN.finditer(src):
            s = m["str"] if m["str"] is not None else m["raw"]
            if s is None:
                continue
            if m["str"] is not None:
                s = unescape(s)
            if not shown(s) or NOT_SHOWN.search(src[max(0, m.start() - 300) : m.start()]):
                continue
            line = src.count("\n", 0, m.start()) + 1
            out.setdefault(shape(s), f"{p.relative_to(ROOT).as_posix()}:{line}")
    return out


def read_table(path):
    """[(line number, English, translation)], and the broken lines."""
    rows, bad = [], []
    for n, line in enumerate(path.read_text("utf-8").splitlines(), 1):
        if line.strip() == "[game]":
            break  # the game's texts aren't in our source
        if not line.strip() or line.startswith("# "):
            continue
        if " == " not in line:
            bad.append(f"{path.name}:{n}: no ' == '")
            continue
        en, to = line.split(" == ", 1)
        rows.append((n, en.strip(), to.strip()))
    return rows, bad


def check(path, texts):
    rows, bad = read_table(path)
    seen = set()
    for n, en, to in rows:
        if en in seen:
            bad.append(f"{path.name}:{n}: twice: {en}")
        seen.add(en)
        holes = len(re.findall(r"\{[nst]\}", en))
        used = {int(k) for k in re.findall(r"\{(\d)\}", to)}
        if not to or re.search(r"\{(?!\d\})", to) or used - set(range(1, holes + 1)):
            bad.append(f"{path.name}:{n}: bad placeholders: {en} == {to}")
    have = {shape(en) for _, en, _ in rows}
    texts = {shape(t): t for t in texts}
    return (
        [t for s, t in texts.items() if s not in have],
        [en for _, en, _ in rows if shape(en) not in texts],
        bad,
    )


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    texts = source_strings()
    ignore = LANG / "ignore.txt"
    if ignore.exists():
        for line in ignore.read_text("utf-8").splitlines():
            if not line.startswith("+ "):
                texts.pop(line.strip(), None)
        for line in ignore.read_text("utf-8").splitlines():
            if line.startswith("+ "):
                texts[line[2:].strip()] = "res/lang/ignore.txt"
    if "--list" in sys.argv:
        for t, where in texts.items():
            print(f"{where}\t{t}")
        return 0
    failed = False
    for path in sorted(LANG.glob("*.txt")):
        if path.stem == "ignore" or (args and path.stem not in args):
            continue
        missing, extra, bad = check(path, texts)
        failed |= bool(missing or bad)
        if "--missing" in sys.argv:
            print(f"# {path.stem}")
            for t in missing:
                print(f"{t} == ")
            continue
        print(f"{path.stem}: {len(missing)} missing, {len(extra)} left over, {len(bad)} broken")
        for head, items in (("missing", missing), ("left over", extra), ("broken", bad)):
            for t in items:
                print(f"  {head}: {t}")
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
