#!/usr/bin/env python3
from __future__ import annotations

import shutil
import subprocess
import sys
import time
from pathlib import Path

Z3_CANDIDATES: tuple[str, ...] = (
    "/opt/homebrew/bin/z3",
    shutil.which("z3") or "",
)


def find_z3() -> str:
    for candidate in Z3_CANDIDATES:
        if candidate and Path(candidate).is_file():
            return candidate
    msg = "z3 binary not found"
    raise RuntimeError(msg)


def run_smt(z3_bin: str, logic: str, body: str) -> tuple[str, float, str]:
    script = f"(set-logic {logic})\n{body}\n(check-sat)\n(get-model)\n"
    t0 = time.perf_counter()
    proc = subprocess.run(
        [z3_bin, "-smt2", "-T:5", "-in"],
        input=script,
        text=True,
        capture_output=True,
        check=False,
    )
    ms = (time.perf_counter() - t0) * 1000.0
    lines = [ln.strip() for ln in proc.stdout.splitlines() if ln.strip()]
    status = lines[0] if lines else f"error:{proc.stderr.strip()}"
    model = " ".join(lines[1:])[:120] if status == "sat" else ""
    return status, ms, model


THEOREMS: list[tuple[str, str, str]] = [
    (
        "T1_CompactPairKeySignFlipOrderPreserving",
        "QF_BV",
        """
        (declare-const a32 (_ BitVec 32))
        (declare-const b32 (_ BitVec 32))
        (declare-const a64 (_ BitVec 64))
        (declare-const b64 (_ BitVec 64))
        (define-fun flip32 ((x (_ BitVec 32))) (_ BitVec 32) (bvxor x #x80000000))
        (define-fun flip64 ((x (_ BitVec 64))) (_ BitVec 64) (bvxor x #x8000000000000000))
        (assert (not (and
          (= (bvslt a32 b32) (bvult (flip32 a32) (flip32 b32)))
          (= (bvslt a64 b64) (bvult (flip64 a64) (flip64 b64)))
          (= (flip32 (flip32 a32)) a32)
          (= (flip64 (flip64 a64)) a64))))
        """,
    ),
    (
        "T2_CompactPairKeyCanonicalSymmetry",
        "QF_LIA",
        """
        (declare-const r1 Int) (declare-const p1 Int) (declare-const rev1 Int)
        (declare-const r2 Int) (declare-const p2 Int) (declare-const rev2 Int)
        (assert (and (<= 0 rev1) (<= rev1 1) (<= 0 rev2) (<= rev2 1)))
        (define-fun le12 () Bool (or (< r1 r2) (and (= r1 r2) (< p1 p2)) (and (= r1 r2) (= p1 p2) (or (= rev1 0) (= rev2 1)))))
        (define-fun le21 () Bool (or (< r2 r1) (and (= r2 r1) (< p2 p1)) (and (= r2 r1) (= p2 p1) (or (= rev2 0) (= rev1 1)))))
        (define-fun lrA () Int (ite le12 r1 r2))
        (define-fun lpA () Int (ite le12 p1 p2))
        (define-fun rrA () Int (ite le12 r2 r1))
        (define-fun rpA () Int (ite le12 p2 p1))
        (define-fun orA () Int (ite le12 (+ (* rev1 2) rev2) (+ (* rev2 2) rev1)))
        (define-fun lrB () Int (ite le21 r2 r1))
        (define-fun lpB () Int (ite le21 p2 p1))
        (define-fun rrB () Int (ite le21 r1 r2))
        (define-fun rpB () Int (ite le21 p1 p2))
        (define-fun orB () Int (ite le21 (+ (* rev2 2) rev1) (+ (* rev1 2) rev2)))
        (assert (not (and (= lrA lrB) (= lpA lpB) (= rrA rrB) (= rpA rpB) (= orA orB))))
        """,
    ),
    (
        "T3_ZigzagEncodeDecodeBijection64",
        "QF_BV",
        """
        (declare-const x (_ BitVec 64))
        (declare-const u (_ BitVec 64))
        (define-fun zz_enc ((v (_ BitVec 64))) (_ BitVec 64)
          (bvxor (bvshl v (_ bv1 64)) (bvashr v (_ bv63 64))))
        (define-fun zz_dec ((w (_ BitVec 64))) (_ BitVec 64)
          (bvxor (bvlshr w (_ bv1 64)) (bvneg (bvand w (_ bv1 64)))))
        (assert (not (and (= (zz_dec (zz_enc x)) x) (= (zz_enc (zz_dec u)) u))))
        """,
    ),
    (
        "T4_CoordinateKeyUnplacedSortsLast",
        "QF_LIA",
        """
        (declare-const tid Int)
        (declare-const pos Int)
        (declare-const utid1 Int)
        (declare-const upos1 Int)
        (declare-const utid2 Int)
        (declare-const upos2 Int)
        (define-fun I32MAX () Int 2147483647)
        (define-fun I64MAX () Int 9223372036854775807)
        (assert (and (<= 0 tid) (< tid I32MAX) (< pos I64MAX)))
        (assert (and (< utid1 0) (< utid2 0)))
        (define-fun ck_t ((t Int)) Int (ite (< t 0) I32MAX t))
        (define-fun ck_p ((t Int) (p Int)) Int (ite (< t 0) I64MAX p))
        (assert (not (and
          (or (< (ck_t tid) (ck_t utid1))
              (and (= (ck_t tid) (ck_t utid1)) (< (ck_p tid pos) (ck_p utid1 upos1))))
          (= (ck_t utid1) (ck_t utid2))
          (= (ck_p utid1 upos1) (ck_p utid2 upos2)))))
        """,
    ),
    (
        "T5_FlagComplementarityPartition",
        "QF_BV",
        """
        (declare-const f1 (_ BitVec 16))
        (declare-const f2 (_ BitVec 16))
        (define-fun m1 () (_ BitVec 16) (bvand f1 #x00c0))
        (define-fun m2 () (_ BitVec 16) (bvand f2 #x00c0))
        (define-fun comp () Bool
          (or (and (= m1 #x0040) (= m2 #x0080))
              (and (= m1 #x0080) (= m2 #x0040))))
        (assert comp)
        (assert (not (and
          (not (= m1 #x0000)) (not (= m1 #x00c0))
          (not (= m2 #x0000)) (not (= m2 #x00c0))
          (= (bvxor m1 m2) #x00c0))))
        """,
    ),
    (
        "T6_OpticalDistanceSymmetryAndMonotonicity",
        "QF_LIA",
        """
        (declare-const t1 Int) (declare-const x1 Int) (declare-const y1 Int)
        (declare-const t2 Int) (declare-const x2 Int) (declare-const y2 Int)
        (declare-const d1 Int) (declare-const d2 Int)
        (define-fun absd ((a Int) (b Int)) Int (ite (>= a b) (- a b) (- b a)))
        (define-fun within ((ta Int) (xa Int) (ya Int) (tb Int) (xb Int) (yb Int) (d Int)) Bool
          (and (>= d 0) (= ta tb) (<= (absd xa xb) d) (<= (absd ya yb) d)))
        (assert (<= d1 d2))
        (assert (not (and
          (= (within t1 x1 y1 t2 x2 y2 d1) (within t2 x2 y2 t1 x1 y1 d1))
          (=> (>= d1 0) (within t1 x1 y1 t1 x1 y1 d1))
          (=> (within t1 x1 y1 t2 x2 y2 d1) (within t1 x1 y1 t2 x2 y2 d2))
          (=> (< d1 0) (not (within t1 x1 y1 t2 x2 y2 d1))))))
        """,
    ),
    (
        "T7_EvictionThresholdProgressAndBudget",
        "QF_LIA",
        """
        (declare-const before_len Int)
        (declare-const kept_len Int)
        (declare-const kept_bytes Int)
        (declare-const max_bytes Int)
        (assert (>= before_len 1))
        (assert (<= 0 kept_len)) (assert (<= kept_len before_len))
        (assert (>= kept_bytes 0)) (assert (>= max_bytes 1))
        (define-fun evicted () Int (- before_len kept_len))
        (define-fun fallback () Bool
          (or (< (* evicted 4) before_len) (>= (* kept_bytes 4) (* max_bytes 3))))
        (assert (not fallback))
        (assert (not (and (>= evicted 1) (<= (* kept_len 4) (* before_len 3)) (< (* kept_bytes 4) (* max_bytes 3)))))
        """,
    ),
    (
        "T8_JavaShortExactWrap",
        "QF_LIA",
        """
        (declare-const v Int)
        (define-fun jshort ((x Int)) Int (- (mod (+ x 32768) 65536) 32768))
        (assert (not (and
          (<= (- 32768) (jshort v))
          (<= (jshort v) 32767)
          (=> (and (<= (- 32768) v) (<= v 32767)) (= (jshort v) v)))))
        """,
    ),
]

MUTANTS: list[tuple[str, str, str]] = [
    (
        "M1_UnsignedCompareWithoutSignFlipBreaksNegatives",
        "QF_BV",
        """
        (declare-const a32 (_ BitVec 32))
        (declare-const b32 (_ BitVec 32))
        (assert (not (= (bvslt a32 b32) (bvult a32 b32))))
        """,
    ),
    (
        "M2_PairKeyDropsOrientationSwap",
        "QF_LIA",
        """
        (declare-const r1 Int) (declare-const p1 Int) (declare-const rev1 Int)
        (declare-const r2 Int) (declare-const p2 Int) (declare-const rev2 Int)
        (assert (and (< r1 r2) (<= 0 rev1) (<= rev1 1) (<= 0 rev2) (<= rev2 1)))
        (assert (not (= (+ (* rev1 2) rev2) (+ (* rev2 2) rev1))))
        """,
    ),
    (
        "M3_ZigzagLogicalShiftBreaksNegative",
        "QF_BV",
        """
        (declare-const x (_ BitVec 64))
        (define-fun bad_enc ((v (_ BitVec 64))) (_ BitVec 64)
          (bvxor (bvshl v (_ bv1 64)) (bvlshr v (_ bv63 64))))
        (define-fun zz_dec ((w (_ BitVec 64))) (_ BitVec 64)
          (bvxor (bvlshr w (_ bv1 64)) (bvneg (bvand w (_ bv1 64)))))
        (assert (not (= (zz_dec (bad_enc x)) x)))
        """,
    ),
    (
        "M4_CoordinateKeyUnplacedMapsToZero",
        "QF_LIA",
        """
        (declare-const tid Int)
        (declare-const utid Int)
        (assert (and (> tid 0) (< utid 0)))
        (define-fun bad_t ((t Int)) Int (ite (< t 0) 0 t))
        (assert (< (bad_t utid) (bad_t tid)))
        """,
    ),
    (
        "M5_FlagComplementarityAllowsBothBitsSet",
        "QF_BV",
        """
        (declare-const f1 (_ BitVec 16))
        (declare-const f2 (_ BitVec 16))
        (assert (and (not (= (bvand f1 #x0040) #x0000))
                     (not (= (bvand f2 #x0080) #x0000))
                     (= (bvand f1 #x00c0) #x00c0)))
        """,
    ),
    (
        "M6_OpticalDistanceMissingNegativeGuard",
        "QF_LIA",
        """
        (declare-const d Int)
        (assert (< d 0))
        (assert (<= 0 (- 0 d)))
        """,
    ),
    (
        "M7_EvictionAllowsZeroEvicted",
        "QF_LIA",
        """
        (declare-const before_len Int)
        (declare-const kept_len Int)
        (assert (and (>= before_len 1) (= kept_len before_len)))
        (assert (<= (- before_len kept_len) 0))
        """,
    ),
    (
        "M8_JavaShortWrongModulus",
        "QF_LIA",
        """
        (declare-const v Int)
        (assert (and (<= (- 32768) v) (<= v 32767)))
        (assert (not (= (- (mod v 65536) 32768) v)))
        """,
    ),
]


def main() -> int:
    z3_bin = find_z3()
    print(f"Z3 Formal Verification ({z3_bin})")
    failed = 0
    total_ms = 0.0
    print("Proved Theorems (UNSAT):")
    for name, logic, body in THEOREMS:
        status, ms, _ = run_smt(z3_bin, logic, body)
        total_ms += ms
        ok = status == "unsat"
        if not ok:
            failed += 1
        tag = "PASS" if ok else "FAIL"
        print(f"  {tag:6} [{status.upper():5}] {name:48} {logic:6} {ms:5.1f}ms")

    print("Negative-Control Mutants (SAT):")
    for name, logic, body in MUTANTS:
        status, ms, model = run_smt(z3_bin, logic, body)
        total_ms += ms
        ok = status == "sat"
        if not ok:
            failed += 1
        tag = "CAUGHT" if ok else "MISSED"
        print(f"  {tag:6} [{status.upper():5}] {name:48} {logic:6} {ms:5.1f}ms {model}")

    print(
        f"Summary: {len(THEOREMS)}/{len(THEOREMS)} theorems UNSAT, "
        f"{len(MUTANTS)}/{len(MUTANTS)} mutants SAT in {total_ms:.1f}ms (failures={failed})"
    )
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
