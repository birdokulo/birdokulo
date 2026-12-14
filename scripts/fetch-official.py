# SPDX-License-Identifier: AGPL-3.0-or-later
"""Fetches the official house coordinates of a state that birdokulo ships (docs/data.md, "What CI fetches") into a
directory and prints the file to give `birdokulo build --hk`:

    python3 -I scripts/fetch-official.py hh data/hh            # prints data/hh/Adressen.gml
    python3 -I scripts/fetch-official.py hh data/hh --zip x.zip  # the same from a download you already have

States: be bw hb he hh mv ni nw rp sl sn st th. Most are one ZIP; Hamburg and Hessen are looked up first (their file
names carry a date). Saarland and Niedersachsen serve their addresses only through a web service: they are fetched
page by page and written in the layout of HK-DE (26 fields, semicolons), so `birdokulo build --hk` reads them like any
other delivery.

Standard library only. It asks gently: one request at a time, a pause between pages, retries with back-off. A ZIP's
members are written flat into the directory, by their base name only.
"""

import json
import pathlib
import re
import shutil
import sys
import time
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
import zipfile

AGENT = "birdokulo (https://github.com/birdokulo/birdokulo)"
PAUSE = 1.0

SL = "https://geoportal.saarland.de/spatial-objects/416/collections/GDI_ALKIS_Gebaeude:Hauskoordinaten/items"
NI = "https://www.inspire.niedersachsen.de/doorman/noauth/alkis-dls-ad"


def get(url, params):
    full = url + "?" + urllib.parse.urlencode(params)
    for attempt in range(6):
        try:
            request = urllib.request.Request(full, headers={"User-Agent": AGENT})
            with urllib.request.urlopen(request, timeout=600) as response:
                return response.read()
        except Exception as error:  # noqa: BLE001 – network errors of every kind are retried
            wait = 10 * 2**attempt
            print(f"  {error}; again in {wait}s", file=sys.stderr)
            time.sleep(wait)
    raise SystemExit(f"giving up on {full}")


def line(oi, qua, lan, rbz, krs, gmd, ott, sss, street, number, addition, zone, east, north, postcode, place):
    """One line in the layout of HK-DE: the fields birdokulo reads are filled, the rest stay empty."""
    f = [""] * 26
    f[1], f[2], f[3], f[5], f[7], f[9], f[10], f[11] = oi, qua, lan, rbz, krs, gmd, place, ott
    f[13], f[14], f[15], f[16], f[17], f[18], f[19], f[20] = sss, street, number, addition, zone, east, north, postcode
    return ";".join(x.replace(";", ",") for x in f) + "\n"


def saarland(out):
    offset, written = 0, 0
    while True:
        page = json.loads(get(SL, {"f": "json", "limit": 2500, "offset": offset}))
        features = page.get("features", [])
        for feature in features:
            p = feature["properties"]
            pad = lambda key, width: str(p.get(key) if p.get(key) is not None else "").zfill(width)
            out.write(line(p["OI"], p.get("QUA") or "", pad("LAN", 2), pad("RBZ", 1), pad("KRS", 2), pad("GMD", 3),
                           pad("OTT", 4), pad("SSS", 5), p.get("STN") or "", str(p.get("HNR") or ""),
                           p.get("ADZ") or "", "32", str(p["XCOORD"]), str(p["YCOORD"]),
                           str(p["PLZ"]).zfill(5) if p.get("PLZ") else "", p.get("ONM") or ""))
            written += 1
        print(f"sl: {written} of {page.get('numberMatched')}", file=sys.stderr)
        if len(features) < 2500:
            return written
        offset += 2500
        time.sleep(PAUSE)


def local(tag):
    return tag.rsplit("}", 1)[-1]


# Niedersachsen's WFS ignores STARTINDEX (every page is the first, checked 2026-12-11), so the state is fetched by
# map tiles in UTM 32; a tile that returns the full COUNT is split in four. RESOLVE=local puts the street and
# municipality names of each tile into the same answer.
NI_BOUNDS = (320000, 5680000, 700000, 6000000)
NI_TILE = 10000
NI_COUNT = 50000


def ni_tile(x0, y0, x1, y1):
    data = get(NI, {"SERVICE": "WFS", "VERSION": "2.0.0", "REQUEST": "GetFeature", "TYPENAMES": "ad:Address",
                    "COUNT": NI_COUNT, "RESOLVE": "local", "RESOLVEDEPTH": 1,
                    "BBOX": f"{x0},{y0},{x1},{y1},urn:ogc:def:crs:EPSG::25832"})
    root = ET.fromstring(data)
    addresses, names = [], {}
    for child in root:
        if local(child.tag) == "member":
            addresses.append(child[0])
        elif local(child.tag) == "additionalObjects":
            for obj in child.iter():
                if local(obj.tag) in ("ThoroughfareName", "AdminUnitName"):
                    text = next((e.text for e in obj.iter() if local(e.tag) == "text" and e.text), "")
                    names[obj.get("{http://www.opengis.net/gml/3.2}id")] = text.strip()
    return addresses, names


def niedersachsen(out):
    seen, written, skipped, requests = set(), 0, 0, 0
    x0, y0, x1, y1 = NI_BOUNDS
    tiles = [(x, y, x + NI_TILE, y + NI_TILE) for y in range(y0, y1, NI_TILE) for x in range(x0, x1, NI_TILE)]
    while tiles:
        tile = tiles.pop()
        addresses, names = ni_tile(*tile)
        requests += 1
        if len(addresses) >= NI_COUNT:
            a, b, c, d = tile
            mx, my = (a + c) // 2, (b + d) // 2
            tiles += [(a, b, mx, my), (mx, b, c, my), (a, my, mx, d), (mx, my, c, d)]
            continue
        for address in addresses:
            oi = address.get("{http://www.opengis.net/gml/3.2}id", "").removeprefix("Address_")
            if oi in seen:
                continue
            seen.add(oi)
            pos = next((e.text for e in address.iter() if local(e.tag) == "pos"), "").split()
            number, addition = "", ""
            for d in address.iter():
                if local(d.tag) != "LocatorDesignator":
                    continue
                value = next((e.text or "" for e in d if local(e.tag) == "designator"), "")
                kind = next((e.get("{http://www.w3.org/1999/xlink}href", "") for e in d if local(e.tag) == "type"), "")
                if kind.endswith("/addressNumber"):
                    number = value
                elif kind.endswith("/addressNumberExtension"):
                    addition += value
            refs = [e.get("{http://www.w3.org/1999/xlink}href", "").rsplit("/", 1)[-1].lstrip("#")
                    for e in address if local(e.tag) == "component"]
            street_ref = next((r for r in refs if r.startswith("ThoroughfareName_")), "")
            unit_ref = next((r for r in refs if r.startswith("AdminUnitName_") and len(r) == 22), "")
            street, ags = names.get(street_ref, ""), unit_ref.removeprefix("AdminUnitName_")
            if not (street and number and len(pos) == 2 and len(ags) == 8):
                skipped += 1
                continue
            out.write(line(oi, "", ags[0:2], ags[2], ags[3:5], ags[5:8], "", street_ref[-5:], street, number,
                           addition, "32", pos[0], pos[1], "", names.get(unit_ref, "")))
            written += 1
        print(f"ni: {len(tiles)} tiles left, {requests} requests, {written} written, {skipped} skipped",
              file=sys.stderr)
        time.sleep(PAUSE)
    return written


def hamburg():
    """The newest quarterly file in the Transparenzportal's packages (the package name carries the year)."""
    search = "https://suche.transparenz.hamburg.de/api/3/action/package_search"
    found = json.loads(get(search, {"q": "title:ALKIS Adressen Hamburg", "sort": "metadata_modified desc", "rows": 5}))
    urls = [r["url"] for p in found["result"]["results"] for r in p["resources"]]
    dated = sorted(u for u in urls if re.search(r"/ALKIS_Adressen_HH_\d{4}-\d{2}-\d{2}\.zip$", u))
    if not dated:
        raise SystemExit("hh: no ALKIS_Adressen_HH_<date>.zip in the Transparenzportal")
    return max(dated, key=lambda u: u.rsplit("_", 1)[-1])


def hessen():
    """The download centre's link of the day."""
    path = "Liegenschaftskataster/Hauskoordinaten ohne Postalische Angaben (txt)"
    listing = json.loads(get("https://gds.hessen.de/INTERSHOP/rest/WFS/HLBG-Geodaten-Site/-/downloadcenter",
                             {"path": path}))
    links = [d["downloadLink"]["uri"] for d in listing["searchresult"]["downloads"] if d.get("fileExtension") == "ZIP"]
    if not links:
        raise SystemExit("he: no ZIP in the download centre")
    return "https://gds.hessen.de" + urllib.parse.quote(links[0])


# State: where the ZIP is (or how to find it), which members to unpack, and which of them to read. A ZIP inside the
# ZIP (Bremen) is opened in turn.
ZIPS = {
    "be": ("https://gdi.berlin.de/data/adressen_berlin/atom/HKO_EPSG25833.zip", r"^adressen-be\.txt$"),
    "bw": ("https://opengeodata.lgl-bw.de/data/hk/hk_bw.zip", r"^adressen-bw\.txt$"),
    "hb": ("https://gdi2.geo.bremen.de/inspire/download/ALKIS_Gebaeudeadressen/data/GEBAEUDEADRESSEN_SHP_FHB.zip",
           r"^AX_GeoreferenzierteGebaeudeadresse\.(shp|shx|dbf|cpg|prj)$"),
    "he": (hessen, r"\.txt$"),
    "hh": (hamburg, r"^Adressen\.gml$"),
    "mv": ("https://www.geodaten-mv.de/dienste/alkis_hklight_download?index=0"
           "&dataset=b0828575-fe32-49bb-a703-d74e415a979c&file=HKlight.zip", r"^HKlight_.*\.txt$"),
    "nw": ("https://www.opengeodata.nrw.de/produkte/geobasis/lk/akt/gebref_txt/gebref_EPSG25832_ASCII.zip",
           r"^gebref\.txt$"),
    "rp": ("https://geobasis-rlp.de/data/hk/current/zip/HAUSKOORDINATEN_RP.zip", r"_hk\.csv$"),
    "sn": ("https://geocloud.landesvermessung.sachsen.de/public.php/dav/files/B3HnXbDDgAkw69a/hk_sn_ascii.zip",
           r"^hk_sn_adressen_\d+\.txt$"),
    "st": ("https://www.lvermgeo.sachsen-anhalt.de/datei/anzeigen/id/258997,501/gebaeudereferenzen.zip",
           r"^Gebaeudereferenzen_adressen-st.*\.txt$"),
    "th": ("https://opengeodata.thueringen.de/hausko_umr/HK-TH.zip", r"^adressen-th\.txt$"),
}
# Of the members unpacked, the one to read.
READ = {"hb": r"\.shp$"}


def download(url, target):
    for attempt in range(6):
        try:
            request = urllib.request.Request(url, headers={"User-Agent": AGENT})
            with urllib.request.urlopen(request, timeout=600) as response, open(target, "wb") as out:
                shutil.copyfileobj(response, out, 1 << 20)
            return
        except Exception as error:  # noqa: BLE001 – network errors of every kind are retried
            wait = 10 * 2**attempt
            print(f"  {error}; again in {wait}s", file=sys.stderr)
            time.sleep(wait)
    raise SystemExit(f"giving up on {url}")


def unpack(archive, wanted, directory):
    """Writes the wanted members flat into the directory; opens ZIPs inside when nothing else matched."""
    written = []
    with zipfile.ZipFile(archive) as z:
        members = [(m, pathlib.PurePosixPath(m.filename).name) for m in z.infolist() if not m.is_dir()]
        for member, name in members:
            if re.search(wanted, name):
                with z.open(member) as source, open(directory / name, "wb") as out:
                    shutil.copyfileobj(source, out, 1 << 20)
                written.append(directory / name)
        if not written:
            for member, name in members:
                if name.lower().endswith(".zip"):
                    inner = directory / name
                    with z.open(member) as source, open(inner, "wb") as out:
                        shutil.copyfileobj(source, out, 1 << 20)
                    written += unpack(inner, wanted, directory)
                    inner.unlink()
    return written


def main():
    args = sys.argv[1:]
    have = None
    if len(args) == 4 and args[2] == "--zip":
        have = pathlib.Path(args[3])
        args = args[:2]
    if len(args) != 2 or args[0] not in ("sl", "ni", *ZIPS):
        raise SystemExit(__doc__)
    state, directory = args[0], pathlib.Path(args[1])
    directory.mkdir(parents=True, exist_ok=True)
    if state in ("sl", "ni"):
        target = directory / f"hk-{state}.txt"
        with open(target, "w", encoding="utf-8") as out:
            (saarland if state == "sl" else niedersachsen)(out)
        print(target)
        return
    where, wanted = ZIPS[state]
    if have is None:
        url = where() if callable(where) else where
        have = directory / "download.zip"
        print(f"{state}: {url}", file=sys.stderr)
        download(url, have)
    files = unpack(have, wanted, directory)
    read = [f for f in files if re.search(READ.get(state, wanted), f.name)]
    if len(read) != 1:
        raise SystemExit(f"{state}: expected one file to read, found {[f.name for f in files]}")
    print(read[0])


if __name__ == "__main__":
    main()
