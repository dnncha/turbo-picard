Turbo Picard
============

Native Rust implementations of **35 Picard commands** and 7 Turbo Picard utilities with familiar CLI names,
``KEY=VALUE`` or GATK4 flags, and Picard-checked outputs. All 49 scripts in
``tools/parity_gate.sh`` pass against Picard 3.4.0, and the remaining 86
commands delegate transparently to upstream Picard.

.. code-block:: bash

   turbo-picard MarkDuplicates I=input.bam O=marked.bam M=metrics.txt

On 1000 Genomes GRCh38 WGS (AMD EPYC 8 vCPU), Turbo Picard runs
``CollectWgsMetrics`` in **21.2 s / 141 MiB** (**50.7x faster than Picard
3.5.0**, **1.48x faster and 3.5x less RAM than Riker**) and beats ``riker multi``
on both speed and RAM for 6-program ``CollectMultipleMetrics`` (**83.8 s / 1,082
MiB** vs **105.1 s / 1,215 MiB**, where ``riker multi`` differs from Picard
across 2,245 fields). On 30x GRCh38 ``MarkDuplicates``, Turbo Picard uses **97x
less RAM than Picard 3.4.0** (354 MB vs 34.4 GB) backed by TLA+ and Z3 formal
proofs. Start with one slow command, verify outputs on a representative input,
and switch only when required outputs agree.

The saved small-fixture benchmark suite also records ``32/32`` parity-checked
command runs with a ``22.88x`` floor speedup, ``84.52x`` geometric mean
speedup, and ``272.12x`` top speedup on its documented fixtures. Because JVM
startup contributes heavily on small inputs, consult :doc:`benchmarks`,
:doc:`turbo-picard-vs-riker`, and :doc:`parity` alongside whole-genome
measurements before sizing production pipelines.

Research and evidence
---------------------

`Bunsen <https://bunsen.science/>`_ publishes our
bioinformatics software investigations, reproduction material, and corrections.
Begin with :doc:`compatibility-contract` to define the outputs that matter to
your workflow, then use :doc:`real-data-evaluation` to compare them.

Start here
----------

.. grid:: 1 1 2 2
   :gutter: 2

   .. grid-item-card:: New user
      :link: quickstart
      :link-type: doc

      Install, check the executable, and run your first familiar command.

   .. grid-item-card:: Pipeline owner
      :link: real-data-evaluation
      :link-type: doc

      Compare an actual task with isolated outputs and inspectable evidence.

   .. grid-item-card:: Command coverage
      :link: commands
      :link-type: doc

      Check native support, partial support, and the boundary with upstream Picard.

   .. grid-item-card:: Compare alternatives
      :link: turbo-picard-vs-riker
      :link-type: doc

      Review real-genome timings and contracts against Riker, FastDup, and samtools.

   .. grid-item-card:: Coding agent
      :link: agentic-coders
      :link-type: doc

      Discover command scope, use structured arguments, and avoid silent delegation.

Packaging, detailed benchmarks and migration references are in the guide below.

.. toctree::
   :maxdepth: 2
   :caption: User Guide

   quickstart
   agentic-coders
   is-this-for-you
   first-command
   evaluation-playbook
   real-data-evaluation
   independent-evaluation
   picard-markduplicates-slow-memory-alternatives
   picard-markduplicates-errors
   use-cases
   picard-alternatives
   picard-vs-turbo-picard
   turbo-picard-vs-riker
   faq
   adoption
   parity
   compatibility-contract
   production-readiness
   fallback
   commands
   benchmarks
   performance
   citation
   joss-submission
   packaging
   troubleshooting

.. toctree::
   :maxdepth: 2
   :caption: Project

   development
