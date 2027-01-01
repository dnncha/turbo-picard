use rust_htslib::bam::{self, FetchDefinition, Read};
use rust_htslib::htslib;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use turbo_picard_core::bgzf_threads::{HtsThreadRole, bgzf_threads_for};
use turbo_picard_core::hts_io;

pub(crate) const BAM_ENC_TO_ASCII: [u8; 16] = *b"=ACMGRSVTWYHKDBN";

pub(crate) const ASCII_TO_BAM_NIBBLE: [u8; 256] = {
    let mut table = [0xff_u8; 256];
    let mut i = 0_u8;
    while i < 16 {
        let ch = BAM_ENC_TO_ASCII[i as usize];
        table[ch as usize] = i;
        if ch.is_ascii_uppercase() {
            table[(ch + 32) as usize] = i;
        }
        i += 1;
    }
    table
};

const SINGLE_CONTIG_SPLIT_SPAN: usize = 4_000_000;
pub(crate) const LARGE_CONTIG_SPLIT_SPAN: usize = 8_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContigSplit {
    None,
    SingleContig,
    LargeContigs { span: usize },
}

#[inline]
pub(crate) fn parallel_workers() -> usize {
    bgzf_threads_for(HtsThreadRole::RegionWorker)
        .unwrap_or(1)
        .max(1)
}

#[inline]
pub(crate) fn bam_nibble(encoded: &[u8], index: usize) -> u8 {
    let byte = encoded[index >> 1];
    (byte >> ((1 - (index & 1)) * 4)) & 0xf
}

pub(crate) fn count_mismatches_4bit(
    encoded: &[u8],
    read_offset: usize,
    reference: &[u8],
    ref_offset: usize,
    len: usize,
) -> u64 {
    if len == 0 {
        return 0;
    }
    let mut mismatches = 0_u64;
    let mut ref_slice = &reference[ref_offset..ref_offset + len];
    let mut pos = read_offset;
    if pos & 1 == 1 {
        let nib = encoded[pos >> 1] & 0xf;
        mismatches += u64::from(nib != ASCII_TO_BAM_NIBBLE[usize::from(ref_slice[0])]);
        ref_slice = &ref_slice[1..];
        pos += 1;
    }
    let byte_start = pos >> 1;
    let pairs = ref_slice.len() / 2;
    let enc_pairs = &encoded[byte_start..byte_start + pairs];
    let (ref_chunks, ref_rem) = ref_slice.as_chunks::<2>();
    for (&byte, &[r0, r1]) in enc_pairs.iter().zip(ref_chunks) {
        mismatches += u64::from((byte >> 4) != ASCII_TO_BAM_NIBBLE[usize::from(r0)]);
        mismatches += u64::from((byte & 0xf) != ASCII_TO_BAM_NIBBLE[usize::from(r1)]);
    }
    if let Some(&last_ref) = ref_rem.first() {
        let nib = encoded[byte_start + pairs] >> 4;
        mismatches += u64::from(nib != ASCII_TO_BAM_NIBBLE[usize::from(last_ref)]);
    }
    mismatches
}

pub(crate) fn current_index_for(input: &str) -> Option<PathBuf> {
    let input_path = Path::new(input);
    let input_modified = input_path.metadata().ok()?.modified().ok()?;
    let suffixes: &[&str] = if hts_io::path_format(input) == Some(bam::Format::Cram) {
        &["crai"]
    } else {
        &["bai", "csi"]
    };
    suffixes
        .iter()
        .flat_map(|suffix| {
            [
                PathBuf::from(format!("{input}.{suffix}")),
                input_path.with_extension(suffix),
            ]
        })
        .find(|candidate| {
            candidate
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|index_modified| index_modified >= input_modified)
        })
}

pub(crate) fn open_indexed_optional_ref(
    input: &str,
    index: &Path,
    reference: Option<&str>,
) -> Result<bam::IndexedReader, hts_io::HtsIoError> {
    let reference = hts_io::resolve_reference_sequence(input, reference)?;
    let mut reader = bam::IndexedReader::from_path_and_index(Path::new(input), index)?;
    if let Some(reference) = reference.as_deref() {
        reader.set_reference(reference)?;
    }
    if hts_io::path_format(input) == Some(bam::Format::Cram) {
        reader.set_cram_options(htslib::hts_fmt_option_CRAM_OPT_DECODE_MD, 0)?;
    }
    Ok(reader)
}

#[derive(Clone, Copy)]
pub(crate) enum FetchJob {
    Region {
        tid: u32,
        start: i64,
        end: i64,
        split_bounds: bool,
    },
    Unmapped,
}

fn build_jobs(header: &bam::HeaderView, workers: usize, split: ContigSplit) -> Vec<FetchJob> {
    let count = header.target_count();
    let mut jobs = Vec::with_capacity(usize::try_from(count).unwrap_or(0) + 1);
    for tid in 0..count {
        let len = header
            .target_len(tid)
            .and_then(|value| i64::try_from(value).ok())
            .unwrap_or(i64::MAX);
        let chunk_span = match split {
            ContigSplit::None => None,
            ContigSplit::SingleContig => (count == 1
                && len > i64::try_from(SINGLE_CONTIG_SPLIT_SPAN).unwrap_or(i64::MAX))
            .then(|| {
                i64::try_from(SINGLE_CONTIG_SPLIT_SPAN / workers.clamp(1, 4))
                    .unwrap_or(1_000_000)
                    .max(250_000)
            }),
            ContigSplit::LargeContigs { span } => {
                let max_span = if count == 1 && span > SINGLE_CONTIG_SPLIT_SPAN {
                    (SINGLE_CONTIG_SPLIT_SPAN / workers.clamp(1, 4)).max(250_000)
                } else {
                    span
                };
                (max_span > 0 && len > i64::try_from(max_span).unwrap_or(i64::MAX))
                    .then(|| i64::try_from(max_span).unwrap_or(i64::MAX))
            }
        };
        if let Some(span) = chunk_span {
            let mut start = 0_i64;
            while start < len {
                let end = start.saturating_add(span).min(len);
                jobs.push(FetchJob::Region {
                    tid,
                    start,
                    end,
                    split_bounds: true,
                });
                start = end;
            }
        } else if len > 0 {
            jobs.push(FetchJob::Region {
                tid,
                start: 0,
                end: len,
                split_bounds: false,
            });
        }
    }
    jobs.push(FetchJob::Unmapped);
    jobs
}

pub(crate) fn collect_indexed_parallel<S, MakeState, Observe, Merge>(
    input: &str,
    reference: Option<&str>,
    workers: usize,
    split_single_contig: bool,
    make_state: MakeState,
    observe: Observe,
    merge: Merge,
) -> Result<Option<(S, bam::HeaderView)>, String>
where
    S: Send,
    MakeState: Fn() -> Result<S, String> + Sync,
    Observe: Fn(&mut S, &bam::Record) -> Result<(), String> + Sync,
    Merge: FnMut(&mut S, S),
{
    let split = if split_single_contig {
        ContigSplit::SingleContig
    } else {
        ContigSplit::None
    };
    collect_indexed_parallel_with_hooks(
        input,
        reference,
        workers,
        split,
        make_state,
        |_, _| Ok(()),
        |state, record, in_bounds| {
            if in_bounds {
                observe(state, record)?;
            }
            Ok(())
        },
        |_, _| Ok(()),
        merge,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "threaded region loop takes lifecycle callbacks without extra heap boxing"
)]
pub(crate) fn collect_indexed_parallel_with_hooks<
    S,
    MakeState,
    OnJobStart,
    Observe,
    OnJobEnd,
    Merge,
>(
    input: &str,
    reference: Option<&str>,
    workers: usize,
    split: ContigSplit,
    make_state: MakeState,
    on_job_start: OnJobStart,
    observe: Observe,
    on_job_end: OnJobEnd,
    mut merge: Merge,
) -> Result<Option<(S, bam::HeaderView)>, String>
where
    S: Send,
    MakeState: Fn() -> Result<S, String> + Sync,
    OnJobStart: Fn(&mut S, FetchJob) -> Result<(), String> + Sync,
    Observe: Fn(&mut S, &bam::Record, bool) -> Result<(), String> + Sync,
    OnJobEnd: Fn(&mut S, FetchJob) -> Result<(), String> + Sync,
    Merge: FnMut(&mut S, S),
{
    if workers < 2 {
        return Ok(None);
    }
    let Some(index) = current_index_for(input) else {
        return Ok(None);
    };
    let Ok(probe) = open_indexed_optional_ref(input, &index, reference) else {
        return Ok(None);
    };
    let header = probe.header().clone();
    drop(probe);

    let jobs = build_jobs(&header, workers, split);
    if jobs.len() <= 1 {
        return Ok(None);
    }
    let next_job = AtomicUsize::new(0);
    let active_workers = workers.min(jobs.len());

    let worker_results = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(active_workers);
        for _ in 0..active_workers {
            let index = index.as_path();
            let jobs = jobs.as_slice();
            let next_job = &next_job;
            let make_state = &make_state;
            let on_job_start = &on_job_start;
            let observe = &observe;
            let on_job_end = &on_job_end;
            handles.push(scope.spawn(move || -> Result<S, String> {
                let mut reader = open_indexed_optional_ref(input, index, reference)
                    .map_err(|error| error.to_string())?;
                let mut state = make_state()?;
                let mut record = bam::Record::new();
                loop {
                    let idx = next_job.fetch_add(1, Ordering::Relaxed);
                    let Some(&job) = jobs.get(idx) else {
                        break;
                    };
                    on_job_start(&mut state, job)?;
                    match job {
                        FetchJob::Region {
                            tid,
                            start,
                            end,
                            split_bounds,
                        } => {
                            reader
                                .fetch((tid, start, end))
                                .map_err(|error| error.to_string())?;
                            while let Some(result) = reader.read(&mut record) {
                                result.map_err(|error| error.to_string())?;
                                let in_bounds = !split_bounds || {
                                    let pos = record.pos();
                                    pos >= start && pos < end
                                };
                                observe(&mut state, &record, in_bounds)?;
                            }
                        }
                        FetchJob::Unmapped => {
                            reader
                                .fetch(FetchDefinition::Unmapped)
                                .map_err(|error| error.to_string())?;
                            while let Some(result) = reader.read(&mut record) {
                                result.map_err(|error| error.to_string())?;
                                observe(&mut state, &record, true)?;
                            }
                        }
                    }
                    on_job_end(&mut state, job)?;
                }
                Ok(state)
            }));
        }
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err("indexed BAM worker panicked".to_string()))
            })
            .collect::<Result<Vec<_>, String>>()
    })?;

    let mut iter = worker_results.into_iter();
    let Some(mut combined) = iter.next() else {
        return Ok(None);
    };
    for part in iter {
        merge(&mut combined, part);
    }
    Ok(Some((combined, header)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_htslib::bam::record::{Cigar, CigarString};

    #[test]
    fn collect_indexed_parallel_visits_same_records_as_sequential_reader() {
        let dir = tempfile::tempdir().expect("tempdir exists");
        let bam_path = dir.path().join("multi.bam");
        let mut header = bam::Header::new();
        for name in ["chr1", "chr2"] {
            let mut sq = bam::header::HeaderRecord::new(b"SQ");
            sq.push_tag(b"SN", name);
            sq.push_tag(b"LN", 1000);
            header.push_record(&sq);
        }
        {
            let mut writer = bam::Writer::from_path(&bam_path, &header, bam::Format::Bam)
                .expect("writer creates");
            for (tid, pos, name, unmapped) in [
                (0, 10, b"r1".as_slice(), false),
                (0, 10, b"r1_unm_placed".as_slice(), true),
                (0, 500, b"r2".as_slice(), false),
                (1, 200, b"r3".as_slice(), false),
                (-1, -1, b"unplaced".as_slice(), true),
            ] {
                let mut rec = bam::Record::new();
                if tid >= 0 && !unmapped {
                    rec.set(
                        name,
                        Some(&CigarString(vec![Cigar::Match(10)])),
                        b"ACGTACGTAC",
                        &[30; 10],
                    );
                    rec.set_flags(0);
                } else {
                    rec.set(name, None, b"ACGTACGTAC", &[30; 10]);
                    rec.set_flags(0x4);
                }
                rec.set_tid(tid);
                rec.set_pos(pos);
                rec.set_mapq(if unmapped { 0 } else { 60 });
                writer.write(&rec).expect("record writes");
            }
        }
        bam::index::build(&bam_path, None, bam::index::Type::Bai, 1).expect("index builds");
        let input = bam_path.to_string_lossy().to_string();

        let mut seq_names = Vec::new();
        let mut reader = bam::Reader::from_path(&input).expect("reader opens");
        for rec in reader.records() {
            let rec = rec.expect("record reads");
            seq_names.push(String::from_utf8_lossy(rec.qname()).to_string());
        }
        seq_names.sort();

        let (mut par_names, _) = collect_indexed_parallel(
            &input,
            None,
            4,
            true,
            || Ok(Vec::<String>::new()),
            |names, rec| {
                names.push(String::from_utf8_lossy(rec.qname()).to_string());
                Ok(())
            },
            Extend::extend,
        )
        .expect("parallel runs")
        .expect("parallel used");
        par_names.sort();

        assert_eq!(par_names, seq_names);
    }

    #[test]
    fn collect_indexed_parallel_with_hooks_splits_large_contigs_and_marks_boundary_reads_once() {
        let dir = tempfile::tempdir().expect("tempdir exists");
        let bam_path = dir.path().join("split.bam");
        let mut header = bam::Header::new();
        for name in ["chr1", "chr2"] {
            let mut sq = bam::header::HeaderRecord::new(b"SQ");
            sq.push_tag(b"SN", name);
            sq.push_tag(b"LN", 400);
            header.push_record(&sq);
        }
        {
            let mut writer = bam::Writer::from_path(&bam_path, &header, bam::Format::Bam)
                .expect("writer creates");
            for (tid, pos, name, unmapped) in [
                (0, 80, b"cross_100".as_slice(), false),
                (0, 99, b"edge_99".as_slice(), false),
                (0, 100, b"exact_100".as_slice(), false),
                (0, 185, b"cross_200".as_slice(), false),
                (0, 250, b"mid_250".as_slice(), false),
                (1, 90, b"chr2_cross".as_slice(), false),
                (-1, -1, b"unplaced".as_slice(), true),
            ] {
                let mut rec = bam::Record::new();
                if tid >= 0 && !unmapped {
                    rec.set(
                        name,
                        Some(&CigarString(vec![Cigar::Match(30)])),
                        &[b'A'; 30],
                        &[30; 30],
                    );
                    rec.set_flags(0);
                } else {
                    rec.set(name, None, &[b'A'; 30], &[30; 30]);
                    rec.set_flags(0x4);
                }
                rec.set_tid(tid);
                rec.set_pos(pos);
                rec.set_mapq(if unmapped { 0 } else { 60 });
                writer.write(&rec).expect("record writes");
            }
        }
        bam::index::build(&bam_path, None, bam::index::Type::Bai, 1).expect("index builds");
        let input = bam_path.to_string_lossy().to_string();

        let (mut outcome, _) = collect_indexed_parallel_with_hooks(
            &input,
            None,
            4,
            ContigSplit::LargeContigs { span: 100 },
            || Ok((Vec::<String>::new(), 0usize, 0usize, 0usize)),
            |state, _job| {
                state.1 += 1;
                Ok(())
            },
            |state, rec, in_bounds| {
                state.3 += 1;
                if in_bounds {
                    state
                        .0
                        .push(String::from_utf8_lossy(rec.qname()).to_string());
                }
                Ok(())
            },
            |state, _job| {
                state.2 += 1;
                Ok(())
            },
            |acc, part| {
                acc.0.extend(part.0);
                acc.1 += part.1;
                acc.2 += part.2;
                acc.3 += part.3;
            },
        )
        .expect("parallel runs")
        .expect("parallel used");

        outcome.0.sort();
        assert_eq!(
            outcome.0,
            vec![
                "chr2_cross",
                "cross_100",
                "cross_200",
                "edge_99",
                "exact_100",
                "mid_250",
                "unplaced",
            ]
        );
        // 4 chunks for chr1 + 4 chunks for chr2 + 1 Unmapped = 9 jobs
        assert_eq!(outcome.1, 9);
        assert_eq!(outcome.2, 9);
        // Boundary-spanning reads appear in >1 fetch, so total fetched > in_bounds count (7)
        assert!(outcome.3 > 7);
    }
}
