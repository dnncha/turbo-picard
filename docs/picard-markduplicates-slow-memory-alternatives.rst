Why Picard jobs get slow and memory-hungry, and how to test a replacement safely
================================================================================

.. note::

   Looking for a practical starting point? See `MarkDuplicates memory diagnosis and native trial <https://turbo-picard.readthedocs.io/en/latest/solutions/markduplicates-memory/>`_.


*Picard has earned its place in genomics pipelines. That makes performance work harder, not easier: a faster command is useless if it quietly changes the scientific contract.*

.. rubric:: Engineering note

**Author:** Donncha O'Toole · **Published:** 4 September 2026 · **Rewritten:** 4 September 2026 · **Evidence baseline:** Turbo Picard 0.1.12 against Picard 3.4.0

.. note::

   **v0.1.23 update:** On 30x GRCh38 WGS (``HG02675``, 740.4M reads), ``turbo-picard MarkDuplicates`` ran in 59 m 01 s / 355 MB RSS vs Picard 3.4.0 at 3 h 30 m 07 s / 34.4 GB (3.6x faster, 97x less RAM; Host B matched metrics and SAM columns 1–11 MD5 at 43 m 07 s / 354 MB). See the `MarkDuplicates speed & memory guide <https://turbo-picard.readthedocs.io/en/latest/solutions/markduplicates-memory/>`_ and :doc:`picard-markduplicates-errors` for current error triage.

I built `Turbo Picard <https://turbo-picard.readthedocs.io/en/latest/>`__ after looking at a familiar kind of pipeline step: the command is trusted, the interface is everywhere, and replacing it sounds far riskier than putting up with the runtime.

The cheap pitch would be “Rust fast, Java slow.” I don't think that is a useful explanation.

Picard does real work. ``MarkDuplicates`` has to decide which reads belong to the same duplicate family, choose a representative, write a new alignment file, produce metrics and, often, build an index. On a large BAM or CRAM, that work can dwarf JVM startup. On a small command repeated across hundreds of shards, the fixed cost of starting Picard can be the thing you notice most.

So the question I care about is narrower than “Is Turbo Picard faster?” Can I replace one Picard step, on the data and options I actually use, and get the same result for less time or memory?

That is testable.

.. include:: _includes/picard-performance-01.inc

.. include:: _includes/picard-performance-02.inc

.. include:: _includes/picard-performance-03.inc

.. include:: _includes/picard-performance-04.inc

.. include:: _includes/picard-performance-references.inc
