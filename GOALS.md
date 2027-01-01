# Project Goals

How success is measured for Turbo Picard, overall and per subsystem. Every goal
has a metric, a measured baseline, a target, a guardrail, and a reproducible
method. Ordering = priority when goals conflict.

## Project goals

### G1 — Zero-Drift Picard Parity Across Every Accelerated Command

- **Metric:** Fraction of accelerated commands in `docs/command-matrix.yml` backed by a fail-closed parity script, paired with Python tool suite pass rate and Z3 formal proof status.
- **Baseline:** `42/42` accelerated commands (`13 native`, `29 partial-native`, `86 fallback-only`) verified by `tools/verify_command_matrix.py` PASS; `49/49` parity and evidence scripts in `tools/parity_gate.sh` passing against Picard 3.4.0 on Colab (`65c01bde`); `564/564` non-skipped `tools/` pytest checks passing; Z3 `8/8` UNSAT theorems (including strengthened `T2_CompactPairKeyCanonicalSymmetry`) and `8/8` SAT mutants in `121.1 ms` (measured 2027-01-01).
- **Target:** `100%` of accelerated commands backed by fail-closed parity scripts, `0` `tools/` pytest failures, and `8/8` Z3 theorems + `8/8` mutants passing on every release (`v0.1.26+`).
- **Guardrail:** `0` numeric slack added to `same_printed_value` in `tools/parity_compare.py` and `0` parity scripts omitted from `tools/parity_gate.sh`.
- **Method:** `python3 tools/verify_command_matrix.py && python3 formal/verify_markdup_z3.py && uv run --no-project --with PyYAML --with pytest python -m pytest -q tools`

### G2 — Genome-Scale Competitive Speed and Bounded Memory

- **Metric:** Open loss count in `benchmarks/duel/losses.json` and peak RSS / wall time on 1000 Genomes `HG02675` (4x/15x/30x GRCh38) against Picard, FastDup, and Riker.
- **Baseline:** `3` open speed losses and `0` `refused` tasks in `benchmarks/duel/losses.json` after ingesting `4x` AMD EPYC 7B12 duel run `20270101T193957Z-42248e` (`65c01bde`): `4x wgs` #1 (`21.2 s` / `141 MiB` vs `riker` `31.3 s` / `490 MiB` and Picard `1,073.1 s`), `4x multi` #1 on both speed and RAM (`83.8 s` / `1,082 MiB` vs `riker` `105.1 s` / `1,215 MiB` where `riker` differs across `2,245` fields), `4x markdup-coord` `170.3 s` / `441 MiB` (`6.3x` less RAM than FastDup `133.2 s` / `2,760 MiB`); `15x`/`30x` refresh in progress on Colab (measured 2027-01-01).
- **Target:** `<= 4` open losses and `0` `refused` tasks across full `4x`/`15x`/`30x` in `benchmarks/duel/SCOREBOARD.md` (`v0.1.26`), with 30x `MarkDuplicates` peak RSS `<= 512 MiB` and 30x `multi` peak RSS `<= 1,500 MiB`.
- **Guardrail:** `0` Picard parity regressions in `tools/parity_gate.sh` and `0` 30x WGS metric, flag, or tag mismatches vs Picard 3.4.0.
- **Method:** `python3 -c 'import json; d=json.load(open("benchmarks/duel/losses.json")); print(d["run_id"], len(d["losses"]), [l["kind"] for l in d["losses"]])'` and `tools/colab_duel.sh launch <session> REF=main`

### G3 — Reproducible Evidence, Docs, and Marketing Site Integrity

- **Metric:** Pass count across the 8 repository evidence/link/site/card verifiers plus live ReadTheDocs HTTP status and TTFB.
- **Baseline:** `8/8` verifiers PASS (`verify_command_matrix`, `verify_ci_coverage`, `verify_benchmark_log_evidence`, `verify_benchmark_suite_coverage`, `verify_readme_links`, `verify_site_links`, `render_competitor_card --check`, `build_marketing_site --check` across `10` pages); live `turbo-picard.readthedocs.io/en/latest/` HTTP `200` (`384 ms` TTFB `/`, `351 ms` `/commands/`, `327 ms` `/evidence/`) (measured 2027-01-01).
- **Target:** `8/8` verifiers PASS on every push and `3/3` core ReadTheDocs routes HTTP `200` with TTFB `< 500 ms` (standard).
- **Guardrail:** `0` hand-edited competitor-card assets (`tools/render_competitor_card.py --check` exit `0`) and `0` broken README or site links.
- **Method:** `python3 tools/verify_readme_links.py && python3 tools/verify_site_links.py && python3 tools/verify_benchmark_log_evidence.py && python3 tools/verify_benchmark_suite_coverage.py && python3 tools/render_competitor_card.py --check && uv run --no-project --with PyYAML python tools/build_marketing_site.py --check && curl -sS -o /dev/null -w "%{http_code} %{time_starttransfer}\n" https://turbo-picard.readthedocs.io/en/latest/`

### G4 — Fast Inner-Loop Feedback and Escape Containment

- **Metric:** Inner-loop verification runtime and open ranked holes in `NET.md`.
- **Baseline:** Inner-loop `pytest -q tools/test_duel.py tools/test_parity_compare.py` passes (`51 passed, 1 skipped, 20 subtests`) in `0.30 s`; full `tools/` pytest (`564 passed`) in `12.24 s`; `14` logged escapes and `1` open ranked hole in `NET.md` (`riker multi` field mapping and `--picard-ref` 30x Picard reference wiring closed in `b64321b7`; only cold-cache `drop_caches` timing remains) (measured 2027-01-01).
- **Target:** Keep inner-loop Python verification `< 1 s`, full `tools/` pytest `< 15 s`, and `<= 1` open ranked hole in `NET.md` (standard; 2027-02-01 target met on 2027-01-01).
- **Guardrail:** `0` unproved escape entries in `NET.md` and `tools/verify_ci_coverage.py` exit `0` so every new verifier runs in CI.
- **Method:** `uv run --no-project --with PyYAML --with pytest python -m pytest -q tools/test_duel.py tools/test_parity_compare.py && uv run --no-project --with PyYAML python tools/verify_ci_coverage.py`

## Subsystem goals

### MarkDuplicates & Formal Proofs (`crates/turbo-picard-markdup`, `formal/`) → serves G1, G2

- **Metric:** Z3 theorem/mutant pass count, TLA+ `CompactMateCache` invariant status, and 30x `MarkDuplicates` wall time / peak RSS.
- **Baseline:** Z3 `8/8` UNSAT theorems & `8/8` SAT mutants in `131.4 ms`; `CompactMateCache` deadlock-free TLA+ spec with `5` invariants, `3` broken-transition mutants, and `4` escape controls; 30x `MarkDuplicates` `43m 07s` / `354 MB` RSS vs Picard `3h 30m 07s` / `34.4 GB` (measured 2027-01-01).
- **Target:** `8/8` Z3 theorems & `8/8` mutants green in `< 500 ms` on every change, `0` TLA+ violations, and `markdup-qgroup` 15x passing under `2 GiB` RSS in the next Colab duel.
- **Guardrail:** `0` mismatches on duplicate flags, optical counts, or `DT`/`DS`/`DI`/`PG` tags vs Picard 3.4.0 on `tools/parity_gate.sh`.
- **Method:** `python3 formal/verify_markdup_z3.py && bash formal/run-formal.sh`

### Multi-Collector QC (`CollectWgsMetrics`, `CollectMultipleMetrics`) → serves G2

- **Metric:** 4x/15x/30x `wgs` and `multi` wall time and peak RSS vs `riker` in `benchmarks/duel/SCOREBOARD.md`.
- **Baseline:** `wgs` ranks #1 on AMD EPYC 7B12 (`4x` `21.2 s` / `141 MiB` vs `riker` `31.3 s` / `490 MiB`; `10x` `44.9 s` / `168 MiB` exact parity vs `riker` `57.4 s` / `490 MiB`); `4x multi` now ranks #1 on both speed and RAM (`83.8 s` / `1,082 MiB` vs `riker` `105.1 s` / `1,215 MiB`, where `riker` differs across `2,245` fields); `15x`/`30x` EPYC refresh in progress (measured 2027-01-01).
- **Target:** Keep `wgs` #1 across 4x/15x/30x and confirm `multi` peak RSS `<= 1,500 MiB` and wall time within `1.1x` of `riker` after refreshing the duel on `main`.
- **Guardrail:** Exact printed-precision parity on every metric and histogram row vs Picard (`same_printed_value`) and `0` regressions on `gc_bias_counts_mismatches_against_preloaded_reference`.
- **Method:** `tools/colab_duel.sh launch <session> REF=main` and `cat benchmarks/duel/SCOREBOARD.md`

### Verification, Isolation & Agent Contract (`verify`, `mcp`, `packaging/`) → serves G1, G3

- **Metric:** Pass rate on CLI isolation, redaction, and sdist completeness checks.
- **Baseline:** `564/564` non-skipped `tools/` tests PASS and `tools/verify_ci_coverage.py` PASS, covering `verify --demo`, `agent_contract` sidecar collision checks, `public_formats_never_render_untrusted_strings`, and sdist member scans (measured 2027-01-01).
- **Target:** `100%` pass across all isolation, redaction, and release-archive member tests on every release tag (`v0.1.26+`).
- **Guardrail:** `0` writes into input directories during `verify`/`trial` and `0` workspace paths or record values rendered in `report.html`, `summary.md`, or `junit.xml`.
- **Method:** `uv run --no-project --with PyYAML --with pytest python -m pytest -q tools && cargo test -p turbo-picard-cli --locked`
