turbo-picard vs riker
=====================

`riker <https://github.com/fulcrumgenomics/riker>`_ and ``turbo-picard`` both
run Picard-style sequencing QC in Rust with single-pass multi-collector scans.
They differ on **Picard parity, peak RAM, multi-metric speed, and command
breadth**:

* ``turbo-picard`` keeps Picard's command names, ``KEY=VALUE`` and GATK4 flags,
  and exact Picard-checked metrics and histograms. It also runs native
  ``MarkDuplicates``, ``SortSam``, ``MergeSamFiles``, ``SamToFastq``,
  ``FastqToSam``, ``FixMateInformation``, and VCF tools.
* ``riker`` uses its own subcommands (``wgs``, ``alignment``, ``isize``,
  ``gcbias``, ``basic``, ``multi``, ``hybcap``) and simplified TSV outputs.
  Riker documents intentional metric changes in `ERRATA.md
  <https://github.com/fulcrumgenomics/riker/blob/main/ERRATA.md>`_.

Head-to-head GRCh38 duel (``CollectWgsMetrics`` & ``CollectMultipleMetrics``)
-----------------------------------------------------------------------------

Measured on 1000 Genomes ``HG02675`` GRCh38 BAMs on an 8-vCPU AMD EPYC 7B12
host (warm page cache, 3 repeats; ``benchmarks/duel/SCOREBOARD.md``). **Bold**
marks each leader:

.. list-table::
   :header-rows: 1
   :widths: 22 22 12 12 18 14

   * - Task & depth
     - Tool
     - Wall time
     - Peak RSS
     - Advantage
     - Picard parity
   * - **4x CollectWgsMetrics**
     - **Turbo Picard** (8 vCPU)
     - **21.2 s**
     - **141 MiB**
     - **50.7x vs Picard · 1.48x & 3.5x RAM vs riker**
     - Not compared\*
   * - 4x CollectWgsMetrics
     - ``riker wgs`` (8T)
     - 31.3 s
     - 490 MiB
     - 34.3x vs Picard
     - ✗ Differs (6 fields)
   * - 4x CollectWgsMetrics
     - Picard 3.5.0 (1T)
     - 1,073.1 s
     - 2,325 MiB
     - 1.0x reference
     - ✓ Reference
   * - **4x CollectMultipleMetrics**
     - **Turbo Picard** (8 vCPU, 6 tools)
     - **83.8 s**
     - **1,082 MiB**
     - **#1 speed & RAM · 1.25x faster & 11% less RAM vs riker**
     - Not compared\*
   * - 4x CollectMultipleMetrics
     - ``riker multi`` (8T)
     - 105.1 s
     - 1,215 MiB
     - 14.9x vs Picard · 12.3% more RAM
     - ✗ Differs (2,245 fields)
   * - 4x CollectMultipleMetrics
     - Picard 3.5.0 (1T)
     - 1,570.1 s
     - 2,078 MiB
     - 1.0x reference
     - ✓ Reference
   * - **10x CollectWgsMetrics**
     - **Turbo Picard** (8 vCPU)
     - **44.9 s**
     - **168 MiB**
     - **36.5x vs Picard · 2.9x less RAM vs riker**
     - **✓ Exact**
   * - 10x CollectWgsMetrics
     - ``riker wgs`` (8T)
     - 57.4 s
     - 490 MiB
     - 28.6x vs Picard
     - ✗ Differs
   * - 10x CollectWgsMetrics
     - Picard 3.5.0 (1T)
     - 1,639.6 s
     - 2,863 MiB
     - 1.0x reference
     - ✓ Reference

\*In the 4x duel run, a runner cleanup bug (fixed afterward) removed Turbo Picard
outputs before grading. All 49 scripts in ``tools/parity_gate.sh`` pass against
Picard 3.4.0. Direct whole-genome ``CollectWgsMetrics`` parity is verified on
4x (Picard 3.5.0, i7-8700), 10x (Picard 3.5.0, AMD EPYC), and 30x (Picard
3.4.0, Colab).

In the 4x duel, ``riker multi`` differed from Picard across **2,245 compared
fields**. Examples include ``MIN_INSERT_SIZE`` (2.0 vs 1.0) and per-cycle
``PCT_N`` (0.0 vs non-zero). ``riker wgs`` differed on ``SD_COVERAGE``,
``MEAN_COVERAGE``, and ``FOLD_80_BASE_PENALTY``.

Cold-cache desktop comparison (Intel i7-8700, 6 threads)
--------------------------------------------------------

Separate cold-cache ``CollectWgsMetrics`` runs on 1000 Genomes ``HG02675``
(16 GB RAM; see ``benchmarks/wgs-coverage-2026-11-13/README.md``). No Picard
reference ran on 15x or 30x on this machine; Riker's simplified TSV schema and
ERRATA differ from Picard by design:

.. list-table::
   :header-rows: 1
   :widths: 18 24 14 14 18 12

   * - Depth
     - Tool
     - Wall time
     - Peak RSS
     - Advantage
     - Parity
   * - **4x WGS**
     - **Turbo Picard** (6 workers)
     - **21.8–22.6 s**
     - **125 MB**
     - **#1 (~47x vs Picard · 4.0x RAM vs Riker)**
     - **✓ Exact**
   * - 4x WGS
     - ``riker wgs`` 0.5.0 (6T)
     - 29.7 s
     - 504 MB
     - 35x vs Picard
     - ✗ Differs
   * - 4x WGS
     - Picard 3.5.0 (1T)
     - 1,033.8 s
     - 1,468 MB
     - 1.0x reference
     - ✓ Reference
   * - **15x WGS**
     - **Turbo Picard** (6 workers)
     - 65.4–82.6 s
     - **274 MB**
     - **Lowest RAM (~1.9x vs Riker)**
     - Not compared
   * - 15x WGS
     - ``riker wgs`` 0.5.0 (6T)
     - 78.2–79.7 s
     - 518 MB
     - Competitive wall time
     - ✗ Schema differs
   * - 30x WGS
     - Turbo Picard *(pre-PR #76)*
     - 193.5 s
     - **412 MB**
     - **Lowest RAM**
     - Not compared
   * - 30x WGS
     - ``riker wgs`` 0.5.0 (6T)
     - **147.4 s**
     - 510 MB
     - Fastest pre-PR #76
     - ✗ Schema differs

Before PR #76, hitting ``LOCUS_ACCUMULATION_CAP=100,000`` on 30x WGS fell back
to single-threaded contig reprocessing. PR #76 replaced that path with targeted
cluster reprocessing.

Small-input smoke check (``gatk-na12878-mito``)
~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~

On a 2.1 MB mitochondrial BAM
(``benchmarks/riker-comparison/evidence/bench_qc_vs_riker.md``):

* **wgs-only:** ``turbo-picard CollectWgsMetrics`` **0.012 s** vs ``riker wgs``
  0.024 s (**2.10x faster**) vs Picard 7.302 s.
* **wgs-bundle:** ``turbo-picard CollectMultipleMetrics`` **0.025 s** vs
  ``riker multi`` 0.053 s (**2.14x faster**) vs Picard 11.801 s.

Use the GRCh38 tables above for production sizing, because this smoke shard
omits peak RSS.

What overlaps
-------------

.. list-table::
   :header-rows: 1

   * - Picard command
     - riker command
   * - ``CollectWgsMetrics``
     - ``riker wgs``
   * - ``CollectAlignmentSummaryMetrics``
     - ``riker alignment``
   * - ``CollectInsertSizeMetrics``
     - ``riker isize``
   * - ``CollectGcBiasMetrics``
     - ``riker gcbias``
   * - ``CollectBaseDistributionByCycle``, ``MeanQualityByCycle``,
       ``QualityScoreDistribution``
     - part of ``riker basic``
   * - ``CollectMultipleMetrics``
     - ``riker multi``
   * - ``CollectHsMetrics``
     - ``riker hybcap``
   * - ``CollectRnaSeqMetrics``
     - ``riker rna``
   * - ``CollectSamErrorMetrics``
     - ``riker error``

When to choose each tool
------------------------

Choose ``turbo-picard`` when:

* You want faster WGS and multi-metric QC with lower peak RAM without rewriting
  Picard flags, WDL/Nextflow modules, or MultiQC parsers.
* You need exact Picard metric definitions, histograms, or preprocessing steps
  in one binary (``MarkDuplicates``, ``SortSam``, ``MergeSamFiles``,
  ``SamToFastq``, ``FastqToSam``, ``FixMateInformation``, VCF tools).
* You want automatic fallback to upstream Picard for unsupported commands.

Choose ``riker`` when:

* You are building a new QC-only pipeline that prefers Riker's subcommands,
  simplified TSV outputs, plots, GTF/GFF3 RNA-seq models, or BigWig depth
  tracks without Picard compatibility constraints.

Current turbo-picard QC limits
------------------------------

``CollectHsMetrics`` runs native ALL_READS metrics, histograms, per-target, and
per-base outputs. ``CollectRnaSeqMetrics`` runs native refFlat multi-level
metrics, histograms, and chart PDFs. ``CollectSamErrorMetrics`` supports
error, indel-error, and overlapping-read calculators across all 26 default
stratifiers.

Unsupported options (such as GTF/GFF3 gene models or VCF variant filtering)
delegate to upstream Picard. Chart sidecars are lightweight vector PDFs instead
of Picard's R plots. See :doc:`fallback` and :doc:`commands`.

How to benchmark them fairly
----------------------------

Run the repository smoke helper or follow the GRCh38 duel runner:

.. code-block:: bash

   python3 tools/bench_qc_vs_riker.py --smoke --skip-build --allow-missing-riker

For genome-scale comparisons, see ``benchmarks/duel/README.md`` and
``benchmarks/wgs-coverage-2026-11-13/README.md``. Fair comparison rules:

* Use the same coordinate-sorted BAM or CRAM and reference FASTA for all tools.
* Match thread counts and compare bundle profiles against bundle profiles.
* Grade output parity separately from wall time.
* Publish wall time, peak RSS, and exact tool versions together.
