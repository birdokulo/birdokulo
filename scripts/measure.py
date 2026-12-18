#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Measurements against a running birdokulo (docs/spec.md § 5.4, § 5.5, § 9), Python standard library only. The data
# stays outside the repository; samples are drawn with a fixed seed, so a run can be repeated.
#
#   scripts/measure.py sample <intermediate.csv> <out.json>   the 200 largest places and 1,000 random addresses
#   scripts/measure.py places <sample.json>                   is the place itself first? – typed in full and as starts
#   scripts/measure.py typos <sample.json>                    the 200 largest places with one typing error (a letter
#                                                             left out, a letter changed): is the place itself first?
#   scripts/measure.py towns <sample.json>                    a typing error in the place beside a street or a name:
#                                                             "street number, place" and "street, place" of the
#                                                             1,000 addresses, "Rathaus place" and "Bahnhof place" of
#                                                             the 200 largest places – does the first answer lie in
#                                                             the place it lies in when typed right? Does every place
#                                                             answer of the 200 have a state?
#   scripts/measure.py typing <sample.json>                   every start from three characters of 100 addresses
#   scripts/measure.py load <sample.json> --pid=PID           1,000,000 mixed queries on 4 threads; the server's RSS
#   scripts/measure.py reverse <sample.json>                  reverse geocoding at 1,000 points near addresses
#   scripts/measure.py search <sample.json>                   1,000 random addresses "street number, place"
#   scripts/measure.py offset <official.csv> <osm.csv>        how far OpenStreetMap's address points lie from the
#                                                             official ones, per state (no server needed)
#
# Options: --server=http://127.0.0.1:18095, --queries=N (load), --threads=N (load).
import csv
import http.client
import math
import json
import random
import statistics
import subprocess
import sys
import threading
import time
import urllib.parse

args = [a for a in sys.argv[1:] if not a.startswith("--")]
opts = dict(a[2:].split("=", 1) if "=" in a else (a[2:], "") for a in sys.argv[1:] if a.startswith("--"))
SERVER = urllib.parse.urlsplit(opts.get("server", "http://127.0.0.1:18095"))
SEED = 20261212


class Client:
    """One kept-alive connection; a thread has its own."""

    def __init__(self):
        self.connection = http.client.HTTPConnection(SERVER.hostname, SERVER.port, timeout=60)

    def get(self, route, **params):
        path = f"/api/v1/{route}?" + urllib.parse.urlencode(params)
        started = time.perf_counter()
        self.connection.request("GET", path)
        response = self.connection.getresponse()
        body = response.read()
        ms = (time.perf_counter() - started) * 1000
        return response.status, json.loads(body), ms


def sample(path, out):
    """The largest places by addresses (per name and municipality key) and random addresses, by reservoir."""
    csv.field_size_limit(1 << 20)
    sizes, addresses, rng, n = {}, [], random.Random(SEED), 0
    with open(path, newline="", encoding="utf-8") as f:
        reader = csv.reader(f)
        header = next(reader)
        at = {name: i for i, name in enumerate(header)}
        for row in reader:
            if row[at["housenumber"]] == "" or row[at["street"]] == "":
                continue
            place = (row[at["place"]], row[at["area"]])
            sizes[place] = sizes.get(place, 0) + 1
            n += 1
            address = {k: row[at[k]] for k in ("street", "housenumber", "postcode", "place", "lon", "lat")}
            if len(addresses) < 1000:
                addresses.append(address)
            elif (j := rng.randrange(n)) < 1000:
                addresses[j] = address
    # One entry per name: the largest of namesakes is the one a name alone should find.
    largest = {}
    for (place, area), size in sizes.items():
        if size > largest.get(place, ("", 0))[1]:
            largest[place] = (area, size)
    top = sorted(largest.items(), key=lambda p: -p[1][1])[:200]
    places = [{"place": p, "area": a, "addresses": s} for p, (a, s) in top]
    with open(out, "w", encoding="utf-8") as f:
        json.dump({"places": places, "addresses": addresses}, f, ensure_ascii=False, indent=1)
    print(f"{n} addresses, {len(sizes)} places; wrote {out}")


def load_sample(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def starts(text, first=3):
    return [text[:i] for i in range(first, len(text))]


def places(path):
    """For each of the 200 largest places: typed in full (with and without complete) and every start from three
    characters (complete=true) – how often is the place itself the first answer?"""
    client = Client()
    found = {"full": [0, 0], "full, complete": [0, 0], "starts": [0, 0]}
    misses = []
    for p in load_sample(path)["places"]:
        name, area = p["place"], p["area"]

        def first_is_it(query, complete):
            _, hits, _ = client.get("search", q=query, limit=5, complete=str(complete).lower())
            if not hits:
                return False, "nothing"
            h = hits[0]
            ok = h["quality"] == "place" and h["place"] == name and not h.get("district") \
                and (not area or h.get("municipality_key") in (None, area))
            return ok, h["label"]

        for kind, queries, complete in (("full", [name], False), ("full, complete", [name], True),
                                        ("starts", starts(name), True)):
            for q in queries:
                ok, label = first_is_it(q, complete)
                found[kind][0] += ok
                found[kind][1] += 1
                if not ok and kind != "starts":
                    misses.append((kind, q, label))
    for kind, (ok, n) in found.items():
        print(f"{kind}: the place first in {ok} of {n} ({100 * ok / max(n, 1):.1f} %)")
    for kind, q, label in misses:
        print(f"  {kind}: {q!r} → {label}")


def typo_variants(name):
    """Two misspellings of a name, each one typing error: the middle letter of its longest word left out, and changed
    to the next letter of the alphabet. Words of fewer than five letters are left alone (no tolerance there)."""
    word = max(name.split(), key=len)
    if len(word) < 5:
        return []
    start = name.index(word)
    at = start + len(word) // 2
    if not name[at].isalpha():
        return []
    changed = "a" if name[at].lower() == "z" else chr(ord(name[at].lower()) + 1)
    return [name[:at] + name[at + 1:], name[:at] + changed + name[at + 1:]]


def typos(path):
    """For each of the 200 largest places, two misspellings (`typo_variants`), asked as free text, as free text typed
    so far (complete=true) and as the structured place: how often is the place itself the first answer?"""
    client = Client()
    found = {"search": [0, 0], "search, complete": [0, 0], "structured": [0, 0]}
    misses = []
    for p in load_sample(path)["places"]:
        name, area = p["place"], p["area"]

        def first_is_it(route, **params):
            _, hits, _ = client.get(route, limit=5, **params)
            if not hits:
                return False, "nothing"
            h = hits[0]
            ok = h["quality"] == "place" and h["place"] == name and not h.get("district") \
                and (not area or h.get("municipality_key") in (None, area))
            return ok, h["label"]

        for q in typo_variants(name):
            for kind, route, params in (("search", "search", {"q": q}),
                                        ("search, complete", "search", {"q": q, "complete": "true"}),
                                        ("structured", "search/structured", {"place": q})):
                ok, label = first_is_it(route, **params)
                found[kind][0] += ok
                found[kind][1] += 1
                if not ok:
                    misses.append((kind, q, label))
    for kind, (ok, n) in found.items():
        print(f"{kind}: the place first in {ok} of {n} ({100 * ok / max(n, 1):.1f} %)")
    for kind, q, label in misses:
        print(f"  {kind}: {q!r} → {label}")


def towns(path):
    """A typing error in the place beside a street or a named place (`typo_variants` of the place): for each query
    typed right whose first answer lies in that place, does the first answer lie there too with the place misspelt –
    the same place and municipality key, not a smaller namesake one letter away (G-1)? Then the
    200 largest places alone: how many place answers come without a state?"""
    client = Client()
    data = load_sample(path)
    found = {"street number, place": [0, 0], "street, place": [0, 0], "name place": [0, 0]}
    misses = []

    def first(query):
        _, hits, _ = client.get("search", q=query, limit=5)
        return hits[0] if hits else None

    def same(a, b):
        return b is not None and (a["place"], a.get("municipality_key")) == (b["place"], b.get("municipality_key"))

    cases = []
    for a in data["addresses"]:
        cases.append(("street number, place", a["place"], lambda p, a=a: f"{a['street']} {a['housenumber']}, {p}"))
        cases.append(("street, place", a["place"], lambda p, a=a: f"{a['street']}, {p}"))
    for p in data["places"]:
        for name in ("Rathaus", "Bahnhof"):
            cases.append(("name place", p["place"], lambda q, name=name: f"{name} {q}"))
    for kind, place, query in cases:
        right = first(query(place))
        if right is None or right["place"] != place:
            continue
        for typo in typo_variants(place):
            hit = first(query(typo))
            ok = same(right, hit)
            found[kind][0] += ok
            found[kind][1] += 1
            if not ok:
                misses.append((kind, query(typo), right["label"], hit["label"] if hit else "nothing"))
    for kind, (ok, n) in found.items():
        print(f"{kind}: the first answer in the place meant in {ok} of {n} ({100 * ok / max(n, 1):.1f} %)")
    stateless = []
    for p in data["places"]:
        _, hits, _ = client.get("search", q=p["place"], limit=5)
        stateless += [h["label"] for h in hits if h["quality"] == "place" and not h.get("state")]
    print(f"place answers without a state (the 200 largest places, 5 answers each): {len(stateless)}")
    for kind, q, want, got in misses:
        print(f"  {kind}: {q!r} → {got} (typed right: {want})")
    for label in stateless:
        print(f"  without a state: {label}")


def search(path):
    """1,000 random addresses "street number, place", one after another."""
    client = Client()
    times, empty = [], 0
    for a in load_sample(path)["addresses"]:
        _, hits, ms = client.get("search", q=f"{a['street']} {a['housenumber']}, {a['place']}", limit=5)
        times.append(ms)
        empty += not hits
    ms = sorted(times)
    print(f"{len(ms)} queries: median {statistics.median(ms):.2f} ms, 95 % under {ms[int(len(ms) * 0.95)]:.2f} ms, "
          f"slowest {ms[-1]:.1f} ms; {empty} without an answer")


def typing(path):
    """Every start from three characters of 100 random addresses "street number, place", one after another."""
    client = Client()
    times, empty = [], []
    for a in load_sample(path)["addresses"][:100]:
        text = f"{a['street']} {a['housenumber']}, {a['place']}"
        for q in starts(text) + [text]:
            _, hits, ms = client.get("search", q=q, limit=5, complete="true")
            times.append((ms, q))
            if not hits:
                empty.append(q)
    ms = sorted(t for t, _ in times)
    slowest = max(times)
    print(f"{len(times)} queries: median {statistics.median(ms):.1f} ms, 95 % under {ms[int(len(ms) * 0.95)]:.1f} ms, "
          f"slowest {slowest[0]:.0f} ms ({slowest[1]!r}); {len(empty)} without an answer")


def rss(pid):
    out = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return int(out) * 1024 if out else 0


def mixed_queries(data, rng):
    """Search, search as you type, structured, reverse – a quarter each."""
    addresses = data["addresses"]
    while True:
        a = rng.choice(addresses)
        kind = rng.randrange(4)
        if kind == 0:
            yield "search", {"q": f"{a['street']} {a['housenumber']}, {a['place']}"}
        elif kind == 1:
            text = f"{a['street']} {a['housenumber']}, {a['place']}"
            yield "search", {"q": text[:rng.randrange(3, len(text) + 1)], "complete": "true"}
        elif kind == 2:
            yield "search/structured", {"street": a["street"], "housenumber": a["housenumber"], "place": a["place"]}
        else:
            lat = float(a["lat"]) + rng.uniform(-0.002, 0.002)
            lon = float(a["lon"]) + rng.uniform(-0.002, 0.002)
            yield "reverse", {"lat": f"{lat:.6f}", "lon": f"{lon:.6f}"}


def load(path):
    """Mixed queries on several threads; the server's resident memory at 0, 10k, 100k, 1M (and every 100k)."""
    data = load_sample(path)
    pid = int(opts["pid"])
    total = int(opts.get("queries", 1_000_000))
    threads = int(opts.get("threads", 4))
    done, lock, errors = [0], threading.Lock(), [0]
    marks = sorted({10_000, 100_000, total} | set(range(100_000, total + 1, 100_000)))
    print(f"0 queries: RSS {rss(pid) / 1e9:.2f} GB", flush=True)
    started = time.monotonic()

    def work(n):
        client = Client()
        for route, params in mixed_queries(data, random.Random(SEED + n)):
            with lock:
                if done[0] >= total:
                    return
                done[0] += 1
                count = done[0]
            status, _, _ = client.get(route, **params)
            if status != 200:
                with lock:
                    errors[0] += 1
            if count in marks:
                print(f"{count} queries: RSS {rss(pid) / 1e9:.2f} GB "
                      f"({time.monotonic() - started:.0f} s, {errors[0]} errors)", flush=True)

    workers = [threading.Thread(target=work, args=(n,)) for n in range(threads)]
    for w in workers:
        w.start()
    for w in workers:
        w.join()


def reverse(path):
    """Reverse geocoding at 1,000 points within about 200 m of random addresses."""
    client = Client()
    rng = random.Random(SEED)
    times, empty = [], 0
    for a in load_sample(path)["addresses"]:
        lat = float(a["lat"]) + rng.uniform(-0.002, 0.002)
        lon = float(a["lon"]) + rng.uniform(-0.002, 0.002)
        _, hits, ms = client.get("reverse", lat=f"{lat:.6f}", lon=f"{lon:.6f}", limit=5)
        times.append(ms)
        empty += not hits
    ms = sorted(times)
    print(f"{len(ms)} points: median {statistics.median(ms):.2f} ms, 95 % under {ms[int(len(ms) * 0.95)]:.2f} ms, "
          f"slowest {ms[-1]:.1f} ms; {empty} without an answer")


def street_key(text):
    """The key of a street, as birdokulo compares them (spec § 5.1), for the usual cases."""
    text = text.lower()
    for a, b in (("ß", "ss"), ("ä", "ae"), ("ö", "oe"), ("ü", "ue")):
        text = text.replace(a, b)
    words = []
    for word in text.split():
        if word.endswith("str.") or word.endswith("str"):
            word = word[: -4 if word.endswith(".") else -3] + "strasse"
        words.append(word)
    return "".join(c for c in "".join(words) if c.isalnum())


def metres(lat1, lon1, lat2, lon2):
    """Haversine, on a sphere of 6,371,008.8 m."""
    p1, p2 = math.radians(lat1), math.radians(lat2)
    a = math.sin((p2 - p1) / 2) ** 2 + math.cos(p1) * math.cos(p2) * math.sin(math.radians(lon2 - lon1) / 2) ** 2
    return 2 * 6_371_008.8 * math.asin(min(1.0, math.sqrt(a)))


def offset(official, osm):
    """For each official address that OpenStreetMap has too – the same municipality key, street key and house
    number, each once in OpenStreetMap –, the distance between the two points; per state and in all. House numbers
    that are blocks or lists (7-9, 72/74) are left out, and so is an address OpenStreetMap has twice."""
    csv.field_size_limit(1 << 20)
    simple = lambda n: n.replace(" ", "").lower()
    plain = lambda n: n and not any(c in n for c in "-,/&+")
    points = {}
    with open(osm, newline="", encoding="utf-8") as f:
        reader = csv.reader(f)
        at = {name: i for i, name in enumerate(next(reader))}
        for row in reader:
            area, street, number = row[at["area"]], row[at["street"]], simple(row[at["housenumber"]])
            if row[at["source"]] != "osm" or not area or not street or not plain(number):
                continue
            k = f"{area}|{street_key(street)}|{number}"
            points[k] = None if k in points else (float(row[at["lat"]]), float(row[at["lon"]]))
    print(f"{len(points)} OpenStreetMap addresses read", flush=True)
    per_state, official_n = {}, {}
    with open(official, newline="", encoding="utf-8") as f:
        reader = csv.reader(f)
        at = {name: i for i, name in enumerate(next(reader))}
        for row in reader:
            source, area, number = row[at["source"]], row[at["area"]], simple(row[at["housenumber"]])
            if source == "osm" or not area or not plain(number):
                continue
            official_n[source] = official_n.get(source, 0) + 1
            point = points.get(f"{area}|{street_key(row[at['street']])}|{number}")
            if point:
                d = metres(point[0], point[1], float(row[at["lat"]]), float(row[at["lon"]]))
                per_state.setdefault(source, []).append(d)

    def line(name, ds, n):
        ds.sort()
        q = lambda p: ds[min(len(ds) - 1, int(len(ds) * p))]
        within = lambda m: 100 * sum(1 for d in ds if d <= m) / len(ds)
        print(f"{name}: {len(ds)} of {n} official addresses matched; median {statistics.median(ds):.1f} m, "
              f"95 % under {q(0.95):.1f} m, 99 % under {q(0.99):.0f} m; within 10 m {within(10):.1f} %, "
              f"within 50 m {within(50):.1f} %, beyond 100 m {100 - within(100):.2f} %")

    for source in sorted(per_state):
        line(source, per_state[source], official_n[source])
    line("all", [d for ds in per_state.values() for d in ds], sum(official_n.values()))


if __name__ == "__main__":
    commands = {"sample": lambda: sample(args[1], args[2]), "places": lambda: places(args[1]),
                "typos": lambda: typos(args[1]), "typing": lambda: typing(args[1]),
                "towns": lambda: towns(args[1]), "search": lambda: search(args[1]),
                "load": lambda: load(args[1]), "reverse": lambda: reverse(args[1]), "offset": lambda: offset(args[1], args[2])}
    if not args or args[0] not in commands:
        sys.exit(__doc__ or "usage: scripts/measure.py sample|places|typos|towns|typing|search|load|reverse|offset …")
    commands[args[0]]()
