"""Reproduce the Salzburg scaling fixtures listed in the checked-in manifest."""

import csv
import hashlib
import json
import lzma
import math
import subprocess
import tempfile
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

ROOT = Path(__file__).parent / "data" / "salzburg"
ZENODO = "https://zenodo.org/api/records/3784789/files"
# Central directory offset and archive size for the pinned sbgdb-20200507 ZIPs.
DIRECTORIES = {
    "fpg": (163265043, 163282180),
    "fpg_holes": (2329242924, 2329353270),
    "koch": (219123067, 219124876),
    "srpg_iso": (532422630, 532555362),
}


def fetch(url, archive, start, stop):
    data = subprocess.check_output([
        "curl", "-fsSL", "--retry", "2", "--max-filesize", str(stop - start),
        "--range", f"{start}-{stop - 1}", url,
    ])
    if len(data) != stop - start:
        raise ValueError(f"Unexpected response length for {url} at {start}")
    archive.seek(start)
    archive.write(data)


def members(family, rows):
    directory, size = DIRECTORIES[family]
    name = rows[0]["source_member"].rsplit("/", 1)[0].replace("/", "--")
    url = f"{ZENODO}/{name}.zip/content"
    # A sparse file lets zipfile read the original offsets and check each CRC.
    with tempfile.TemporaryFile() as archive:
        fetch(url, archive, directory, size)
        with zipfile.ZipFile(archive) as source:
            offsets = sorted(e.header_offset for e in source.infolist())
            ends = dict(zip(offsets, offsets[1:] + [directory]))
            for row in rows:
                entry = source.getinfo(row["source_member"])
                start = entry.header_offset
                fetch(url, archive, start, ends[start])
                yield row, lzma.decompress(source.read(entry))


def rings(data):
    graph = ET.fromstring(data)
    points = {}
    for node in graph.findall(".//{*}node"):
        coords = {c.attrib["key"]: float(c.text) for c in node}
        points[int(node.attrib["id"])] = [coords["x"], coords["y"]]
    neighbors = {i: set() for i in points}
    for edge in graph.findall(".//{*}edge"):
        a, b = int(edge.attrib["source"]), int(edge.attrib["target"])
        neighbors[a].add(b)
        neighbors[b].add(a)
    if any(len(adjacent) != 2 for adjacent in neighbors.values()):
        raise ValueError("Expected disjoint polygon cycles")

    cycles = []
    while neighbors:
        start = min(neighbors)
        previous, current = None, start
        ring = []
        while True:
            ring.append(points[current])
            previous, current = current, min(neighbors.pop(current) - {previous})
            if current == start:
                break
        ring.append(ring[0])
        area = math.fsum(a[0]*b[1] - a[1]*b[0] for a, b in zip(ring, ring[1:]))
        cycles.append((area, ring))
    cycles.sort(key=lambda pair: -abs(pair[0]))
    for i, (area, ring) in enumerate(cycles):
        if (area < 0) != (i > 0):
            ring.reverse()
    return [ring for _, ring in cycles]


def convert(row, data):
    feature = {
        "type": "Feature",
        "properties": {k: int(row[k]) for k in ("vertices", "holes", "reflex")},
        "geometry": {"type": "Polygon", "coordinates": rings(data)},
    }
    collection = {"type": "FeatureCollection", "features": [feature]}
    return (json.dumps(collection, separators=(",", ":"), allow_nan=False) + "\n").encode()


def verify(data, expected, name):
    if hashlib.sha256(data).hexdigest() != expected:
        raise SystemExit(f"SHA-256 mismatch: {name}")


def main():
    pending = {}
    with (ROOT / "manifest.csv").open(newline="") as manifest:
        rows = list(csv.DictReader(manifest))
    for row in rows:
        path = ROOT / row["file"]
        if path.exists():
            verify(path.read_bytes(), row["json_sha256"], path)
        else:
            pending.setdefault(row["family"], []).append(row)
    for family, missing in pending.items():
        print(f"Downloading {len(missing)} {family} polygons", flush=True)
        for row, data in members(family, missing):
            verify(data, row["graphml_sha256"], row["source_member"])
            content = convert(row, data)
            path = ROOT / row["file"]
            verify(content, row["json_sha256"], path)
            with path.open("xb") as output:
                output.write(content)
    print(f"Verified {len(rows)} Salzburg polygons")


if __name__ == "__main__":
    main()
