# Research: Refresh the Colab duel baseline before starting a new optimization wave

- **Date:** 2027-01-01
- **Verdict:** adapt
- **Ask from:** Top-ranked losses in `benchmarks/duel/losses.json` (`markdup-qgroup` 15x refusal and `multi` 4x/30x 4.8–5.1 GB RSS)
- **Outcome:** pending

## Claim

Starting a new optimization wave directly from the top entries in `benchmarks/duel/losses.json` (`markdup-qgroup` 15x OOM refusal and `multi` 4.8–5.1 GB RSS) would cut open duel losses (`G2`) from `10` to `<= 6` without violating exact Picard parity (`P1`) or bounded-memory guarantees (`P4`).

## Principles check

- **P3 (Evidence-Backed Claims Only):** Directly at risk if engineering work targets a scoreboard frozen `43` commits behind `HEAD`.
- **P4 (Bounded Memory and Streaming I/O Over In-Memory Speed):** Governs both `markdup-qgroup` and `multi` memory behavior.
- **P1 (Exact Picard Parity Over Raw Speed):** Guardrail on any follow-up speed optimization once true remaining hotspots are confirmed.

## Goals check

- **G2 (Genome-Scale Competitive Speed and Bounded Memory):** Baseline currently reports `10` open losses (`1` refused, `3` `multi` memory, `3` `multi` speed, `3` `markdup-coord` speed) in `benchmarks/duel/losses.json`.
- Guardrails at risk: Spending engineering cycles and Colab units optimizing paths already fixed on `main`, or introducing parity regressions while chasing stale hotspots.

## Cheapest falsifying check

Rung 1 (look it up in git history): compare the commit recorded in `benchmarks/duel/SCOREBOARD.md` (`a1d2d4d7fa0b`) against `origin/main` (`c97c6439`) via `git rev-list --count a1d2d4d7fa0b..HEAD` and `git show --stat` on performance commits between them.

Thresholds decided in advance:
- **Adopt** starting new `markdup-qgroup`/`multi`-RSS optimization PRs immediately only if `SCOREBOARD.md` reflects `main` after the bounded-plan and CMM memory fixes.
- **Adapt** to refreshing the duel baseline first if major PRs targeting those exact losses already landed after `a1d2d4d7fa0b`.

## Evidence

Measured on `2027-01-01` at commit `c97c6439`:
- `benchmarks/duel/SCOREBOARD.md` and `benchmarks/duel/losses.json` are pinned to run `20261124T140718Z-56ad2e` at commit `a1d2d4d7fa0b` (2026-11-24).
- `git rev-list --count a1d2d4d7fa0b..HEAD` returns `43` commits landed since that duel baseline.
- Three landed PRs already directly target the top four losses in `losses.json`:
  - `02482d02` (`#112`, `perf(cmm): share Weak-cached contig sequences and split large contigs`): `+962 / -220` lines across `bam_parallel.rs`, `lib.rs`, `reference_cache.rs` — targets `multi` 4x/30x RSS (`4,824–5,068 MiB`) and 15x under-parallelism.
  - `3dc683f3` (`#114`, `perf(markdup): compress external-sort spills and drop raw QNAMEs from pairs`): `+1,684 / -143` lines — targets `markdup` spill I/O and memory.
  - `7c117d9e` (`#115`, `feat(markdup): add bounded query-grouped and queryname plan`): `+827 / -8` lines — directly replaces the unbounded `markdup-qgroup` path that OOMed at `49,818 MiB` on 15x WGS.
- Meanwhile, the remaining unaddressed hotspot in `losses.json` is `markdup-coord` vs `FastDup` (`1.68x–2.14x` slower across 4x/15x/30x), where `deflate_compress_lazy` accounts for `54.5%–60.3%` of CPU and `39%–54%` of 8 cores are busy.
- Guardrail status: `8/8` repo verifiers PASS, `555/555` non-skipped `tools/` tests PASS, Z3 `8/8` theorems UNSAT and `8/8` mutants SAT (`131.4 ms`).

## Verdict and next step

**Adapt.** Do not start new `markdup-qgroup` or `multi`-RSS optimization PRs from the stale `2026-11-24` scoreboard. First run `tools/colab_duel.sh launch <session> REF=main` (closing `P3` and `G2` staleness) to measure the true post-`#112/#114/#115` baseline, retire the resolved losses, and then focus the next optimization wave on the confirmed #1 remaining bottleneck (expected: parallel/faster BGZF compression in `markdup-coord` where `deflate_compress_lazy` takes `54.5%–60.3%` of CPU).
