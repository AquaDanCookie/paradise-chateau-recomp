"""Writes THIRD-PARTY-LICENSES.txt for every crate linked into the Linux and Windows builds.

Usage: python3 tools/licenses.py <godot source folder>
"""
import collections, json, pathlib, subprocess, sys

root = pathlib.Path(__file__).resolve().parent.parent
godot = pathlib.Path(sys.argv[1])
used = {}
for target in ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"):
    meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target], cwd=root))
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo = [p["id"] for p in meta["packages"] if p["name"] == "paradise-chateau-recomp"]
    seen = set()
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    for p in meta["packages"]:
        if p["id"] in seen and p["id"] not in meta["workspace_members"]:
            used[p["name"], p["version"]] = p

texts = collections.OrderedDict()
def add(name, text):
    texts.setdefault(text.strip().replace("\r\n", "\n"), []).append(name)

add("Godot Engine (navigation, layout and class data were ported from its source)", (godot / "LICENSE.txt").read_text())
add("Jolt Physics (character movement was ported from its source)", (godot / "thirdparty/jolt_physics/LICENSE").read_text())
add("FreeType (glyph rasterizing was ported from its source, used under the FreeType License)", (godot / "thirdparty/freetype/FTL.TXT").read_text())
for (name, version), p in sorted(used.items()):
    folder = pathlib.Path(p["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "UNLICENSE", "NOTICE")))
    label = f"{name} {version} ({p['license']})"
    if name == "imgui-sys":
        for f in sorted(folder.glob("third-party/imgui-master/**/LICENSE*")):
            add("Dear ImGui" if f.parent.name == "imgui" else "cimgui", f.read_text())
    if not files:
        add(label, "No licence file is shipped with this crate. See " + (p["repository"] or f"https://crates.io/crates/{name}"))
    for f in files:
        add(label, f.read_text(errors="replace"))

out = ["Paradise Chateau Recompiled includes the following third-party software.\n"]
for text, names in texts.items():
    out.append("=" * 78 + "\n" + "\n".join(dict.fromkeys(names)) + "\n" + "-" * 78 + "\n\n" + text + "\n")
(root / "THIRD-PARTY-LICENSES.txt").write_text("\n".join(out))
print(len(used), "crates,", len(texts), "texts")
