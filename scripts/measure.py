#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Measurements against a running birdokulo (docs/spec.md § 5.4, § 5.5, § 9), Python standard library only. The data
# stays outside the repository; samples are drawn with a fixed seed, so a run can be repeated.
#
#   scripts/measure.py sample <intermediate.csv> <out.json>   the 200 largest places and 1,000 random addresses
#   scripts/measure.py places <sample.json>                   is the place itself first? – typed in full and as starts
#   scripts/measure.py typing <sample.json>                   every start from three characters of 100 addresses
#   scripts/measure.py load <sample.json> --pid=PID           1,000,000 mixed queries on 4 threads; the server's RSS
#   scripts/measure.py reverse <sample.json>                  reverse geocoding at 1,000 points near addresses
#   scripts/measure.py search <sample.json>                   1,000 random addresses "street number, place"
#
# Options: --server=http://127.0.0.1:18095, --queries=N (load), --threads=N (load).
import csv
import http.client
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


if __name__ == "__main__":
    commands = {"sample": lambda: sample(args[1], args[2]), "places": lambda: places(args[1]),
                "typing": lambda: typing(args[1]), "search": lambda: search(args[1]), "load": lambda: load(args[1]),
                "reverse": lambda: reverse(args[1])}
    if not args or args[0] not in commands:
        sys.exit(__doc__ or "usage: scripts/measure.py sample|places|typing|search|load|reverse …")
    commands[args[0]]()
