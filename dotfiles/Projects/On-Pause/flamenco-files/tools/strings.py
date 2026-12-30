#!/usr/bin/env python3
"""Collect the texts to translate from src/ into lang/files.pot, and say what the
translations in lang/*.po still lack.

  tools/strings.py            write files.pot, list what's missing
  tools/strings.py --check    only list; fails if files.pot is out of date

To start a language, copy files.pot to lang/xx.po and fill in the msgstr lines.
"""
import re
import sys
from pathlib import Path

root = Path(__file__).resolve().parent.parent
TEXT = r'"((?:[^"\\]|\\.)*)"'
ONE = [rf"\b(?:tr|mark)\(\s*{TEXT}", rf"\btrf!\(\s*{TEXT}", rf"\b(?:item|sort)\(\s*[^,\n]*,\s*{TEXT}"]
MANY = rf"\btrn!\(\s*[^\"]*?{TEXT},\s*{TEXT}"

found = {}
for f in sorted((root / "src").glob("*.rs")):
    code = f.read_text().split("#[cfg(test)]")[0]
    code = re.sub(r"^\s*//.*$", "", code, flags=re.M)
    hits = [(m.start(), m[1], None) for p in ONE for m in re.finditer(p, code)]
    hits += [(m.start(), m[1], m[2]) for m in re.finditer(MANY, code)]
    if f.name == "access.rs":  # the names of buttons go through one tr()
        part = code[code.index("fn name("):code.index("fn field(")]
        hits += [(m.start(), m[1], None) for m in re.finditer(rf"=>\s*{TEXT}", part)]
    for at, one, many in sorted(hits):
        if re.search(r"[A-Za-z]{2}", re.sub(r"\{\w*\}", "", one)):
            old = found.setdefault(one, [f.name, many])
            old[1] = old[1] or many

out = ['msgid ""', 'msgstr ""', '"Content-Type: text/plain; charset=UTF-8\\n"', '"Plural-Forms: nplurals=2; plural=(n != 1);\\n"', ""]
for one, (name, many) in found.items():
    out += [f"#: src/{name}"] + (["#, brace-format"] if "{" in one else []) + [f'msgid "{one}"']
    out += [f'msgid_plural "{many}"', 'msgstr[0] ""', 'msgstr[1] ""', ""] if many else ['msgstr ""', ""]
pot, text, bad = root / "lang/files.pot", "\n".join(out), False
if "--check" in sys.argv:
    if not pot.exists() or pot.read_text() != text:
        print("lang/files.pot is out of date: run tools/strings.py")
        bad = True
else:
    pot.write_text(text)
    print(f"{len(found)} texts")
for po in sorted((root / "lang").glob("*.po")):
    have = dict(re.findall(rf'^msgid {TEXT}\n(?:msgid_plural .*\n)?msgstr(?:\[0\])? {TEXT}', po.read_text(), re.M))
    for t in found:
        if not have.get(t):
            print(f"{po.name} lacks: {t}")
    for t in have:
        if t and t not in found:
            print(f"{po.name} has one that's not used: {t}")
sys.exit(bad)
