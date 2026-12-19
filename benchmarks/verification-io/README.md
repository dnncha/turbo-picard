# Cost of comparing and checksumming alignments

On 19 December 2026 we measured two Turbo Picard builds on the same Google Colab CPU VM. The input was a 590,280,710-byte uncompressed, coordinate-labelled BAM with two million synthetic unplaced reads. This exercises the already-sorted copy path and the ordered comparison loop. No reads needed sorting. It does not measure Java, a genome pipeline, throughput on compressed inputs or agreement with upstream Picard.

| Operation | 0.1.23 wall | Candidate wall | 0.1.23 peak RSS | Candidate peak RSS |
| --- | ---: | ---: | ---: | ---: |
| `SortSam`, copy and write MD5 | 2.348 s | 2.204 s | 568.99 MiB | 7.50 MiB |
| `verify SortSam`, fixed peer | 5.671 s | 3.383 s | 9.88 MiB | 9.50 MiB |
| `verify --files` on two existing BAMs | unavailable | 0.918 s | unavailable | 8.625 MiB |

[All runs, commands, binary and input digests](2026-12-19-colab.json) · [Measurement script](measure.py) · [Comparison contract](https://turbo-picard.readthedocs.io/en/latest/parity.html#verify-output-checks)

## What the numbers mean

- The candidate was [41c03c11](https://github.com/dnncha/turbo-picard/commit/41c03c11b1ce33fd360134b1697534c1a6f70d65), built in release mode with Rust 1.100.1. The baseline was the published Linux x86-64 0.1.23 PyPI wheel. Compiler and packaging differences can affect the measurements.
- The VM exposed eight AMD EPYC 7B12 CPUs and about 51 GiB RAM. Both binaries ran with `TURBO_PICARD_THREADS=2` and `TURBO_PICARD_REQUIRE_NATIVE=1`. The benchmark generated the file with samtools 1.19.2 and HTSlib 1.19.
- Each case had one warm-up per binary followed by five timed repetitions, alternating which binary ran first. Cache state was warm. The table shows medians. Wall time includes process launch. GNU time reports maximum resident set size in KiB. It does not sum concurrent processes. File generation, checks after a run and cleanup are outside the timed interval.
- For the copy case the script independently hashed the complete input and output and checked the sidecar after each run. The new copy path updates the digest as it writes. The earlier implementation read the entire output into memory.
- Replay measured two local `SortSam` invocations, their temporary files, comparison and cleanup. Both runs set `TURBO_PICARD_FALLBACK_COMMAND` to the same 0.1.23 executable so that Java startup and upstream tool changes could not explain the difference. This controlled peer is for measuring overhead only. **Use genuine upstream Picard to validate a workflow.**
- File mode compares the input against a separately created copy. Each measured comparison had to report a pass over all two million records. Version 0.1.23 lacked file mode.

## Reproduce

Use a fresh checkout on Linux x86-64 with Rust, the native HTSlib build dependencies, GNU time, samtools and Python 3.10 or later. Allow space for the build and four BAMs. From the repository root, with the candidate commit checked out, run

```sh
set -eu
work=$(mktemp -d)
python3 -m pip download --only-binary=:all: --no-deps -d "$work" turbo-picard==0.1.23
wheel=$(find "$work" -name 'turbo_picard-*.whl')
printf '%s  %s\n' 8b1eeec9ff7514de11e14ba611e14e9b0fc26d7a6af1e615c7af3b8f5a995a05 "$wheel" | sha256sum -c -
python3 -m venv "$work/prior"
"$work/prior/bin/python" -m pip install --no-deps "$wheel"
cargo build --release --locked -p turbo-picard-cli --bin turbo-picard
python3 benchmarks/verification-io/measure.py \
  --baseline "$work/prior/bin/turbo-picard" --candidate target/release/turbo-picard \
  --records 2000000 --repeats 5 --commit "$(git rev-parse HEAD)" \
  --output "$work/measurements.json"
printf 'Saved %s\n' "$work/measurements.json"
```

The checked-in JSON has SHA-256 `506497907a5a024c3c44cb279ea4b38905719e1d6675e2ecda57f620bfcc5c83`. Expect timings to vary by machine, compiler, storage and cache state.
