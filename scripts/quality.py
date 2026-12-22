#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Asks a set of questions with known answers (tests/quality/) and says how many are answered right.

  quality.py --bin target/release/birdokulo --set tests/quality/berlin.jsonl --data be.birdokulo --geo be.birdogeo
  quality.py ... --baseline tests/quality/berlin-baseline.json          fails where a group is worse than recorded
  quality.py ... --photon URL --nominatim URL                           the same questions to other geocoders

Other geocoders are asked once a second, as their public servers want, and only the questions they can understand
(not those marked `own`). Their answers are counted, never written down: they are under ODbL.
"""

import argparse
import json
import math
import subprocess
import sys
import time
import urllib.parse
import urllib.request
from collections import defaultdict


def metres(a, b, c, d):
    y, x = math.radians(c - a), math.radians(d - b)
    h = math.sin(y / 2) ** 2 + math.cos(math.radians(a)) * math.cos(math.radians(c)) * math.sin(x / 2) ** 2
    return 2 * 6371000 * math.asin(math.sqrt(h))


def wrong_text(case, lat, lon, label):
    """What is wrong with the first answer to a text; None where it is right."""
    if lat is None:
        return "nothing found"
    if near := case.get("near"):
        far = metres(near[0], near[1], lat, lon)
        if far > near[2]:
            return f"{far:.0f} m away: {label}"
    for part in case.get("has", []):
        if part not in label:
            return f"no {part!r} in {label}"
    return None


def wrong_areas(wanted, given):
    bad = [f"{k}: {given.get(k)!r}, not {v!r}" for k, v in wanted.items() if given.get(k) != v]
    return "; ".join(bad) or None


def ask_birdokulo(args, cases):
    command = [args.bin, "batch", "--include", "areas,address,road,objects", "--geo", args.geo]
    for data in args.data:
        command += ["--data", data]
    lines = "".join((c["q"] if "q" in c else "{}, {}".format(*c["at"])) + "\n" for c in cases)
    run = subprocess.run(command, input=lines, capture_output=True, text=True, check=False)
    if run.returncode:
        sys.exit(run.stderr)
    for case, line in zip(cases, run.stdout.splitlines(), strict=True):
        answer = json.loads(line)
        # A coordinate in a batch is a point to locate.
        located = answer["located"]
        if "q" in case:
            if located:
                yield wrong_text(case, located["lat"], located["lon"], located["label"])
                continue
            hit = (answer["hits"] or [None])[0]
            yield wrong_text(case, hit and hit["lat"], hit and hit["lon"], hit and hit["label"])
            continue
        wrong = wrong_areas(case["areas"], located["areas"] or {})
        names = [p["name"] for p in (located["areas"] or {}).get("protected", [])]
        if not wrong and "protected" in case and case["protected"] not in names:
            wrong = f"not in {case['protected']}: {names}"
        names = [o["name"] for o in located["objects"]]
        if not wrong and "object" in case and case["object"] not in names:
            wrong = f"no {case['object']} near: {names}"
        address = (located["address"] or {}).get("label", "")
        if not wrong and not address.startswith(case.get("address", "")):
            wrong = f"address: {address}"
        yield wrong


STATES = {
    "Brandenburg": "BB", "Berlin": "BE", "Baden-Württemberg": "BW", "Bayern": "BY", "Bremen": "HB", "Hessen": "HE",
    "Hamburg": "HH", "Mecklenburg-Vorpommern": "MV", "Niedersachsen": "NI", "Nordrhein-Westfalen": "NW",
    "Rheinland-Pfalz": "RP", "Schleswig-Holstein": "SH", "Saarland": "SL", "Sachsen": "SN", "Sachsen-Anhalt": "ST",
    "Thüringen": "TH",
}


# Photon has no filter by country, only by a box.
GERMANY = "5.8,47.2,15.1,55.1"


def get(url, agent):
    time.sleep(1.1)
    request = urllib.request.Request(url, headers={"User-Agent": agent, "Accept-Language": "de"})
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.load(response)


def other_areas(case, given):
    """The areas another geocoder can say: postcode, municipality, state; a city that is a state has only one name."""
    # City states: the services may name the city and leave the state out, or the other way round.
    cities = {"Berlin": "Berlin", "Hamburg": "Hamburg", "Bremen": "Bremen", "Bremerhaven": "Bremen"}
    state = given.get("state")
    if state not in STATES:  # missing, or "Freie Hansestadt Bremen"
        state = cities.get(given.get("municipality"))
    given["state"] = "DE-" + STATES[state] if state in STATES else None
    if not given.get("municipality") and state in ("Berlin", "Hamburg"):
        given["municipality"] = state
    return wrong_areas({k: v for k, v in case["areas"].items() if k in ("postcode", "municipality", "state")}, given)


def ask_photon(base, agent, case):
    if "q" in case:
        found = get(f"{base}/api?" + urllib.parse.urlencode({"q": case["q"], "limit": 1, "lang": "de", "bbox": GERMANY}), agent)["features"]
        if not found:
            return "nothing found"
        lon, lat = found[0]["geometry"]["coordinates"]
        return wrong_text(case, lat, lon, str(found[0]["properties"].get("name")))
    lat, lon = case["at"]
    found = get(f"{base}/reverse?" + urllib.parse.urlencode({"lat": lat, "lon": lon, "lang": "de"}), agent)["features"]
    p = found[0]["properties"] if found else {}
    city = p.get("city") or (p.get("name") if p.get("type") == "city" else None)
    return other_areas(case, {"postcode": p.get("postcode"), "municipality": city, "state": p.get("state")})


def ask_nominatim(base, agent, case):
    if "q" in case:
        found = get(f"{base}/search?" + urllib.parse.urlencode({"q": case["q"], "limit": 1, "format": "jsonv2", "countrycodes": "de"}), agent)
        if not found:
            return "nothing found"
        return wrong_text(case, float(found[0]["lat"]), float(found[0]["lon"]), found[0]["display_name"])
    lat, lon = case["at"]
    a = get(f"{base}/reverse?" + urllib.parse.urlencode({"lat": lat, "lon": lon, "format": "jsonv2"}), agent).get("address", {})
    city = next((a[k] for k in ("city", "town", "village", "municipality") if k in a), None)
    return other_areas(case, {"postcode": a.get("postcode"), "municipality": city, "state": a.get("state")})


def count(cases, answers, name, quiet=False):
    groups = defaultdict(lambda: [0, 0])
    for case, wrong in zip(cases, answers, strict=True):
        groups[case["group"]][0] += wrong is None
        groups[case["group"]][1] += 1
        if wrong and not quiet:
            print(f"{name}: {case['group']}: {case.get('q', case.get('at'))} – {wrong}")
    return dict(groups)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--bin", default="target/release/birdokulo")
    p.add_argument("--set", required=True)
    p.add_argument("--data", action="append", required=True)
    p.add_argument("--geo", required=True)
    p.add_argument("--baseline", help="the right answers per group that must be reached")
    p.add_argument("--photon")
    p.add_argument("--nominatim")
    p.add_argument("--group", help="ask only this group")
    p.add_argument("--show", action="store_true", help="say what the other geocoders answered wrong, too")
    p.add_argument("--agent", default="geocoder-quality-check/1.0", help="the User-Agent other geocoders are told")
    args = p.parse_args()
    with open(args.set, encoding="utf-8") as f:
        cases = [json.loads(line) for line in f if line.strip()]
    cases = [c for c in cases if args.group in (None, c["group"])]
    results = {"birdokulo": count(cases, ask_birdokulo(args, cases), "birdokulo")}
    shared = [c for c in cases if not c.get("own")]
    for name, base, ask in (("photon", args.photon, ask_photon), ("nominatim", args.nominatim, ask_nominatim)):
        if base:
            results[name] = count(shared, [ask(base.rstrip("/"), args.agent, c) for c in shared], name, quiet=not args.show)
    print("| group | " + " | ".join(results) + " |\n|---|" + "---|" * len(results))
    for group in results["birdokulo"]:
        row = [results[n].get(group) for n in results]
        print(f"| {group} | " + " | ".join(f"{r[0]}/{r[1]}" if r else "–" for r in row) + " |")
    if args.baseline:
        with open(args.baseline, encoding="utf-8") as f:
            baseline = json.load(f)
        worse = [g for g, n in baseline.items() if results["birdokulo"].get(g, [0])[0] < n]
        if worse:
            sys.exit(f"worse than the baseline: {', '.join(worse)}")


if __name__ == "__main__":
    main()
