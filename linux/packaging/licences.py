"""Prints the licences of everything that is compiled into the app: licences.py > file"""
import json
import pathlib
import re
import subprocess

here = pathlib.Path(__file__).parent.parent
ask = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform"]
host = re.search(r"host: (\S+)", subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout)[1]
data = json.loads(subprocess.run([*ask, host], cwd=here, capture_output=True, check=True).stdout)
packages = {p["id"]: p for p in data["packages"]}
nodes = {n["id"]: n for n in data["resolve"]["nodes"]}

# what only runs while building is not in the app
used, waiting = set(), [i for i, p in packages.items() if p["name"] == "pipup-desktop"]
while waiting:
    if (one := waiting.pop()) in used:
        continue
    used.add(one)
    is_macro = any("proc-macro" in t["kind"] for t in packages[one]["targets"])
    if not is_macro:
        waiting += [d["pkg"] for d in nodes[one]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]

texts = {}
for package in sorted((packages[i] for i in used if packages[i]["source"]), key=lambda p: p["name"]):
    folder = pathlib.Path(package["manifest_path"]).parent
    name = f"{package['name']} {package['version']} ({package['license'] or 'see below'}) {package['repository'] or ''}".strip()
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and re.match(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense)", f.name)]
    for text in {f.read_text(errors="replace").strip() for f in files} or {"No licence file of its own; the licence is named above."}:
        texts.setdefault(text, []).append(name)
print("PiPup-desktop contains these libraries. Their source code is on https://crates.io in the versions named here.")
for text, names in sorted(texts.items(), key=lambda t: t[1]):
    print("\n" + "=" * 100, *names, "-" * 100, text, sep="\n")
