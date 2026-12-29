import json, subprocess, sys, re
allow = {"Apache-2.0","Apache-2.0 WITH LLVM-exception","BSD-3-Clause","BSL-1.0","ISC","MIT","Unicode-3.0","Zlib"}
meta = json.loads(subprocess.check_output(["cargo","metadata","--format-version","1"]+sys.argv[2:]))
pk = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
root = [i for i in pk if pk[i]["name"] == sys.argv[1]][0]
seen=set(); st=[root]
while st:
    i=st.pop()
    if i in seen: continue
    seen.add(i)
    for d in nodes[i]["deps"]:
        if any(k["kind"] in (None,) for k in d["dep_kinds"]): st.append(d["pkg"])
def ok(l):
    if not l: return False
    for alt in re.split(r"\s+OR\s+|/", l.replace("(","").replace(")","")):
        parts = [p.strip() for p in re.split(r"\s+AND\s+", alt)]
        if all(p in allow for p in parts): return True
    return False
for i in sorted(seen, key=lambda i: pk[i]["name"]):
    l = pk[i]["license"]
    if not ok(l): print("  ", pk[i]["name"], pk[i]["version"], l)
