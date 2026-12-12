#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Runs a test corpus (tests/corpus/*.txt) against birdokulo and, for comparison, Photon and Nominatim (docs/spec.md § 8):
# the top answer of each, the distance between them and the time. With --check, only birdokulo, against the expected
# answers of the corpus; exit status 1 if one differs. The public services are asked once a second, as
# their usage policies ask, with a neutral user agent; their answers are OpenStreetMap data (ODbL) and are kept out of
# the repository – write them where --out says.
#   scripts/compare.py <corpus> [--birdokulo=http://127.0.0.1:18095] [--out=results.json] [--no-public] [--check]
import json
import math
import sys
import time
import urllib.parse
import urllib.request

AGENT = "birdokulo-compare/0.1 (test corpus; https://github.com/birdokulo)"
args = [a for a in sys.argv[1:] if not a.startswith("--")]
opts = dict(a[2:].split("=", 1) if "=" in a else (a[2:], "") for a in sys.argv[1:] if a.startswith("--"))
BIRDOKULO = opts.get("birdokulo", "http://127.0.0.1:18095")


def get(url):
    started = time.monotonic()
    with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": AGENT}), timeout=30) as r:
        body = json.load(r)
    return body, (time.monotonic() - started) * 1000


def birdokulo(q):
    body, ms = get(f"{BIRDOKULO}/api/v1/search?" + urllib.parse.urlencode({"q": q, "limit": 1}))
    if not body:
        return None, ms
    h = body[0]
    return {"label": h["label"], "lat": h["lat"], "lon": h["lon"], "quality": h["quality"]}, ms


def photon(q):
    body, ms = get("https://photon.komoot.io/api/?" + urllib.parse.urlencode({"q": q, "limit": 1, "lang": "de"}))
    if not body.get("features"):
        return None, ms
    f = body["features"][0]
    p = f["properties"]
    label = " ".join(str(p[k]) for k in ("street", "housenumber", "postcode", "city", "name") if p.get(k))
    return {"label": label, "lon": f["geometry"]["coordinates"][0], "lat": f["geometry"]["coordinates"][1],
            "type": p.get("type")}, ms


def nominatim(q):
    body, ms = get("https://nominatim.openstreetmap.org/search?"
                   + urllib.parse.urlencode({"q": q, "format": "jsonv2", "limit": 1, "countrycodes": "de"}))
    if not body:
        return None, ms
    h = body[0]
    return {"label": h["display_name"], "lat": float(h["lat"]), "lon": float(h["lon"]),
            "type": h.get("addresstype")}, ms


def metres(a, b):
    if not a or not b:
        return None
    dy = (a["lat"] - b["lat"]) * 111_320
    dx = (a["lon"] - b["lon"]) * 111_320 * math.cos(math.radians(a["lat"]))
    return round(math.hypot(dx, dy))


cases = [l.strip().split(" => ", 1) for l in open(args[0], encoding="utf-8") if l.strip() and not l.startswith("#")]
if "check" in opts:
    wrong = 0
    for q, expected in cases:
        got, _ = birdokulo(q)
        answer = "none" if got is None else f"{got['quality']} | {got['label']}"
        want = expected.split(" | ", 1)
        right = answer == "none" if want == ["none"] else (
            got is not None and got["quality"] == want[0] and got["label"].startswith(want[1]))
        if not right:
            wrong += 1
            print(f"{q}\n  expected {expected}\n  got      {answer}")
    print(f"{len(cases) - wrong} of {len(cases)} as expected")
    sys.exit(1 if wrong else 0)
queries = [q for q, _ in cases]
rows = []
for q in queries:
    row = {"query": q}
    row["birdokulo"], row["birdokulo_ms"] = birdokulo(q)
    if "no-public" not in opts:
        for name, ask in (("photon", photon), ("nominatim", nominatim)):
            try:
                row[name], row[name + "_ms"] = ask(q)
            except Exception as e:  # a public service may refuse or time out; that is a result too
                row[name], row[name + "_ms"] = {"error": str(e)}, None
            time.sleep(1.1)
        row["d_photon"] = metres(row["birdokulo"], row["photon"] if "lat" in (row["photon"] or {}) else None)
        row["d_nominatim"] = metres(row["birdokulo"], row["nominatim"] if "lat" in (row["nominatim"] or {}) else None)
    rows.append(row)
    f = row["birdokulo"]
    print(f"{q[:44]:44} | {(f or {}).get('quality', '–'):13} {row['birdokulo_ms']:5.1f} ms"
          + ("" if "no-public" in opts else
             f" | Δphoton {row['d_photon'] if row['d_photon'] is not None else '–':>6} m"
             f" ({(row['photon'] or {}).get('type', '–')})"
             f" | Δnominatim {row['d_nominatim'] if row['d_nominatim'] is not None else '–':>6} m"
             f" ({(row['nominatim'] or {}).get('type', '–')})"), flush=True)
if "out" in opts:
    json.dump({"date": time.strftime("%Y-%m-%d"), "rows": rows}, open(opts["out"], "w", encoding="utf-8"),
              ensure_ascii=False, indent=1)
