from __future__ import annotations

import unittest

import pytest

from tools.merge_fixture import compare


class MergeFixtureTests(unittest.TestCase):
    def test_unsorted_accepts_only_interleaving_between_sources(self) -> None:
        streams = [["a", "b"], ["c", "d"]]
        native = ["a", "b", "c", "d"]
        compare("unsorted", streams, native, ["c", "a", "d", "b"])
        with pytest.raises(ValueError, match="within a source"):
            compare("unsorted", streams, native, ["b", "c", "a", "d"])
        with pytest.raises(ValueError, match="concatenate"):
            compare("unsorted", streams, ["c", "a", "b", "d"], native)
        for order in ["queryname", "coordinate"]:
            with pytest.raises(ValueError, match="ordered records"):
                compare(order, streams, native, ["a", "c", "b", "d"])

    def test_every_order_protects_record_fields_and_multiplicity(self) -> None:
        a, b = "read-a\t0", "read-b\t4"
        for order in ["unsorted", "coordinate", "queryname"]:
            for bad in [[a], [b, b], [a, "read-b\t0"], [a, b, b]]:
                for left, right in [(bad, [a, b]), ([a, b], bad), (bad, bad)]:
                    with pytest.raises(ValueError, match="records or multiplicities"):
                        compare(order, [[a], [b]], left, right)
