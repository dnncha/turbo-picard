from __future__ import annotations

import sys
from collections import Counter
from pathlib import Path


def records(path: Path, order: str) -> list[str]:
    lines = path.read_text().splitlines()
    hd = [row for row in lines if row.startswith("@HD\t")]
    if len(hd) != 1 or [s for s in hd[0].split("\t") if s.startswith("SO:")] != [f"SO:{order}"]:
        raise ValueError(f"{path.name} must declare SO:{order}")
    if [row for row in lines if row.startswith("@SQ\t")] != ["@SQ\tSN:chr1\tLN:1000"]:
        raise ValueError(f"{path.name} sequence dictionary changed")
    return [row for row in lines if not row.startswith("@")]


def compare(order: str, inputs: list[list[str]], native: list[str], picard: list[str]) -> None:
    expected = [row for stream in inputs for row in stream]
    if not expected or any(set(a) & set(b) for i, a in enumerate(inputs) for b in inputs[i + 1 :]):
        raise ValueError("the fixture must use distinct records per input")
    for label, rows in (("native", native), ("Picard", picard)):
        if Counter(rows) != Counter(expected):
            raise ValueError(f"{label} changed records or multiplicities")
    if order == "unsorted":
        if native != expected:
            raise ValueError("native unsorted output must concatenate the inputs")
        for stream in inputs:
            members = set(stream)
            if [row for row in picard if row in members] != stream:
                raise ValueError("Picard changed the order within a source stream")
    elif order in ("queryname", "coordinate"):
        if native != picard:
            raise ValueError(f"MergeSamFiles {order} ordered records differ from Picard")
    else:
        raise ValueError(f"unknown sort order {order}")


if __name__ == "__main__":
    root = Path(sys.argv[1])
    sort_order = sys.argv[2]
    compare(
        sort_order,
        [records(root / f"input-{part}.sam", "coordinate") for part in ("a", "b")],
        records(root / f"turbo-{sort_order}.sam", sort_order),
        records(root / f"picard-{sort_order}.sam", sort_order),
    )
    print(f"MergeSamFiles {sort_order} full records and order contract match Picard")
