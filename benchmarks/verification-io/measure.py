from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shlex
import shutil
import statistics
import subprocess
import tempfile
import time
from pathlib import Path
from typing import Any


def digest(path: Path, algorithm: str = "sha256") -> str:
    result = hashlib.new(algorithm, usedforsecurity=False)
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            result.update(block)
    return result.hexdigest()


def fixture(output: Path, count: int) -> None:
    record = b"\t4\t*\t0\t0\t*\t*\t0\t0\t" + b"ACGT" * 38 + b"\t" + b"F" * 152 + b"\tRG:Z:synthetic\tNM:i:0\n"
    with subprocess.Popen(["samtools", "view", "--no-PG", "-u", "-o", str(output), "-"], stdin=subprocess.PIPE) as proc:
        assert proc.stdin is not None
        with proc.stdin as stream:
            stream.write(b"@HD\tVN:1.6\tSO:coordinate\n@SQ\tSN:example\tLN:1000\n@RG\tID:synthetic\tSM:test\n")
            for index in range(count):
                stream.write(b"row%010d" % index + record)
    if proc.returncode:
        raise RuntimeError("samtools fixture generation failed")


def version(binary: Path) -> str:
    return subprocess.check_output([binary, "--version"], text=True).strip()


def run(binary: Path, case: str, root: Path, *, baseline: Path, count: int, expected: str) -> dict[str, Any]:
    target = root / "result.bam"
    stats = root / "measurement"
    env = dict(os.environ, TURBO_PICARD_REQUIRE_NATIVE="1", TURBO_PICARD_THREADS="2")
    args = ["SortSam", "I=input.bam", "O=result.bam", "SO=coordinate", "QUIET=true"]
    if case == "checksum":
        args.append("CREATE_MD5_FILE=true")
    elif case == "alignment-replay":
        env["TURBO_PICARD_FALLBACK_COMMAND"] = shlex.quote(str(baseline))
        args = ["verify", "--json", *args]
    else:
        args = ["verify", "--json", "--files", "input.bam", "copy.bam"]
    started = time.monotonic()
    result = subprocess.run(
        ["/usr/bin/time", "-f", "%M", "-o", stats, binary, *args],
        cwd=root,
        env=env,
        check=True,
        stdout=subprocess.PIPE,
        text=True,
    )
    duration = time.monotonic() - started
    if case == "checksum":
        sidecar = root / "result.bam.md5"
        if digest(target, "md5") != expected or sidecar.read_text().strip() != expected:
            raise RuntimeError("copied bytes or checksum did not match")
        sidecar.unlink()
        target.unlink()
    else:
        report = json.loads(result.stdout)
        if report["verdict"] != "pass" or report["outputs"][0]["records_compared"] != count:
            raise RuntimeError(f"incomplete verification: {report}")
    return {"wall_seconds": round(duration, 6), "peak_rss_kib": int(stats.read_text().strip()), "argv": args}


def measure(args: argparse.Namespace) -> dict[str, Any]:
    binaries = {"baseline": args.baseline.resolve(), "candidate": args.candidate.resolve()}
    info: dict[str, Any] = {
        "workload": "Synthetic sorted, uncompressed BAM. Alignment replay uses the baseline as both runs' fixed peer. No Java or biological parity claim.",
        "candidate_commit": args.commit,
        "cpu": next(
            s.split(":", 1)[1].strip()
            for s in Path("/proc/cpuinfo").read_text().splitlines()
            if s.startswith("model name")
        ),
        "os": platform.platform(),
        "cores_available": len(os.sched_getaffinity(0)),
        "mem_total": Path("/proc/meminfo").read_text().splitlines()[0],
        "samtools": subprocess.check_output(["samtools", "--version-only"], text=True).strip(),
        "threads": 2,
        "warmups": 1,
        "repeats": args.repeats,
        "records": args.records,
        "binaries": {name: {"version": version(path), "sha256": digest(path)} for name, path in binaries.items()},
        "cases": {},
    }
    with tempfile.TemporaryDirectory(dir=args.output.parent) as directory:
        root = Path(directory)
        source = root / "input.bam"
        fixture(source, args.records)
        info["input"] = {"bytes": source.stat().st_size, "sha256": digest(source)}
        shutil.copyfile(source, root / "copy.bam")
        expected = digest(source, "md5")
        for case in ["checksum", "alignment-replay", "existing-files"]:
            rows: dict[str, list[dict[str, Any]]] = {}
            for repeat in range(args.repeats + 1):
                order = ["candidate"] if case == "existing-files" else ["baseline", "candidate"]
                for name in order[:: -1 if repeat % 2 else 1]:
                    result = run(
                        binaries[name], case, root, baseline=binaries["baseline"], count=args.records, expected=expected
                    )
                    if repeat:
                        rows.setdefault(name, []).append(result)
            info["cases"][case] = {
                name: {
                    "median_seconds": statistics.median(row["wall_seconds"] for row in samples),
                    "median_peak_rss_kib": statistics.median(row["peak_rss_kib"] for row in samples),
                    "runs": samples,
                }
                for name, samples in rows.items()
            }
            print(case, json.dumps(info["cases"][case]), flush=True)
    return info


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--records", type=int, default=2_000_000)
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--output", type=Path, required=True)
    options = parser.parse_args()
    if options.output.exists() or options.records < 1 or options.repeats < 1:
        parser.error("choose a fresh output and positive sample sizes")
    measurements = measure(options)
    with options.output.open("x") as handle:
        json.dump(measurements, handle, indent=2)
        handle.write("\n")
