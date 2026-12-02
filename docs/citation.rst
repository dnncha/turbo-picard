Citation
========

If ``turbo-picard`` helps your work, cite the archived release you used and
keep the relevant parity evidence with your analysis notes. The repository
includes a ``CITATION.cff`` file and Zenodo metadata so GitHub, Zenodo, and
citation tools can produce a standard software citation.

Use the Zenodo DOI for the archived release you actually used. The latest
Zenodo archive documented here is ``v0.1.23`` at
https://doi.org/10.5281/zenodo.24734376 (concept DOI:
https://doi.org/10.5281/zenodo.20541927). Check the archive version before
citing a later GitHub or PyPI release.

The project citation is for the software. It is separate from the input-data
citations used by the real-data parity checks. ``CITATION.cff`` does not cite
the benchmark inputs for you; those inputs must stay pinned to immutable source
URLs, commits or accessions, and SHA-256 hashes so a reviewer can understand
exactly what was compared.

For a methods section, include:

* the ``turbo-picard`` version or archived release;
* the upstream Picard version used for parity checks, currently Picard 3.4.0
  for the checked-in release-candidate evidence;
* the exact commands you replaced;
* whether unsupported commands used upstream Picard fallback;
* the representative data and evidence reports used to justify the switch;
* the input source URL, accession or full Git commit, and SHA-256 for each
  benchmark or validation dataset you cite.

For checked-in public real-data evidence, see :doc:`benchmarks`. For practical
pipeline testing, see :doc:`adoption`.

The JOSS paper draft and submission timing are tracked separately in
:doc:`joss-submission`.
