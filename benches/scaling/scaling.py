"""Run isolated Surfer2 scaling cases on Linux from the repository root."""

import csv
import functools
import json
import math
import statistics
import subprocess
from contextlib import suppress
from pathlib import Path


@functools.cache
def worker():
    build = subprocess.check_output(
        ["cargo", "bench", "--locked", "--bench", "scaling", "--no-run",
         "--message-format=json"], text=True
    )
    return next(msg["executable"] for msg in map(json.loads, build.splitlines())
                if msg.get("executable") and msg["target"]["name"] == "scaling")


def measure(family, target, variant):
    row = dict(family=family, target=target, variant=variant, stage="generate")
    command = ["prlimit", f"--as={6 * 1024**3}", "--", worker(),
               family, str(target), str(variant)]
    limit = 120 if family == "shore" else 10
    with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as run:
        try:
            output, stderr = run.communicate(timeout=limit)
        except subprocess.TimeoutExpired:
            with suppress(ProcessLookupError, FileNotFoundError):
                status = Path(f"/proc/{run.pid}/status").read_text()
                for line in status.splitlines():
                    if line.startswith("VmHWM:"):
                        row["rss_kib"] = int(line.split()[1])
            run.kill()
            output, _ = run.communicate()
            row.update(status="timeout", detail=f"{limit}s")
        else:
            if run.returncode:
                error = stderr.decode(errors="replace").strip()
                row["status"] = "memory" if "memory allocation" in error else "error"
                row["detail"] = f"exit {run.returncode}: {' '.join(error.split())}"
            else:
                row["status"] = "ok"
    for token in output.decode().split():
        key, value = token.split("=")
        row[key] = value if key == "stage" else int(value)
    if row["status"] == "ok" and row["stage"] != "done":
        raise RuntimeError(f"incomplete worker output: {row}")
    return row


def summarize(rows):
    groups = {}
    for row in rows:
        groups.setdefault((row["family"], int(row["target"])), []).append(row)
    for (family, target), cases in groups.items():
        costs = []
        for case in cases:
            if case["status"] != "ok":
                continue
            n = int(case["vertices"])
            times = [int(case[key]) / (n * math.log2(n))
                     for key in ("input_ns", "skeleton_ns", "total_ns")]
            costs.append([*times, int(case["rss_kib"]) * 1024 / n])
        medians = list(map(statistics.median, zip(*costs))) if costs else [None] * 4
        yield family, target, len(costs), len(cases), *medians


def report(path):
    print("| Family | Target | OK | Input | Skeleton | Total | B/vertex |")
    print("|---|---:|---:|---:|---:|---:|---:|")
    with path.open(newline="") as file:
        for family, n, ok, count, *values in summarize(csv.DictReader(file)):
            cells = " | ".join("—" if v is None else f"{v:.2f}" for v in values)
            print(f"| {family} | {n:,} | {ok}/{count} | {cells} |")


def sweep():
    worker()
    path = Path("target/scaling.csv")
    path.parent.mkdir(exist_ok=True)
    fields = ("family target variant vertices reflex holes status stage input_ns "
              "skeleton_ns total_ns rss_kib segments nodes flips detail").split()
    with path.open("w", newline="") as file:
        writer = csv.DictWriter(file, fields, lineterminator="\n")
        writer.writeheader()
        for target in (100, 1000, 10000, 100000, 1000000):
            for family in ("shore", "comb", "holes", "star"):
                for variant in (0, 1):
                    writer.writerow(measure(family, target, variant))
                    file.flush()
    report(path)


if __name__ == "__main__":
    sweep()
