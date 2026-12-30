"""Appends global enums, singletons and utility names from extension_api.json to api.txt."""
import json, sys

d = json.load(open(sys.argv[1]))
with open(sys.argv[2], "a") as o:
    o.write("global " + " ".join(f"{v['name']}={v['value']}" for e in d["global_enums"] for v in e["values"]) + "\n")
    o.write("genum " + " ".join(f"{e['name']}{{{','.join(v['name'] for v in e['values'])}}}" for e in d["global_enums"]) + "\n")
    o.write("singletons " + " ".join(s["name"] for s in d["singletons"]) + "\n")
    o.write("utility " + " ".join(s["name"] for s in d["utility_functions"]) + "\n")
    o.write("builtin " + " ".join(b["name"] for b in d["builtin_classes"]) + "\n")
