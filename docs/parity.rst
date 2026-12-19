What Parity Means
=================

``turbo-picard`` uses the word parity narrowly. It means a specific command,
with a specific input shape and option set, produced the same checked output as
upstream Picard under the comparison method named in the evidence.
It does not mean every Picard behavior has been reimplemented, and it does not
mean one small fixture proves safety for every cohort or assay.

This distinction matters. Picard is often part of a larger scientific claim,
not just a command line. If a faster replacement changes duplicate flags,
metrics tables, FASTQ pairing, validation status, or sidecar files in a way the
workflow depends on, the speedup is not useful.

.. _verify-output-checks:

How ``verify`` checks outputs
-----------------------------

``turbo-picard verify --files LEFT RIGHT`` compares existing files. Repeat
``--files`` for each pair, in the order you want them listed. Include the
reference FASTA with ``--reference`` for CRAM. Use ``--bytewise`` to require
identical bytes across every pair, including compression and metadata.
File mode rejects directories, missing paths and two names for the same file.

``turbo-picard verify COMMAND ...`` runs each program with its own output
directory. Inputs are shared. Specify reusable input paths. A failed native
run skips Picard. The timing ratio appears in private JSON only after all
outputs pass and is a single observation. The command compares generated
files, including sidecars. Missing outputs fail the check. Standard output
is compared byte for byte for supported commands without file outputs.

The default rules are specific to ``verify``. The saved studies below use
their own named comparators and can reach a different verdict.

* **SAM, BAM and CRAM** require the same sort order, ordered sequence names
  and lengths, read groups, and record order. The check includes read names,
  flags, positions, mapping qualities, CIGARs, mate fields, insert sizes,
  sequence, qualities and typed tags. Tag order may differ. The ``PG`` tag
  on a read counts. Header program lines and other header fields outside
  the listed scope are excluded. Equal-coordinate ties in a different order
  can produce a mismatch.
* **Metrics** compare classes, column headings, values and histograms in
  order, at the exact printed precision. Comment lines and blanks are
  ignored. VCF comparisons ignore ``##fileDate=``, ``##commandline=``
  and ``##Picard`` lines. Other retained lines must agree in order.
* **BAI** uses full-contig queries when both sibling BAMs are present or
  when checking a ``BuildBamIndex`` run. It compares records, including
  flags and tags, in query order. Unplaced reads and arbitrary subregions
  fall outside this check. With no BAM pair it compares the index bytes.
* **PDF** checks only the start and end markers. Inspect the chart separately.
  Other gzip streams compare all decompressed bytes, including later members.
  Remaining files compare byte for byte. Compressed outputs can produce
  different MD5 sidecars even when alignment checks pass.
* **A pass is an equality result within these rules.** Check file validity,
  downstream behavior and performance separately. The comparison stops at the
  first difference in each pair. Record, retained-line and column numbers start
  at one. Byte offsets start at zero. Counts exclude the first mismatching row.

See :doc:`quickstart` for the offline example, report privacy and CI exit codes.

What Gets Compared
------------------

The comparison target depends on the command:

* BAM or SAM transformations compare normalized record content, with headers
  ignored only when the command semantics do not require exact header identity.
* ``SortSam`` compares a coordinate-sorted record multiset so harmless tie
  ordering differences do not hide real record changes.
* The small ``MergeSamFiles`` gate compares all record fields and
  multiplicities against both input files. Coordinate and queryname outputs
  must match Picard in order. With ``SORT_ORDER=unsorted``, Turbo Picard
  concatenates inputs. Picard can interleave them using Java object identity
  in its `merge iterator <https://github.com/samtools/htsjdk/blob/master/src/main/java/htsjdk/samtools/MergingSamRecordIterator.java>`_.
  The gate verifies that each source retains its order. The general
  ``verify`` command still flags any order difference.
* New ``MarkDuplicates`` comparisons use ``markduplicates-v2``: all eleven
  scientific SAM fields, all typed auxiliary tags except ``PG``, sequence and
  read-group header definitions, and complete metrics and histogram blocks.
  Incidental record tie ordering, generated program records and numeric float
  spelling may differ; record multiplicity must match. Reference file URIs and
  synthesized ``AS:null`` are incidental; other sequence metadata is protected.
  Explicit-zone RG run
  dates compare as exact instants, including fractional seconds. Ambiguous or
  malformed dates remain exact strings; different instants fail comparison.
* Metrics commands compare stable metrics rows after removing generated comment
  headers.
* ``BuildBamIndex`` compares the exact BAI binary digest.
* ``SamToFastq`` compares first-end, second-end, and unpaired FASTQ outputs.
* ``ValidateSamFile`` compares the summary validation histogram and exit code.
* ``FixMateInformation`` compares stable SAM text with incidental ``@PG`` lines
  ignored.
* ``SetNmMdAndUqTags`` compares stable SAM text with incidental ``@PG`` lines
  ignored and optional tags sorted before comparison.

Those rules are encoded in ``tools/verify_real_data_evidence.py`` and the
command-specific parity scripts under ``tools/``. The saved evidence names the
comparison method for each command so reviewers can see the boundary.

Adversarial scientific boundaries
---------------------------------

The source checkout includes ``tools/verify_adversarial_parity.py``. CI runs it
against both reference versions and retains the exact commands, exit codes,
versions, hashes and outputs, including failed runs. Workload parity runs with
``TURBO_PICARD_REQUIRE_NATIVE=1`` so an unsupported native case cannot pass by
silently executing upstream Picard.

The BAM fixture gate executes the selected upstream version with the same
arguments as the native command and compares headers as well as records and
complete metrics. Stored fixture outputs remain historical evidence; they are
not substituted for a live run with different options. Validation exit codes
must match exactly, including the distinction between warnings and errors.

The gate checks conflicting dictionaries and read groups, representative
selection and fragment-versus-pair duplicates across SAM/BAM and different
native planners, missing qualities, mixed paired/unpaired and noise metrics,
reference-dependent validation, stale sort declarations, VCF header union and
invalid gather ordering, including exact validation exit categories and native
mate repair. Standalone and combined collectors are compared where
they share scientific logic. Mutation tests independently change each mandatory
SAM field, auxiliary tags, headers and histogram data and require comparison
failure.

``markduplicates-v2`` replaces the historical projection of selected duplicate
fields. Arbitrary tags, sequence, quality, strand and histogram deletion are no
longer accepted differences. Saved evidence keeps its original comparison label
and hashes; it is not retroactively described as v2 evidence. The existing
competitor benchmark has its own named contract and retained measurements.

SAM duplicate marking now uses the same native selection and output engine as
BAM/CRAM. Input sequence names, order, lengths and any supplied MD5 checksums
are checked before planning. Conflicting
read groups are renamed consistently in headers and records; only affected
inputs require bounded-memory temporary staging. Sorting checks actual records
before selecting a copy path. Missing quality measurements never become Phred
255, and sequence yield remains independent of quality availability.

CRAM preprocessing parity
-------------------------

``tools/verify_basic_cram_parity.sh`` compares Picard and ``turbo-picard`` on a
shared reference-backed CRAM shard for the hot preprocessing path:

* ``MarkDuplicates`` — semantic duplicate flags/tags and metrics (via
  ``tools/compare_markduplicates.py``)
* ``SortSam``, ``ViewSam``, ``RevertSam`` — record text via ``samtools view``
* ``MergeSamFiles`` — coordinate-sorted SAM record multiset digest (same rule
  as BAM real-data evidence)
* ``CleanSam`` — per-read MAPQ and CIGAR
* ``SamToFastq`` — first-end and second-end FASTQ
* ``ReplaceSamHeader`` — header lines and record order, ignoring incidental
  ``@PG`` command lines from the viewer
* ``AddOrReplaceReadGroups`` — stable SAM text
* ``ValidateSamFile`` — SUMMARY histogram rows
* ``FixMateInformation`` — stable SAM text
* ``SetNmMdAndUqTags`` — stable SAM text with optional tags sorted before
  comparison
* ``CollectQualityYieldMetrics``, ``CollectAlignmentSummaryMetrics``,
  ``CollectInsertSizeMetrics``, ``CollectBaseDistributionByCycle``,
  ``MeanQualityByCycle``, ``QualityScoreDistribution``, and
  ``CollectGcBiasMetrics`` (detail and summary) — stable metrics rows

``BuildBamIndex`` is checked on BAM, not CRAM. Picard 3.4.x rejects CRAM input
for that command, so the CRAM verifier does not claim CRAM index parity there.

``tools/verify_markdup_cram_parity.sh`` runs semantic MarkDuplicates parity on
every checked-in MarkDuplicates fixture through CRAM input and output.

``tools/verify_gatk_preprocessing_combo_parity.sh`` runs the GATK mitochondrial
BAM preprocessing chain: MarkDuplicates, SortSam on the raw shard, SortSam on
the markdup output, FixMateInformation after a queryname resort, and
SetNmMdAndUqTags with ``fixtures/reference/chrM.fa``.
For combo SetNmMdAndUqTags checks, the verifier compares the coordinate-sorted
record multiset so equivalent tie ordering inherited from upstream sorting does
not fail the pipeline evidence.

``tools/verify_gatk_mito_bam_parity.sh`` exercises the same GATK mitochondrial
shard on native BAM I/O (ViewSam through chart metrics, plus BuildBamIndex,
RevertSam, SamToFastq, CollectMultipleMetrics, CollectWgsMetrics, and
FixMateInformation). ``tools/verify_gatk_mito_cram_parity.sh`` and
``tools/verify_gatk_preprocessing_combo_cram_parity.sh`` exercise the GATK
mitochondrial fixture through CRAM input and output. They prefer the checked-in
``benchmarks/real-data/gatk-na12878-mito-cram/input.cram`` shard (CRAM 3.0 for
Picard 3.4.x compatibility). The CRAM combo script runs MarkDuplicates, SortSam
on the raw shard, SortSam on the markdup output, and SetNmMdAndUqTags on the
sorted markdup output. It also checks ViewSam, CleanSam, AddOrReplaceReadGroups,
ValidateSamFile, and the same metrics commands covered by the checked-in CRAM
real-data bundle. Maintainer regeneration for CRAM real-data evidence is
``tools/bootstrap_gatk_mito_cram_evidence.sh``; checked-in bundles are
validated with ``tools/validate_gatk_mito_cram_evidence.sh`` (also run in CI).

Shared comparison helpers live in ``tools/parity_compare.py``. Real-data
audits accept CRAM inputs when ``--reference-fasta`` is supplied to
``tools/compare_real_data.py`` and ``tools/audit_real_data.py``.

Picard 3.5.0
------------

The reference release is Picard 3.4.0. CI also runs the full parity suite
against Picard 3.5.0, the version bundled with GATK 4.7.0.0. All 45 parity
scripts pass, with two CRAM-specific adjustments that both come from HTSJDK 5.

**CRAM decoding.** Picard 3.5.0 restores ``MD`` and ``NM`` tags when it
decodes a CRAM against its reference. ``ValidateSamFile`` on a CRAM whose
records lack stored ``NM`` tags therefore no longer reports
``WARNING:MISSING_TAG_NM`` under Picard 3.5.0. Turbo Picard keeps the Picard
3.4.0 behaviour and still reports it. The same input as BAM gives the same
warning under both Picard versions. The 3.5 mitochondrial CRAM validation check
passes ``IGNORE=MISSING_TAG_NM`` to both commands, then compares the complete
reports and exact exit codes. This keeps their issue sets identical while
preserving every other diagnostic, including ``INVALID_TAG_NM`` errors. The
3.4 check uses the default warning behaviour. Record comparisons for CRAM commands
already leave ``MD`` and ``NM`` out, so no other command is affected.

**CRAM writing.** When Picard 3.5.0 writes CRAM, it sets the mate-unmapped flag
(``0x8``) on unmapped reads whose mate is mapped. On the GATK mitochondrial
fixture, ``MergeSamFiles`` to CRAM changes the flag on 424 records, for
example from ``1157`` to ``1165``. The same merge written as BAM keeps the input
flags, as does Picard 3.4.0. Turbo Picard keeps the input flags in both
formats. Against Picard 3.5.0, that check compares Turbo Picard's CRAM output
with Picard's BAM output.

What Parity Does Not Prove
--------------------------

Passing parity evidence does not prove broad switching safety by itself. It
does not cover:

* untested Picard options;
* commands still marked as fallback-only or unsupported;
* every assay, aligner, read-group layout, UMI convention, or reference build;
* all malformed-input behavior;
* Picard chart rendering for metrics commands that currently emit lightweight
  PDF sidecars.

Treat the checked-in public data as a starting point. Before a large research
workflow switches, run side-by-side comparisons on representative inputs from
that workflow and keep the JSON, Markdown, input SHA-256, source citation,
command line, Picard version, and turbo-picard version with the analysis record.

How To Use The Evidence
-----------------------

For a production-like change:

1. Start with ``turbo-picard`` beside upstream Picard, not the ``picard`` shim.
2. Compare the exact commands your workflow uses.
3. Add representative real-data evidence with ``tools/compare_real_data.py``.
4. Run ``python3 tools/verify_real_data_evidence.py --release-ready`` before a
   scientific release or Bioconda submission.
5. Switch only the proven commands, and keep upstream Picard available as
   fallback for everything else.

The pipeline guide gives a fuller sequence in :doc:`adoption`; the
current checked-in benchmark and real-data evidence is described in
:doc:`benchmarks`.
