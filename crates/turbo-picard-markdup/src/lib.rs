#![forbid(unsafe_code)]

mod bounded_plan;
#[cfg(test)]
mod bounded_plan_tests;
mod codec;
mod error;
mod external_mates;
mod fragment_taint;
mod input_headers;
mod program_groups;

use codec::{
    BorrowedExternalPlanRecord, COMPACT_PAIR_HEADER_LEN, CompactPairHeader,
    EXTERNAL_DECISION_DUPLICATE, EXTERNAL_DECISION_OPTICAL, EXTERNAL_DECISION_PAYLOAD_BYTES,
    EXTERNAL_DECISION_SET_MEMBERS, ExternalBarcodeValues, ExternalDecision, ExternalPlanRecord,
    append_external_plan_parts, append_external_plan_record, decode_borrowed_external_pair,
    decode_borrowed_external_plan_record, decode_compact_pair_header,
    decode_compact_pair_key_coords, decode_external_barcode_values_from,
    decode_external_decision_payload, decode_external_plan_record,
    encode_external_decision_payload, external_barcode_values, external_fragment_key_into,
};
#[cfg(test)]
use codec::{encode_external_pair, encode_external_plan_record, external_fragment_key};
pub use error::{ExternalPlanError, MarkDuplicatesError};
use fragment_taint::FragmentTaint;
use program_groups::{ProgramGroups, ProgramGroupsSeen};
use regex::Regex;
use rust_htslib::bam::header::HeaderRecord;
use rust_htslib::bam::record::Aux;
use rust_htslib::bam::{self, Read, index};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read as IoRead, Write};
use std::num::NonZeroU32;
use std::path::Path;
use tempfile::{Builder as TempDirBuilder, TempDir, tempdir};
use turbo_picard_core::bgzf_threads::{HtsThreadRole, bgzf_threads_for};
use turbo_picard_core::external_sort::{ExternalSortConfig, ExternalSorter, SortItem};
use turbo_picard_core::hts_io;
use turbo_picard_core::markdup_config::MarkDuplicatesConfig;
#[cfg(test)]
use turbo_picard_core::sort_error::SortError;

const DUPLICATE_FLAG: u16 = 0x400;
const UNMAPPED_FLAG: u16 = 0x4;
const UNCOMPUTED_QUALITY_SCORE: u64 = u64::MAX;
const UNPARSED_READ_LOCATION: (i64, i64, i64) = (-1, -1, -1);
const COMPACT_MARKDUP_MAX_RECORDS: usize = 100_000;
const SMALL_SINGLE_BAM_FAST_BYTES: u64 = 128 * 1024;
type LibraryId = u32;
type BarcodeId = NonZeroU32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkDuplicatesSummary {
    pub library: String,
    pub unpaired_reads_examined: u64,
    pub read_pairs_examined: u64,
    paired_records_examined: u64,
    pub secondary_or_supplementary_records: u64,
    pub unpaired_duplicate_records: u64,
    pub duplicate_pair_records: u64,
    pub read_pair_optical_duplicates: u64,
    pub unmapped_records: u64,
    duplicate_set_histogram: BTreeMap<u64, DuplicateSetCounts>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DuplicateSetCounts {
    all: u64,
    optical: u64,
    non_optical: u64,
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct BamDuplicateKey {
    library_id: LibraryId,
    reference_id: i32,
    position: i64,
    mate_reference_id: i32,
    mate_position: i64,
    template_length: i64,
    reverse_strand: bool,
    barcode: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ReadEndMetadata {
    unclipped_position: i64,
    quality_score: u64,
    library_id: LibraryId,
    barcode_id: Option<BarcodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ReadEndDuplicateKey {
    position: i64,
    mate_position: i64,
    library_id: LibraryId,
    reference_id: i32,
    mate_reference_id: i32,
    barcode_id: Option<BarcodeId>,
    orientation: u8,
    reverse_strand: bool,
}

#[derive(Debug, Default)]
struct BarcodeRegistry {
    by_value: HashMap<ExternalBarcodeValues, BarcodeId>,
    values: Vec<ExternalBarcodeValues>,
}

impl BarcodeRegistry {
    fn intern_values(
        &mut self,
        barcode: ExternalBarcodeValues,
    ) -> Result<Option<BarcodeId>, MarkDuplicatesError> {
        if barcode.is_empty() {
            return Ok(None);
        }
        if let Some(id) = self.by_value.get(&barcode) {
            return Ok(Some(*id));
        }
        let id = u32::try_from(self.values.len())
            .ok()
            .and_then(|value| value.checked_add(1))
            .and_then(BarcodeId::new)
            .ok_or(MarkDuplicatesError::TooManyBarcodes)?;
        self.values.push(barcode.clone());
        self.by_value.insert(barcode, id);
        Ok(Some(id))
    }

    fn get(&self, id: BarcodeId) -> Option<&ExternalBarcodeValues> {
        self.values.get(id.get().saturating_sub(1) as usize)
    }

    #[cfg(test)]
    fn intern(
        &mut self,
        barcode: Option<Vec<u8>>,
    ) -> Result<Option<BarcodeId>, MarkDuplicatesError> {
        self.intern_values(ExternalBarcodeValues {
            primary: barcode,
            read_one: None,
            read_two: None,
        })
    }

    fn merge_pair(
        &mut self,
        first_id: Option<BarcodeId>,
        first_flags: u16,
        second_id: Option<BarcodeId>,
        second_flags: u16,
    ) -> Result<Option<BarcodeId>, MarkDuplicatesError> {
        if first_id.is_none() && second_id.is_none() {
            return Ok(None);
        }
        let empty = ExternalBarcodeValues::empty();
        let first = first_id.and_then(|id| self.get(id)).unwrap_or(&empty);
        let second = second_id.and_then(|id| self.get(id)).unwrap_or(&empty);
        let primary = if first_flags & FIRST_IN_PAIR_FLAG != 0 {
            first.primary.clone().or_else(|| second.primary.clone())
        } else if second_flags & FIRST_IN_PAIR_FLAG != 0 {
            second.primary.clone().or_else(|| first.primary.clone())
        } else {
            first.primary.clone().or_else(|| second.primary.clone())
        };
        let merged = ExternalBarcodeValues {
            primary,
            read_one: first.read_one.clone().or_else(|| second.read_one.clone()),
            read_two: first.read_two.clone().or_else(|| second.read_two.clone()),
        };
        self.intern_values(merged)
    }
}

pub fn run(config: &MarkDuplicatesConfig) -> Result<MarkDuplicatesSummary, MarkDuplicatesError> {
    if config.inputs.is_empty() {
        return Err(MarkDuplicatesError::MissingInput);
    }
    for input in &config.inputs {
        if hts_io::path_format(input).is_none() {
            return Err(MarkDuplicatesError::UnsupportedInputFormat(input.clone()));
        }
        if hts_io::is_sam_text_input(input) {
            validate_sam_input(input)?;
        }
    }
    let prepared = input_headers::prepare(config)?;
    let mut normalized = config.clone();
    normalized.inputs.clone_from(&prepared.paths);
    normalized.input = normalized.inputs[0].clone();
    run_hts_container(&normalized)
}

fn validate_sam_input(input: &str) -> Result<(), MarkDuplicatesError> {
    for (index, line) in BufReader::new(File::open(input)?).lines().enumerate() {
        let line = line?;
        if line.starts_with('@') || line.trim().is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split('\t').map(str::to_string).collect();
        let line_number = index + 1;
        if fields.len() < 11 {
            return Err(MarkDuplicatesError::MalformedSam {
                line_number,
                reason: "expected at least 11 tab-delimited fields".into(),
            });
        }
        let flag = fields[1]
            .parse::<u16>()
            .map_err(|_| MarkDuplicatesError::MalformedSam {
                line_number,
                reason: "invalid FLAG value".into(),
            })?;
        validate_sam_fields(&fields, flag, line_number)?;
    }
    Ok(())
}

fn markdup_reference(config: &MarkDuplicatesConfig) -> Option<&str> {
    config.reference_sequence.as_deref()
}

fn open_markdup_reader(
    config: &MarkDuplicatesConfig,
    path: &str,
) -> Result<bam::Reader, MarkDuplicatesError> {
    Ok(hts_io::open_reader(path, markdup_reference(config))?)
}

fn open_markdup_reader_pipelined(
    config: &MarkDuplicatesConfig,
    path: &str,
) -> Result<bam::Reader, MarkDuplicatesError> {
    Ok(hts_io::open_reader_pipelined(
        path,
        markdup_reference(config),
    )?)
}

fn open_markdup_writer(
    config: &MarkDuplicatesConfig,
    output: &str,
    header: &bam::Header,
) -> Result<bam::Writer, MarkDuplicatesError> {
    let format = hts_io::writer_format_for_output(output)?;
    let compression_level = config
        .compression_level
        .or_else(|| (format == bam::Format::Bam).then_some(2));
    Ok(hts_io::open_writer(
        output,
        header,
        format,
        markdup_reference(config),
        compression_level,
    )?)
}

fn append_config_comments(header: &mut bam::Header, config: &MarkDuplicatesConfig) {
    for comment in &config.comments {
        header.push_comment(comment.as_bytes());
    }
}

#[derive(Debug, Default)]
pub(crate) struct ReadGroupRegistry {
    by_bytes: HashMap<Vec<u8>, u32>,
    values: Vec<Vec<u8>>,
}

impl ReadGroupRegistry {
    fn intern(&mut self, bytes: &[u8]) -> u32 {
        if let Some(&id) = self.by_bytes.get(bytes) {
            return id;
        }
        let id = u32::try_from(self.values.len() + 1).unwrap_or(u32::MAX);
        self.values.push(bytes.to_vec());
        self.by_bytes.insert(bytes.to_vec(), id);
        id
    }

    pub(crate) fn lookup(&self, bytes: &[u8]) -> Option<u32> {
        self.by_bytes.get(bytes).copied()
    }

    pub(crate) fn get(&self, id: u32) -> Option<&[u8]> {
        id.checked_sub(1)
            .and_then(|index| self.values.get(index as usize))
            .map(Vec::as_slice)
    }
}

fn run_hts_container(
    config: &MarkDuplicatesConfig,
) -> Result<MarkDuplicatesSummary, MarkDuplicatesError> {
    if let Some(summary) = try_run_small_single_bam_compact_plan(config)? {
        return Ok(summary);
    }
    if let Some(summary) = try_run_external_plan(config)? {
        return Ok(summary);
    }
    let budget_bytes = in_memory_plan_budget_bytes();
    if projected_in_memory_bytes(config) > budget_bytes {
        return Err(MarkDuplicatesError::InMemoryPlanTooLarge { budget_bytes });
    }
    if let Some(summary) = try_run_single_bam_compact_plan(config)? {
        return Ok(summary);
    }

    let first_input = &config.inputs[0];
    let mut reader = open_markdup_reader(config, first_input)?;
    let mut library_registry = LibraryRegistry::new();
    let first_library_lookup = library_lookup(reader.header(), &mut library_registry)?;
    let library = library_registry
        .summary(first_library_lookup.first_library_id)
        .library
        .clone();
    let mut header = bam::Header::from_template(reader.header());
    let mut known_read_groups = read_group_ids(reader.header());
    for input in config.inputs.iter().skip(1) {
        let reader = open_markdup_reader(config, input)?;
        append_missing_read_groups(&mut header, reader.header(), &mut known_read_groups);
    }
    let mut records = Vec::new();
    let mut read_ends = Vec::new();
    let mut eligible_indices = Vec::new();
    let mut barcode_registry = BarcodeRegistry::default();
    let mut program_groups_seen = ProgramGroupsSeen::default();
    let mut summary = MarkDuplicatesSummary {
        library,
        unpaired_reads_examined: 0,
        read_pairs_examined: 0,
        paired_records_examined: 0,
        secondary_or_supplementary_records: 0,
        unpaired_duplicate_records: 0,
        duplicate_pair_records: 0,
        read_pair_optical_duplicates: 0,
        unmapped_records: 0,
        duplicate_set_histogram: BTreeMap::new(),
    };

    {
        let mut read_state = BamRecordReadState {
            records: &mut records,
            read_ends: &mut read_ends,
            eligible_indices: &mut eligible_indices,
            barcode_registry: &mut barcode_registry,
            config,
            summary: &mut summary,
            compact_plan: false,
            program_groups_seen: &mut program_groups_seen,
            memory_budget: in_memory_plan_budget_bytes(),
        };
        read_state.read(&mut reader, &first_library_lookup, &mut library_registry)?;
        for input in config.inputs.iter().skip(1) {
            let mut reader = open_markdup_reader(config, input)?;
            let input_library_lookup = library_lookup(reader.header(), &mut library_registry)?;
            read_state.read(&mut reader, &input_library_lookup, &mut library_registry)?;
        }
    }

    let optical_duplicate_records = mark_duplicate_plan(
        &mut records,
        &mut read_ends,
        &eligible_indices,
        &mut barcode_registry,
        &mut summary,
        &mut library_registry,
        config,
    )?;
    let program_groups = chain_program_groups(&mut header, &program_groups_seen, config);
    append_config_comments(&mut header, config);
    let mut writer = open_markdup_writer(config, &config.output, &header)?;

    {
        if config.inputs.len() > 1 {
            let mut marked_records = records
                .into_iter()
                .zip(optical_duplicate_records)
                .collect::<Vec<_>>();
            marked_records.sort_by(|(left, _), (right, _)| compare_bam_output_order(left, right));
            write_bam_records(marked_records, config, &program_groups, &mut writer)?;
        } else {
            write_bam_records(
                records.into_iter().zip(optical_duplicate_records),
                config,
                &program_groups,
                &mut writer,
            )?;
        }
    }
    drop(writer);

    finish_markdup_output(config, &library_registry)?;
    Ok(summary)
}

const EXTERNAL_MARKDUP_MAX_RECORDS_IN_RAM: usize = 4_000_000;
const EXTERNAL_MARKDUP_MAX_BYTES_IN_RAM: usize = 512 * 1024 * 1024;
const DEFAULT_MAX_OPTICAL_DUPLICATE_SET_SIZE: usize = 300_000;

struct ExternalDuplicateProcessingConfig<'a> {
    config: &'a MarkDuplicatesConfig,
    read_name_parser: &'a ReadNameLocationParser,
    track_duplicate_set_histogram: bool,
}

enum AuxTagBytes<'a> {
    Slice(&'a [u8]),
    Byte([u8; 1]),
}

impl AuxTagBytes<'_> {
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Slice(bytes) => bytes,
            Self::Byte(byte) => byte.as_slice(),
        }
    }
}

fn aux_string_or_char<'a>(value: &Aux<'a>) -> Option<AuxTagBytes<'a>> {
    match *value {
        Aux::String(text) => Some(AuxTagBytes::Slice(text.as_bytes())),
        Aux::Char(byte) => Some(AuxTagBytes::Byte([byte])),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Pass1BarcodeTags<'a> {
    primary: Option<&'a [u8]>,
    read_one: Option<&'a [u8]>,
    read_two: Option<&'a [u8]>,
}

impl<'a> Pass1BarcodeTags<'a> {
    fn from_config(config: &'a MarkDuplicatesConfig) -> Self {
        Self {
            primary: config.barcode_tag.as_deref().map(str::as_bytes),
            read_one: config.read_one_barcode_tag.as_deref().map(str::as_bytes),
            read_two: config.read_two_barcode_tag.as_deref().map(str::as_bytes),
        }
    }

    const fn any_enabled(self) -> bool {
        self.primary.is_some() || self.read_one.is_some() || self.read_two.is_some()
    }
}

struct Pass1Aux<'a> {
    read_group: Option<AuxTagBytes<'a>>,
    program_group: Option<AuxTagBytes<'a>>,
    saw_dt: bool,
    barcode_primary: Option<AuxTagBytes<'a>>,
    barcode_read_one: Option<AuxTagBytes<'a>>,
    barcode_read_two: Option<AuxTagBytes<'a>>,
}

impl Pass1Aux<'_> {
    fn barcode_values(&self) -> ExternalBarcodeValues {
        ExternalBarcodeValues {
            primary: self
                .barcode_primary
                .as_ref()
                .map(|value| value.as_slice().to_vec()),
            read_one: self
                .barcode_read_one
                .as_ref()
                .map(|value| value.as_slice().to_vec()),
            read_two: self
                .barcode_read_two
                .as_ref()
                .map(|value| value.as_slice().to_vec()),
        }
    }
}

fn scan_pass1_aux<'a>(
    record: &'a bam::Record,
    track_pg: bool,
    check_dt: bool,
    barcodes: Option<Pass1BarcodeTags<'_>>,
) -> Pass1Aux<'a> {
    let mut scanned = Pass1Aux {
        read_group: None,
        program_group: None,
        saw_dt: false,
        barcode_primary: None,
        barcode_read_one: None,
        barcode_read_two: None,
    };
    let (primary_tag, read_one_tag, read_two_tag) = barcodes.map_or((None, None, None), |tags| {
        let flags = record.flags();
        let paired = flags & PAIRED_FLAG != 0;
        let first_in_pair = flags & FIRST_IN_PAIR_FLAG != 0;
        (
            tags.primary,
            (!paired || first_in_pair)
                .then_some(tags.read_one)
                .flatten(),
            (paired && !first_in_pair)
                .then_some(tags.read_two)
                .flatten(),
        )
    });
    let want_barcodes = primary_tag.is_some() || read_one_tag.is_some() || read_two_tag.is_some();

    let mut saw_rg = false;
    let mut saw_pg = !track_pg;
    let mut saw_primary = primary_tag.is_none();
    let mut saw_read_one = read_one_tag.is_none();
    let mut saw_read_two = read_two_tag.is_none();
    for entry in record.aux_iter() {
        let Ok((tag, value)) = entry else {
            continue;
        };
        if !saw_rg && tag == b"RG" {
            saw_rg = true;
            scanned.read_group = aux_string_or_char(&value);
        }
        if !saw_pg && tag == b"PG" {
            saw_pg = true;
            scanned.program_group = aux_string_or_char(&value);
        }
        if check_dt && !scanned.saw_dt && tag == b"DT" {
            scanned.saw_dt = true;
        }
        if want_barcodes {
            if !saw_primary && primary_tag == Some(tag) {
                saw_primary = true;
                scanned.barcode_primary = aux_string_or_char(&value);
            }
            if !saw_read_one && read_one_tag == Some(tag) {
                saw_read_one = true;
                scanned.barcode_read_one = aux_string_or_char(&value);
            }
            if !saw_read_two && read_two_tag == Some(tag) {
                saw_read_two = true;
                scanned.barcode_read_two = aux_string_or_char(&value);
            }
        }
        if saw_rg
            && saw_pg
            && (!check_dt || scanned.saw_dt)
            && saw_primary
            && saw_read_one
            && saw_read_two
        {
            break;
        }
    }
    scanned
}

fn external_plan_record_with_aux(
    ordinal: u64,
    record: &bam::Record,
    library_id: LibraryId,
    read_group: Option<&[u8]>,
    barcode: ExternalBarcodeValues,
) -> ExternalPlanRecord {
    let template_key = bounded_plan::template_key(read_group, record.qname());
    ExternalPlanRecord {
        ordinal,
        library_id,
        read_group: read_group.map(<[u8]>::to_vec),
        template_key,
        flags: record.flags(),
        reference_id: record.tid(),
        position: record.pos(),
        mate_reference_id: record.mtid(),
        mate_position: record.mpos(),
        template_length: record.insert_size(),
        unclipped_position: unclipped_record_position(record),
        quality_score: quality_score(record),
        qname: record.qname().to_vec(),
        barcode,
    }
}

#[cfg(test)]
fn external_plan_record(
    ordinal: u64,
    record: &bam::Record,
    library_id: LibraryId,
    config: &MarkDuplicatesConfig,
) -> ExternalPlanRecord {
    let read_group = record_read_group(record);
    external_plan_record_with_aux(
        ordinal,
        record,
        library_id,
        read_group.as_deref(),
        external_barcode_values(record, config),
    )
}

#[cfg(test)]
fn external_sorter(tmp_dir: &Path, prefix: &str) -> Result<ExternalSorter, MarkDuplicatesError> {
    external_sorter_with_bytes(tmp_dir, prefix, EXTERNAL_MARKDUP_MAX_BYTES_IN_RAM)
}

#[cfg(test)]
fn external_sorter_with_bytes(
    tmp_dir: &Path,
    prefix: &str,
    max_bytes: usize,
) -> Result<ExternalSorter, MarkDuplicatesError> {
    external_sorter_with_options(tmp_dir, prefix, max_bytes, true, None)
}

fn external_unordered_sorter(
    tmp_dir: &Path,
    prefix: &str,
) -> Result<ExternalSorter, MarkDuplicatesError> {
    external_unordered_sorter_with_bytes(tmp_dir, prefix, EXTERNAL_MARKDUP_MAX_BYTES_IN_RAM)
}

fn external_unordered_sorter_with_bytes(
    tmp_dir: &Path,
    prefix: &str,
    max_bytes: usize,
) -> Result<ExternalSorter, MarkDuplicatesError> {
    external_sorter_with_options(tmp_dir, prefix, max_bytes, false, None)
}

fn external_sorter_with_options(
    tmp_dir: &Path,
    prefix: &str,
    max_bytes: usize,
    stable_order: bool,
    max_records_override: Option<u32>,
) -> Result<ExternalSorter, MarkDuplicatesError> {
    let mut sort_config = ExternalSortConfig::new(tmp_dir);
    sort_config.max_records_in_ram = max_records_override
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| *value > 0)
        .unwrap_or(EXTERNAL_MARKDUP_MAX_RECORDS_IN_RAM);
    sort_config.max_bytes_in_ram = max_bytes;
    sort_config.merge_fan_in = 256;
    sort_config.threads = bgzf_threads_for(HtsThreadRole::Reader).unwrap_or(1);
    sort_config.prefix = prefix.to_string();
    sort_config.compress_runs = true;
    sort_config.stable_order = stable_order;
    Ok(ExternalSorter::new(sort_config)?)
}

fn external_plan_tempdir(config: &MarkDuplicatesConfig) -> Result<TempDir, MarkDuplicatesError> {
    let Some(tmp_dir) = config.tmp_dir.as_deref() else {
        return Ok(tempdir()?);
    };
    let tmp_dir = Path::new(tmp_dir);
    fs::create_dir_all(tmp_dir)?;
    TempDirBuilder::new()
        .prefix("turbo-picard-markdup-")
        .tempdir_in(tmp_dir)
        .map_err(MarkDuplicatesError::Io)
}

fn supports_external_markdup_plan(config: &MarkDuplicatesConfig) -> bool {
    if config.inputs.is_empty() {
        return false;
    }
    let has_explicit_reference = config
        .reference_sequence
        .as_deref()
        .is_some_and(|reference| !reference.trim().is_empty());
    config.inputs.iter().all(|input| {
        let input_path = Path::new(input);
        let is_bam = input_path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("bam"));
        let is_reference_backed_cram = input_path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("cram"))
            && has_explicit_reference;
        is_bam || hts_io::is_sam_text_input(input) || is_reference_backed_cram
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputOrderMode {
    Coordinate,
    QueryGrouped {
        rewrite_header_to_unknown_query: bool,
    },
}

fn parse_header_order(header: &bam::HeaderView) -> (Option<String>, Option<String>) {
    let raw = String::from_utf8_lossy(header.as_bytes());
    let Some(hd_line) = raw.lines().find(|line| line.starts_with("@HD\t")) else {
        return (None, None);
    };
    let mut sort_order = None;
    let mut group_order = None;
    for field in hd_line.split('\t').skip(1) {
        if let Some(value) = field.strip_prefix("SO:") {
            sort_order = Some(value.to_string());
        } else if let Some(value) = field.strip_prefix("GO:") {
            group_order = Some(value.to_string());
        }
    }
    (sort_order, group_order)
}

fn detect_input_order_mode(
    header: &bam::HeaderView,
    config: &MarkDuplicatesConfig,
) -> InputOrderMode {
    if config.assume_sort_order.as_deref() == Some("queryname") {
        return InputOrderMode::QueryGrouped {
            rewrite_header_to_unknown_query: true,
        };
    }
    if config.assume_sort_order.as_deref() == Some("coordinate") || config.assume_sorted {
        return InputOrderMode::Coordinate;
    }
    let (sort_order, group_order) = parse_header_order(header);
    if sort_order.as_deref() == Some("queryname") || group_order.as_deref() == Some("query") {
        InputOrderMode::QueryGrouped {
            rewrite_header_to_unknown_query: false,
        }
    } else {
        InputOrderMode::Coordinate
    }
}

fn rewrite_header_to_unknown_query_group(header_view: &bam::HeaderView) -> bam::Header {
    let raw = String::from_utf8_lossy(header_view.as_bytes());
    let mut out = String::with_capacity(raw.len() + 32);
    let mut saw_hd = false;
    for line in raw.lines() {
        if !saw_hd && line.starts_with("@HD\t") {
            saw_hd = true;
            out.push_str("@HD");
            let mut wrote_so = false;
            let mut wrote_go = false;
            for field in line.split('\t').skip(1) {
                if field.starts_with("SO:") {
                    out.push_str("\tSO:unknown");
                    wrote_so = true;
                } else if field.starts_with("GO:") {
                    out.push_str("\tGO:query");
                    wrote_go = true;
                } else {
                    out.push('\t');
                    out.push_str(field);
                }
            }
            if !wrote_so {
                out.push_str("\tSO:unknown");
            }
            if !wrote_go {
                out.push_str("\tGO:query");
            }
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !saw_hd {
        let prefixed = format!("@HD\tVN:1.6\tSO:unknown\tGO:query\n{out}");
        return bam::Header::from_template(&bam::HeaderView::from_bytes(prefixed.as_bytes()));
    }
    bam::Header::from_template(&bam::HeaderView::from_bytes(out.as_bytes()))
}

#[derive(Clone, Copy, Default)]
struct QueryGroupedDecision {
    is_duplicate: bool,
    is_optical_duplicate: bool,
    duplicate_set_tags: Option<(i32, i32)>,
}

fn flush_pending_query_mates(
    pending_mates: &mut Vec<external_mates::PendingMate>,
    qname: &[u8],
    fragment_stage: &mut FragmentStage,
    rg_registry: &ReadGroupRegistry,
    had_orphan_mates: &mut bool,
) -> Result<(), ExternalPlanError> {
    for mate in pending_mates.drain(..) {
        *had_orphan_mates = true;
        fragment_stage.push_required_mate(&mate, qname, rg_registry.get(mate.rg_id))?;
    }
    Ok(())
}

fn apply_query_grouped_decision(
    record: &mut bam::Record,
    decision: QueryGroupedDecision,
    config: &MarkDuplicatesConfig,
    program_groups: &ProgramGroups,
    writer: &mut bam::Writer,
) -> Result<(), MarkDuplicatesError> {
    let mut flags = record.flags() & !DUPLICATE_FLAG;
    if decision.is_duplicate {
        flags |= DUPLICATE_FLAG;
    }
    if record.flags() != flags {
        record.set_flags(flags);
    }
    let is_primary_mapped = flags & (UNMAPPED_FLAG | SECONDARY_OR_SUPPLEMENTARY_FLAGS) == 0;
    if config.tag_duplicate_set_members
        && !config.remove_duplicates
        && is_primary_mapped
        && let Some((size, index)) = decision.duplicate_set_tags
    {
        replace_i32_aux(record, b"DS", size)?;
        replace_i32_aux(record, b"DI", index)?;
    }
    write_bam_record(
        record,
        decision.is_optical_duplicate,
        config,
        program_groups,
        writer,
    )
}

fn write_query_grouped_plan_records(
    reader: &mut bam::Reader,
    decisions: &mut DecisionStoreReplay<'_>,
    ordinal: &mut u64,
    rg_registry: &ReadGroupRegistry,
    config: &MarkDuplicatesConfig,
    program_groups: &ProgramGroups,
    writer: &mut bam::Writer,
) -> Result<(), MarkDuplicatesError> {
    let mut active_qname = Vec::<u8>::new();
    let mut has_active = false;
    let mut active_rg_decisions = Vec::<(u32, QueryGroupedDecision)>::new();
    let mut record = bam::Record::new();

    while let Some(result) = reader.read(&mut record) {
        result?;
        if !has_active || record.qname() != active_qname.as_slice() {
            active_qname.clear();
            active_qname.extend_from_slice(record.qname());
            has_active = true;
            active_rg_decisions.clear();
        }
        let rg_id = record_rg_id(&record, rg_registry);
        let active_decision = if let Some(&(_, decision)) =
            active_rg_decisions.iter().find(|&&(id, _)| id == rg_id)
        {
            decision
        } else {
            let decision = decisions.decision_for_template_ordinal(*ordinal)?;
            active_rg_decisions.push((rg_id, decision));
            decision
        };
        apply_query_grouped_decision(&mut record, active_decision, config, program_groups, writer)?;
        *ordinal = (*ordinal)
            .checked_add(1)
            .ok_or(MarkDuplicatesError::TooManyRecords)?;
    }
    Ok(())
}

enum DecisionStoreReplay<'a> {
    Bitset(DecisionBitset),
    Stream {
        reader: &'a mut BufReader<File>,
        next_duplicate: Option<(u64, ExternalDecision)>,
    },
}

impl DecisionStoreReplay<'_> {
    fn decision_for_template_ordinal(
        &mut self,
        ordinal: u64,
    ) -> Result<QueryGroupedDecision, ExternalPlanError> {
        match self {
            Self::Bitset(bitset) => {
                let (is_duplicate, is_optical_duplicate) = bitset.get(ordinal);
                Ok(QueryGroupedDecision {
                    is_duplicate,
                    is_optical_duplicate,
                    duplicate_set_tags: None,
                })
            }
            Self::Stream {
                reader,
                next_duplicate,
            } => {
                let mut result = QueryGroupedDecision::default();
                if let Some((duplicate_ordinal, decision)) = *next_duplicate {
                    if duplicate_ordinal < ordinal {
                        return Err(ExternalPlanError::DecisionOrdinalsNotMonotonic);
                    }
                    if duplicate_ordinal == ordinal {
                        result.is_duplicate = decision.flags & EXTERNAL_DECISION_DUPLICATE != 0;
                        result.is_optical_duplicate = result.is_duplicate
                            && (decision.flags & EXTERNAL_DECISION_OPTICAL != 0);
                        result.duplicate_set_tags = decision
                            .duplicate_set_size
                            .zip(decision.duplicate_set_index);
                        *next_duplicate = read_external_duplicate_decision(reader)?;
                    }
                }
                Ok(result)
            }
        }
    }
}

fn run_external_query_grouped_plan(
    config: &MarkDuplicatesConfig,
    rewrite_header_to_unknown_query: bool,
) -> Result<MarkDuplicatesSummary, MarkDuplicatesError> {
    let read_name_parser = ReadNameLocationParser::from_config(config)?;
    let processing_config = ExternalDuplicateProcessingConfig {
        config,
        read_name_parser: &read_name_parser,
        track_duplicate_set_histogram: tracks_duplicate_set_histogram(config),
    };
    let barcode_tags = Pass1BarcodeTags::from_config(config);
    let barcodes_enabled = barcode_tags.any_enabled();

    let first_input = &config.inputs[0];
    let mut reader = open_markdup_reader(config, first_input)?;
    let mut library_registry = LibraryRegistry::new();
    let input_library_lookup = library_lookup(reader.header(), &mut library_registry)?;
    let library = library_registry
        .summary(input_library_lookup.first_library_id)
        .library
        .clone();
    let mut header = if rewrite_header_to_unknown_query {
        rewrite_header_to_unknown_query_group(reader.header())
    } else {
        bam::Header::from_template(reader.header())
    };
    let mut summary = MarkDuplicatesSummary {
        library,
        unpaired_reads_examined: 0,
        read_pairs_examined: 0,
        paired_records_examined: 0,
        secondary_or_supplementary_records: 0,
        unpaired_duplicate_records: 0,
        duplicate_pair_records: 0,
        read_pair_optical_duplicates: 0,
        unmapped_records: 0,
        duplicate_set_histogram: BTreeMap::new(),
    };
    let temporary = external_plan_tempdir(config)?;
    let pair_bytes = EXTERNAL_MARKDUP_MAX_BYTES_IN_RAM / 4 * 3;
    let mut pair_sorter = external_sorter_with_options(
        temporary.path(),
        "turbo-picard-markdup-pair",
        pair_bytes,
        false,
        config.max_records_in_ram,
    )?;
    let mut fragment_stage = FragmentStage::new(external_sorter_with_options(
        temporary.path(),
        "turbo-picard-markdup-fragment",
        EXTERNAL_MARKDUP_MAX_BYTES_IN_RAM,
        false,
        config.max_records_in_ram,
    )?);
    let mut rg_registry = ReadGroupRegistry::default();
    let mut record_count = 0_u64;
    let mut program_groups_seen = ProgramGroupsSeen::default();
    let track_program_groups = config.add_pg_tag_to_reads && config.program_record_id.is_some();
    let mut saw_dt = false;
    let mut saw_existing_duplicate = false;
    let mut current_qname = Vec::<u8>::new();
    let mut has_template = false;
    let mut template_rg_ordinals = Vec::<(u32, u64)>::new();
    let mut pending_mates = Vec::<external_mates::PendingMate>::new();
    let mut pair_key_buf = Vec::with_capacity(64);
    let mut pair_payload_buf = Vec::with_capacity(128);
    let mut had_orphan_mates = false;
    let mut record = bam::Record::new();

    while let Some(result) = reader.read(&mut record) {
        result?;
        let raw_flags = record.flags();
        let flag = raw_flags & !DUPLICATE_FLAG;
        if raw_flags != flag {
            saw_existing_duplicate = true;
            record.set_flags(flag);
        }
        let is_primary_mapped = flag & (UNMAPPED_FLAG | SECONDARY_OR_SUPPLEMENTARY_FLAGS) == 0;
        let aux = scan_pass1_aux(
            &record,
            track_program_groups,
            config.clear_dt && !saw_dt,
            (barcodes_enabled && is_primary_mapped).then_some(barcode_tags),
        );
        if track_program_groups {
            program_groups_seen
                .observe_value(aux.program_group.as_ref().map(AuxTagBytes::as_slice));
        }
        if aux.saw_dt {
            saw_dt = true;
        }
        let ordinal = record_count;
        record_count = record_count
            .checked_add(1)
            .ok_or(MarkDuplicatesError::TooManyRecords)?;

        if !has_template || record.qname() != current_qname.as_slice() {
            if has_template {
                flush_pending_query_mates(
                    &mut pending_mates,
                    &current_qname,
                    &mut fragment_stage,
                    &rg_registry,
                    &mut had_orphan_mates,
                )?;
            }
            current_qname.clear();
            current_qname.extend_from_slice(record.qname());
            has_template = true;
            template_rg_ordinals.clear();
        }

        let read_group = aux.read_group.as_ref().map(AuxTagBytes::as_slice);
        let (rg_id, library_id) =
            rg_and_library_from_bytes(read_group, &input_library_lookup, &mut rg_registry);
        let template_first_ordinal = if let Some(&(_, first_ordinal)) =
            template_rg_ordinals.iter().find(|&&(id, _)| id == rg_id)
        {
            first_ordinal
        } else {
            template_rg_ordinals.push((rg_id, ordinal));
            ordinal
        };

        if flag & UNMAPPED_FLAG != 0 {
            summary.unmapped_records += 1;
            library_registry.summary_mut(library_id).unmapped_records += 1;
            continue;
        }
        if flag & SECONDARY_OR_SUPPLEMENTARY_FLAGS != 0 {
            summary.secondary_or_supplementary_records += 1;
            library_registry
                .summary_mut(library_id)
                .secondary_or_supplementary_records += 1;
            continue;
        }

        if duplicate_candidate_is_pair(flag) {
            summary.paired_records_examined += 1;
            library_registry
                .summary_mut(library_id)
                .paired_records_examined += 1;
            if flag & FIRST_IN_PAIR_FLAG != 0 {
                summary.read_pairs_examined += 1;
                library_registry.summary_mut(library_id).read_pairs_examined += 1;
            }
            let incoming = external_mates::PendingMate {
                ordinal: template_first_ordinal,
                library_id,
                rg_id,
                flags: flag,
                reference_id: record.tid(),
                position: record.pos(),
                mate_reference_id: record.mtid(),
                unclipped_position: unclipped_record_position(&record),
                quality_score: quality_score(&record),
                barcode: aux.barcode_values(),
            };
            let mate_index = pending_mates.iter().position(|mate| {
                mate.rg_id == rg_id
                    && matches!(
                        (mate.flags & 0xc0, incoming.flags & 0xc0),
                        (0x40, 0x80) | (0x80, 0x40)
                    )
            });
            if let Some(index) = mate_index {
                let first = pending_mates.remove(index);
                external_mates::push_compact_pair(
                    &first,
                    &incoming,
                    &current_qname,
                    &read_name_parser,
                    barcodes_enabled,
                    &mut pair_sorter,
                    &mut pair_key_buf,
                    &mut pair_payload_buf,
                )?;
            } else {
                pending_mates.push(incoming);
            }
        } else {
            summary.unpaired_reads_examined += 1;
            library_registry
                .summary_mut(library_id)
                .unpaired_reads_examined += 1;
            let plan = external_plan_record_with_aux(
                template_first_ordinal,
                &record,
                library_id,
                read_group,
                aux.barcode_values(),
            );
            fragment_stage.push_required(&plan)?;
        }
    }
    drop(reader);

    if has_template {
        flush_pending_query_mates(
            &mut pending_mates,
            &current_qname,
            &mut fragment_stage,
            &rg_registry,
            &mut had_orphan_mates,
        )?;
    }
    if !config.quiet {
        eprintln!(
            "MarkDuplicates: using query-grouped external-sort plan ({record_count} records)"
        );
    }
    if summary.unpaired_reads_examined == 0 && !had_orphan_mates {
        fragment_stage.release();
    }
    let mut decision_store = DecisionStore::new(record_count, config, temporary.path())?;
    let has_fragments = fragment_stage.has_sorter();

    process_compact_pair_groups(
        pair_sorter,
        &mut decision_store,
        &mut summary,
        &mut library_registry,
        &processing_config,
        &rg_registry,
        barcodes_enabled,
        has_fragments.then_some(&mut fragment_stage),
    )?;
    if let Some(fragment_sorter) = fragment_stage.take_sorter() {
        process_external_duplicate_groups_with_store(
            fragment_sorter,
            &mut decision_store,
            &mut summary,
            &mut library_registry,
            false,
            &processing_config,
            None,
        )?;
    }

    if !rewrite_header_to_unknown_query
        && can_copy_input_without_rewrite(config)
        && !saw_existing_duplicate
        && summary.unpaired_duplicate_records == 0
        && summary.duplicate_pair_records == 0
    {
        drop(decision_store);
        hts_io::copy_alignment(&config.input, &config.output, config.create_md5_file)?;
        finish_markdup_output_with_md5(config, &library_registry, false)?;
        return Ok(summary);
    }

    let program_groups = chain_program_groups(&mut header, &program_groups_seen, config);
    append_config_comments(&mut header, config);
    let mut writer = open_markdup_writer(config, &config.output, &header)?;
    let mut replay_ordinal = 0_u64;
    let mut replay_reader = open_markdup_reader_pipelined(config, first_input)?;
    let mut replay_config = config.clone();
    replay_config.clear_dt = config.clear_dt && saw_dt;
    match decision_store {
        DecisionStore::Bitset(bitset) => {
            let mut replay = DecisionStoreReplay::Bitset(bitset);
            write_query_grouped_plan_records(
                &mut replay_reader,
                &mut replay,
                &mut replay_ordinal,
                &rg_registry,
                &replay_config,
                &program_groups,
                &mut writer,
            )?;
        }
        DecisionStore::External(decision_sorter) => {
            let decision_path = temporary.path().join("duplicate-ordinals.bin");
            write_external_duplicate_ordinals(*decision_sorter, &decision_path)?;
            let mut decisions = BufReader::new(File::open(&decision_path)?);
            let next_duplicate = read_external_duplicate_decision(&mut decisions)?;
            let mut replay = DecisionStoreReplay::Stream {
                reader: &mut decisions,
                next_duplicate,
            };
            write_query_grouped_plan_records(
                &mut replay_reader,
                &mut replay,
                &mut replay_ordinal,
                &rg_registry,
                &replay_config,
                &program_groups,
                &mut writer,
            )?;
            if let DecisionStoreReplay::Stream {
                next_duplicate: Some(_),
                ..
            } = replay
            {
                return Err(ExternalPlanError::DecisionOrdinalExceedsReplay.into());
            }
        }
    }
    if replay_ordinal != record_count {
        return Err(MarkDuplicatesError::ReplayCountDiffersFromExternalPlan);
    }
    drop(writer);

    finish_markdup_output(config, &library_registry)?;
    Ok(summary)
}

fn try_run_external_plan(
    config: &MarkDuplicatesConfig,
) -> Result<Option<MarkDuplicatesSummary>, MarkDuplicatesError> {
    if !supports_external_markdup_plan(config) {
        return Ok(None);
    }

    let first_input = &config.inputs[0];
    let reader = open_markdup_reader(config, first_input)?;
    if let InputOrderMode::QueryGrouped {
        rewrite_header_to_unknown_query,
    } = detect_input_order_mode(reader.header(), config)
    {
        drop(reader);
        if config.inputs.len() != 1 {
            return Err(MarkDuplicatesError::UnsupportedQueryGroupedMultiInput);
        }
        return run_external_query_grouped_plan(config, rewrite_header_to_unknown_query).map(Some);
    }

    let read_name_parser = ReadNameLocationParser::from_config(config)?;
    let processing_config = ExternalDuplicateProcessingConfig {
        config,
        read_name_parser: &read_name_parser,
        track_duplicate_set_histogram: tracks_duplicate_set_histogram(config),
    };
    let barcode_tags = Pass1BarcodeTags::from_config(config);
    let barcodes_enabled = barcode_tags.any_enabled();

    let mut library_registry = LibraryRegistry::new();
    let first_library_lookup = library_lookup(reader.header(), &mut library_registry)?;
    let library = library_registry
        .summary(first_library_lookup.first_library_id)
        .library
        .clone();
    let mut header = bam::Header::from_template(reader.header());
    let mut known_read_groups = read_group_ids(reader.header());
    for input in config.inputs.iter().skip(1) {
        let reader = open_markdup_reader(config, input)?;
        append_missing_read_groups(&mut header, reader.header(), &mut known_read_groups);
    }

    drop(reader);
    let mut summary = MarkDuplicatesSummary {
        library,
        unpaired_reads_examined: 0,
        read_pairs_examined: 0,
        paired_records_examined: 0,
        secondary_or_supplementary_records: 0,
        unpaired_duplicate_records: 0,
        duplicate_pair_records: 0,
        read_pair_optical_duplicates: 0,
        unmapped_records: 0,
        duplicate_set_histogram: BTreeMap::new(),
    };
    let temporary = external_plan_tempdir(config)?;
    let pair_bytes = EXTERNAL_MARKDUP_MAX_BYTES_IN_RAM / 8 * 3;
    let qname_bytes = EXTERNAL_MARKDUP_MAX_BYTES_IN_RAM - pair_bytes;
    let mut qname_sorter = external_sorter_with_options(
        temporary.path(),
        "turbo-picard-markdup-qname",
        qname_bytes,
        true,
        config.max_records_in_ram,
    )?;
    let mut pair_sorter = external_sorter_with_options(
        temporary.path(),
        "turbo-picard-markdup-pair",
        pair_bytes,
        false,
        config.max_records_in_ram,
    )?;
    let mut rg_registry = ReadGroupRegistry::default();
    let mut mate_cache = external_mates::CompactMateCache::new(barcodes_enabled);
    let mut fragment_stage = FragmentStage::new(external_sorter_with_options(
        temporary.path(),
        "turbo-picard-markdup-fragment",
        EXTERNAL_MARKDUP_MAX_BYTES_IN_RAM,
        false,
        config.max_records_in_ram,
    )?);
    let mut record_count = 0_u64;
    let mut program_groups_seen = ProgramGroupsSeen::default();
    let track_program_groups = config.add_pg_tag_to_reads && config.program_record_id.is_some();
    let mut saw_dt = false;
    let mut saw_existing_duplicate = false;
    let mut last_output_order = None::<((i32, i64), Vec<u8>, u16)>;
    let mut last_coordinate = None::<(i32, i64)>;

    for input in &config.inputs {
        let mut reader = open_markdup_reader(config, input)?;
        let input_library_lookup = library_lookup(reader.header(), &mut library_registry)?;
        let mut record = bam::Record::new();
        while let Some(result) = reader.read(&mut record) {
            result?;
            let raw_flags = record.flags();
            let flag = raw_flags & !DUPLICATE_FLAG;
            if raw_flags != flag {
                saw_existing_duplicate = true;
                record.set_flags(flag);
            }
            if config.inputs.len() == 1 {
                let coordinate = bounded_plan::coordinate_key(record.tid(), record.pos());
                if last_coordinate.is_some_and(|previous| coordinate < previous) {
                    return Ok(None);
                }
                last_coordinate = Some(coordinate);
            } else {
                let output_order = (
                    bounded_plan::coordinate_key(record.tid(), record.pos()),
                    record.qname().to_vec(),
                    flag,
                );
                if last_output_order
                    .as_ref()
                    .is_some_and(|previous| output_order.cmp(previous) == Ordering::Less)
                {
                    return Ok(None);
                }
                last_output_order = Some(output_order);
            }

            let is_primary_mapped = flag & (UNMAPPED_FLAG | SECONDARY_OR_SUPPLEMENTARY_FLAGS) == 0;
            let need_barcodes =
                barcodes_enabled && is_primary_mapped && !duplicate_candidate_is_pair(flag);
            let aux = scan_pass1_aux(
                &record,
                track_program_groups,
                config.clear_dt && !saw_dt,
                need_barcodes.then_some(barcode_tags),
            );
            if track_program_groups {
                program_groups_seen
                    .observe_value(aux.program_group.as_ref().map(AuxTagBytes::as_slice));
            }
            if aux.saw_dt {
                saw_dt = true;
            }
            let read_group = aux.read_group.as_ref().map(AuxTagBytes::as_slice);
            let (rg_id, library_id) =
                rg_and_library_from_bytes(read_group, &input_library_lookup, &mut rg_registry);
            let ordinal = record_count;
            record_count = record_count
                .checked_add(1)
                .ok_or(MarkDuplicatesError::TooManyRecords)?;

            if flag & UNMAPPED_FLAG != 0 {
                summary.unmapped_records += 1;
                library_registry.summary_mut(library_id).unmapped_records += 1;
                continue;
            }
            if flag & SECONDARY_OR_SUPPLEMENTARY_FLAGS != 0 {
                summary.secondary_or_supplementary_records += 1;
                library_registry
                    .summary_mut(library_id)
                    .secondary_or_supplementary_records += 1;
                continue;
            }

            if duplicate_candidate_is_pair(flag) {
                summary.paired_records_examined += 1;
                library_registry
                    .summary_mut(library_id)
                    .paired_records_examined += 1;
                if flag & FIRST_IN_PAIR_FLAG != 0 {
                    summary.read_pairs_examined += 1;
                    library_registry.summary_mut(library_id).read_pairs_examined += 1;
                }
                let unclipped_position = unclipped_record_position(&record);
                let score = quality_score(&record);
                mate_cache.push_record(
                    &record,
                    ordinal,
                    library_id,
                    rg_id,
                    unclipped_position,
                    score,
                    config,
                    &read_name_parser,
                    &mut qname_sorter,
                    &mut pair_sorter,
                )?;
            } else {
                summary.unpaired_reads_examined += 1;
                library_registry
                    .summary_mut(library_id)
                    .unpaired_reads_examined += 1;
                let plan = external_plan_record_with_aux(
                    ordinal,
                    &record,
                    library_id,
                    read_group,
                    aux.barcode_values(),
                );
                fragment_stage.push_required(&plan)?;
            }
        }
    }

    if !config.quiet {
        eprintln!("MarkDuplicates: using external-sort plan ({record_count} records)");
    }
    mate_cache.flush(&mut qname_sorter)?;
    drop(mate_cache);
    if summary.unpaired_reads_examined == 0 {
        fragment_stage.release();
    }
    let mut decision_store = DecisionStore::new(record_count, config, temporary.path())?;
    let has_fragments = fragment_stage.has_sorter();
    external_mates::finish_spilled_compact(
        qname_sorter,
        &mut pair_sorter,
        has_fragments.then_some(&mut fragment_stage),
        &rg_registry,
        &read_name_parser,
        barcodes_enabled,
    )?;

    process_compact_pair_groups(
        pair_sorter,
        &mut decision_store,
        &mut summary,
        &mut library_registry,
        &processing_config,
        &rg_registry,
        barcodes_enabled,
        has_fragments.then_some(&mut fragment_stage),
    )?;
    if let Some(fragment_sorter) = fragment_stage.take_sorter() {
        process_external_duplicate_groups_with_store(
            fragment_sorter,
            &mut decision_store,
            &mut summary,
            &mut library_registry,
            false,
            &processing_config,
            None,
        )?;
    }

    if can_copy_input_without_rewrite(config)
        && !saw_existing_duplicate
        && summary.unpaired_duplicate_records == 0
        && summary.duplicate_pair_records == 0
    {
        drop(decision_store);
        hts_io::copy_alignment(&config.input, &config.output, config.create_md5_file)?;
        finish_markdup_output_with_md5(config, &library_registry, false)?;
        return Ok(Some(summary));
    }

    let program_groups = chain_program_groups(&mut header, &program_groups_seen, config);
    append_config_comments(&mut header, config);
    let mut writer = open_markdup_writer(config, &config.output, &header)?;
    let mut replay_ordinal = 0_u64;
    let mut replay_config = config.clone();
    replay_config.clear_dt = config.clear_dt && saw_dt;
    match decision_store {
        DecisionStore::Bitset(bitset) => {
            for input in &config.inputs {
                let mut replay_reader = open_markdup_reader_pipelined(config, input)?;
                write_external_plan_records_bitset(
                    &mut replay_reader,
                    &bitset,
                    &mut replay_ordinal,
                    &replay_config,
                    &program_groups,
                    &mut writer,
                )?;
            }
        }
        DecisionStore::External(decision_sorter) => {
            let decision_path = temporary.path().join("duplicate-ordinals.bin");
            write_external_duplicate_ordinals(*decision_sorter, &decision_path)?;
            let mut decisions = BufReader::new(File::open(&decision_path)?);
            let mut next_duplicate = read_external_duplicate_decision(&mut decisions)?;
            for input in &config.inputs {
                let mut replay_reader = open_markdup_reader_pipelined(config, input)?;
                write_external_plan_records(
                    &mut replay_reader,
                    &mut decisions,
                    &mut replay_ordinal,
                    &mut next_duplicate,
                    &replay_config,
                    &program_groups,
                    &mut writer,
                )?;
            }
            if next_duplicate.is_some() {
                return Err(ExternalPlanError::DecisionOrdinalExceedsReplay.into());
            }
        }
    }
    if replay_ordinal != record_count {
        return Err(MarkDuplicatesError::ReplayCountDiffersFromExternalPlan);
    }
    drop(writer);

    finish_markdup_output(config, &library_registry)?;
    Ok(Some(summary))
}

fn append_external_group_item(
    group: &mut Vec<ExternalPlanRecord>,
    item: &SortItem,
    paired: bool,
) -> Result<(), ExternalPlanError> {
    if paired {
        group.extend(
            decode_borrowed_external_pair(&item.key, &item.payload)?
                .map(BorrowedExternalPlanRecord::into_owned),
        );
    } else {
        group.push(decode_external_plan_record(&item.key, &item.payload, true)?);
    }
    Ok(())
}

#[cfg(test)]
fn push_external_fragment(
    plan: &ExternalPlanRecord,
    fragments: &mut ExternalSorter,
) -> Result<(), SortError> {
    fragments.push(
        external_fragment_key(plan),
        encode_external_plan_record(plan, true),
    )
}

struct FragmentStage {
    sorter: Option<ExternalSorter>,
    taint: FragmentTaint,
    key_scratch: Vec<u8>,
    payload_scratch: Vec<u8>,
}

impl FragmentStage {
    fn new(sorter: ExternalSorter) -> Self {
        Self {
            sorter: Some(sorter),
            taint: FragmentTaint::new(),
            key_scratch: Vec::with_capacity(64),
            payload_scratch: Vec::with_capacity(128),
        }
    }

    fn has_sorter(&self) -> bool {
        self.sorter.is_some()
    }

    fn release(&mut self) {
        self.sorter = None;
    }

    fn take_sorter(&mut self) -> Option<ExternalSorter> {
        self.sorter.take()
    }

    fn push_required(&mut self, plan: &ExternalPlanRecord) -> Result<(), ExternalPlanError> {
        if self.sorter.is_none() {
            return Ok(());
        }
        external_fragment_key_into(
            &mut self.key_scratch,
            plan.library_id,
            plan.reference_id,
            plan.unclipped_position,
            plan.flags & 0x10 != 0,
            &plan.barcode,
        );
        self.taint.insert(&self.key_scratch);
        self.payload_scratch.clear();
        append_external_plan_record(&mut self.payload_scratch, plan, true);
        let Some(sorter) = self.sorter.as_mut() else {
            return Ok(());
        };
        sorter
            .push_slice(&self.key_scratch, &self.payload_scratch)
            .map_err(ExternalPlanError::Sort)
    }

    fn push_required_mate(
        &mut self,
        mate: &external_mates::PendingMate,
        qname: &[u8],
        read_group: Option<&[u8]>,
    ) -> Result<(), ExternalPlanError> {
        if self.sorter.is_none() {
            return Ok(());
        }
        external_fragment_key_into(
            &mut self.key_scratch,
            mate.library_id,
            mate.reference_id,
            mate.unclipped_position,
            mate.flags & 0x10 != 0,
            &mate.barcode,
        );
        self.taint.insert(&self.key_scratch);
        self.payload_scratch.clear();
        append_external_plan_parts(
            &mut self.payload_scratch,
            mate.ordinal,
            mate.library_id,
            mate.flags,
            mate.reference_id,
            0,
            -1,
            -1,
            0,
            mate.unclipped_position,
            mate.quality_score,
            qname,
            &mate.barcode,
            read_group,
        );
        let Some(sorter) = self.sorter.as_mut() else {
            return Ok(());
        };
        sorter
            .push_slice(&self.key_scratch, &self.payload_scratch)
            .map_err(ExternalPlanError::Sort)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "checks taint filter with zero allocation before encoding fragment fallback record"
    )]
    fn push_paired_if_tainted(
        &mut self,
        ordinal: u64,
        library_id: LibraryId,
        flags: u16,
        reference_id: i32,
        unclipped_position: i64,
        qname: &[u8],
        read_group: Option<&[u8]>,
        barcode: &ExternalBarcodeValues,
    ) -> Result<(), ExternalPlanError> {
        if self.sorter.is_none() {
            return Ok(());
        }
        external_fragment_key_into(
            &mut self.key_scratch,
            library_id,
            reference_id,
            unclipped_position,
            flags & 0x10 != 0,
            barcode,
        );
        if !self.taint.contains(&self.key_scratch) {
            return Ok(());
        }
        self.payload_scratch.clear();
        append_external_plan_parts(
            &mut self.payload_scratch,
            ordinal,
            library_id,
            flags,
            reference_id,
            0,
            -1,
            -1,
            0,
            unclipped_position,
            0,
            qname,
            barcode,
            read_group,
        );
        let Some(sorter) = self.sorter.as_mut() else {
            return Ok(());
        };
        sorter
            .push_slice(&self.key_scratch, &self.payload_scratch)
            .map_err(ExternalPlanError::Sort)
    }

    #[cfg(test)]
    fn push_paired(&mut self, plan: &ExternalPlanRecord) -> Result<(), ExternalPlanError> {
        self.push_paired_if_tainted(
            plan.ordinal,
            plan.library_id,
            plan.flags,
            plan.reference_id,
            plan.unclipped_position,
            &plan.qname,
            plan.read_group.as_deref(),
            &plan.barcode,
        )
    }
}

#[cfg(test)]
fn push_external_pair_fragments(
    item: &SortItem,
    fragments: &mut ExternalSorter,
) -> Result<(), SortError> {
    for member in decode_borrowed_external_pair(&item.key, &item.payload)? {
        push_external_fragment(&member.into_owned(), fragments)?;
    }
    Ok(())
}

const MAX_BITSET_1BIT_RECORDS: u64 = 1_000_000_000;
const MAX_BITSET_2BIT_RECORDS: u64 = 500_000_000;

struct DecisionBitset {
    words: Vec<u64>,
    two_bit: bool,
}

impl DecisionBitset {
    fn new(record_count: u64, two_bit: bool) -> Self {
        let count = usize::try_from(record_count).unwrap_or(usize::MAX);
        let word_count = if two_bit {
            count.div_ceil(32)
        } else {
            count.div_ceil(64)
        };
        Self {
            words: vec![0_u64; word_count],
            two_bit,
        }
    }

    #[inline]
    fn mark(&mut self, ordinal: u64, is_duplicate: bool, is_optical_duplicate: bool) {
        let index = usize::try_from(ordinal).unwrap_or(usize::MAX);
        if self.two_bit {
            let bits = u64::from(is_duplicate) | (u64::from(is_optical_duplicate) << 1);
            if bits != 0
                && let Some(word) = self.words.get_mut(index / 32)
            {
                *word |= bits << ((index % 32) * 2);
            }
        } else if is_duplicate && let Some(word) = self.words.get_mut(index / 64) {
            *word |= 1_u64 << (index % 64);
        }
    }

    #[inline]
    fn get(&self, ordinal: u64) -> (bool, bool) {
        let index = usize::try_from(ordinal).unwrap_or(usize::MAX);
        if self.two_bit {
            let value = self
                .words
                .get(index / 32)
                .map_or(0, |word| (word >> ((index % 32) * 2)) & 0b11);
            (value & 1 != 0, value & 2 != 0)
        } else {
            let duplicate = self
                .words
                .get(index / 64)
                .is_some_and(|word| (word >> (index % 64)) & 1 != 0);
            (duplicate, false)
        }
    }
}

enum DecisionStore {
    Bitset(DecisionBitset),
    External(Box<ExternalSorter>),
}

struct DecisionTarget {
    ordinal: u64,
    library_id: LibraryId,
    flags: u16,
    is_duplicate: bool,
    is_optical_duplicate: bool,
    duplicate_set_tags: Option<(i32, i32)>,
}

impl DecisionStore {
    fn new(
        record_count: u64,
        config: &MarkDuplicatesConfig,
        tmp_dir: &Path,
    ) -> Result<Self, MarkDuplicatesError> {
        let needs_set_tags = config.tag_duplicate_set_members && !config.remove_duplicates;
        let needs_optical = config.remove_sequencing_duplicates
            || matches!(
                config.tagging_policy.as_deref(),
                Some("All" | "OpticalOnly")
            );
        if !needs_set_tags && !needs_optical && record_count <= MAX_BITSET_1BIT_RECORDS {
            return Ok(Self::Bitset(DecisionBitset::new(record_count, false)));
        }
        if !needs_set_tags && needs_optical && record_count <= MAX_BITSET_2BIT_RECORDS {
            return Ok(Self::Bitset(DecisionBitset::new(record_count, true)));
        }
        Ok(Self::External(Box::new(external_unordered_sorter(
            tmp_dir,
            "turbo-picard-markdup-decisions",
        )?)))
    }

    fn record_decision(
        &mut self,
        target: &DecisionTarget,
        summary: &mut MarkDuplicatesSummary,
        library_registry: &mut LibraryRegistry,
    ) -> Result<(), ExternalPlanError> {
        match self {
            Self::Bitset(bitset) => {
                bitset.mark(
                    target.ordinal,
                    target.is_duplicate,
                    target.is_optical_duplicate,
                );
            }
            Self::External(decisions) => {
                let mut decision_flags = 0_u8;
                if target.is_duplicate {
                    decision_flags |= EXTERNAL_DECISION_DUPLICATE;
                }
                if target.is_optical_duplicate {
                    decision_flags |= EXTERNAL_DECISION_OPTICAL;
                }
                if target.duplicate_set_tags.is_some() {
                    decision_flags |= EXTERNAL_DECISION_SET_MEMBERS;
                }
                let payload = encode_external_decision_payload(&ExternalDecision {
                    flags: decision_flags,
                    duplicate_set_size: target.duplicate_set_tags.map(|(size, _)| size),
                    duplicate_set_index: target.duplicate_set_tags.map(|(_, index)| index),
                });
                decisions
                    .push_slice(&target.ordinal.to_be_bytes(), &payload)
                    .map_err(ExternalPlanError::Sort)?;
            }
        }
        if !target.is_duplicate {
            return Ok(());
        }
        if duplicate_candidate_is_pair(target.flags) {
            summary.duplicate_pair_records += 1;
            library_registry
                .summary_mut(target.library_id)
                .duplicate_pair_records += 1;
        } else {
            summary.unpaired_duplicate_records += 1;
            library_registry
                .summary_mut(target.library_id)
                .unpaired_duplicate_records += 1;
        }
        Ok(())
    }
}

struct CompactPairEntry {
    first_ordinal: u64,
    second_ordinal: u64,
    first_flags: u16,
    second_flags: u16,
    library_id: LibraryId,
    rg_id: u32,
    combined_score: u64,
    first_is_left: bool,
    optical_coords: Option<(i16, i16, i16)>,
}

impl CompactPairEntry {
    const fn left_ordinal(&self) -> u64 {
        if self.first_is_left {
            self.first_ordinal
        } else {
            self.second_ordinal
        }
    }
}

fn tie_break_coords(coords: Option<(i16, i16, i16)>) -> (i64, i64, i64) {
    coords.map_or(UNPARSED_READ_LOCATION, |(tile, x, y)| {
        (i64::from(tile), i64::from(x), i64::from(y))
    })
}

fn push_compact_pair_fragments(
    key: &[u8],
    header: &CompactPairHeader<'_>,
    barcodes_enabled: bool,
    rg_registry: &ReadGroupRegistry,
    stage: &mut FragmentStage,
) -> Result<(), ExternalPlanError> {
    let (left_ref, left_pos, right_ref, right_pos) = decode_compact_pair_key_coords(key)?;
    let (first_ref, first_pos, second_ref, second_pos) = if header.first_is_left {
        (left_ref, left_pos, right_ref, right_pos)
    } else {
        (right_ref, right_pos, left_ref, left_pos)
    };
    let (first_bc, second_bc) = if barcodes_enabled {
        let mut offset = 0usize;
        let first_bc = decode_external_barcode_values_from(header.barcodes_tail, &mut offset)?;
        let second_bc = decode_external_barcode_values_from(header.barcodes_tail, &mut offset)?;
        if offset != header.barcodes_tail.len() {
            return Err(ExternalPlanError::TrailingPayloadBytes);
        }
        (first_bc, second_bc)
    } else {
        (
            ExternalBarcodeValues::empty(),
            ExternalBarcodeValues::empty(),
        )
    };
    let read_group = rg_registry.get(header.rg_id);
    stage.push_paired_if_tainted(
        header.first_ordinal,
        header.library_id,
        header.first_flags,
        first_ref,
        first_pos,
        &[],
        read_group,
        &first_bc,
    )?;
    stage.push_paired_if_tainted(
        header.second_ordinal,
        header.library_id,
        header.second_flags,
        second_ref,
        second_pos,
        &[],
        read_group,
        &second_bc,
    )?;
    Ok(())
}

fn decode_compact_pair_into(
    key: &[u8],
    payload: &[u8],
    barcodes_enabled: bool,
    entries: &mut Vec<CompactPairEntry>,
) -> Result<(), ExternalPlanError> {
    let header = decode_compact_pair_header(key, payload, barcodes_enabled)?;
    entries.push(CompactPairEntry {
        first_ordinal: header.first_ordinal,
        second_ordinal: header.second_ordinal,
        first_flags: header.first_flags,
        second_flags: header.second_flags,
        library_id: header.library_id,
        rg_id: header.rg_id,
        combined_score: header.combined_score,
        first_is_left: header.first_is_left,
        optical_coords: header.optical_coords,
    });
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "threads shared scratch buffers and registries through compact pair group resolution"
)]
fn process_compact_pair_groups(
    sorter: ExternalSorter,
    decisions: &mut DecisionStore,
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
    processing_config: &ExternalDuplicateProcessingConfig<'_>,
    rg_registry: &ReadGroupRegistry,
    barcodes_enabled: bool,
    mut paired_fragments: Option<&mut FragmentStage>,
) -> Result<(), MarkDuplicatesError> {
    let mut current_key = Vec::<u8>::new();
    let mut has_current = false;
    let mut singleton_payload = Vec::<u8>::new();
    let mut has_singleton = false;
    let mut group_entries = Vec::<CompactPairEntry>::new();

    let flush = |current_key: &[u8],
                 singleton_payload: &[u8],
                 has_singleton: &mut bool,
                 group_entries: &mut Vec<CompactPairEntry>,
                 decisions: &mut DecisionStore,
                 summary: &mut MarkDuplicatesSummary,
                 library_registry: &mut LibraryRegistry|
     -> Result<(), ExternalPlanError> {
        if group_entries.is_empty() {
            if *has_singleton {
                if current_key.len() < 4 || singleton_payload.len() < COMPACT_PAIR_HEADER_LEN {
                    return Err(ExternalPlanError::TruncatedPayload);
                }
                let library_id = u32::from_be_bytes([
                    current_key[0],
                    current_key[1],
                    current_key[2],
                    current_key[3],
                ]);
                add_duplicate_set(summary, 1, Some(1));
                add_duplicate_set(library_registry.summary_mut(library_id), 1, Some(1));
                *has_singleton = false;
            }
            return Ok(());
        }
        process_compact_pair_group(
            group_entries,
            decisions,
            summary,
            library_registry,
            processing_config,
            rg_registry,
        )?;
        group_entries.clear();
        Ok(())
    };

    sorter.finish_slices(|key: &[u8], payload: &[u8]| {
        if let Some(stage) = paired_fragments.as_deref_mut() {
            let header = decode_compact_pair_header(key, payload, barcodes_enabled)?;
            push_compact_pair_fragments(key, &header, barcodes_enabled, rg_registry, stage)?;
        }
        if !has_current || current_key.as_slice() != key {
            if has_current {
                flush(
                    &current_key,
                    &singleton_payload,
                    &mut has_singleton,
                    &mut group_entries,
                    decisions,
                    summary,
                    library_registry,
                )?;
            }
            current_key.clear();
            current_key.extend_from_slice(key);
            has_current = true;
        }
        if group_entries.is_empty() && !has_singleton {
            singleton_payload.clear();
            singleton_payload.extend_from_slice(payload);
            has_singleton = true;
        } else {
            if has_singleton {
                decode_compact_pair_into(
                    &current_key,
                    &singleton_payload,
                    barcodes_enabled,
                    &mut group_entries,
                )?;
                has_singleton = false;
            }
            decode_compact_pair_into(key, payload, barcodes_enabled, &mut group_entries)?;
        }
        Ok(())
    })?;

    if has_current {
        flush(
            &current_key,
            &singleton_payload,
            &mut has_singleton,
            &mut group_entries,
            decisions,
            summary,
            library_registry,
        )?;
    }
    Ok(())
}

fn process_compact_pair_group(
    entries: &[CompactPairEntry],
    decisions: &mut DecisionStore,
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
    processing_config: &ExternalDuplicateProcessingConfig<'_>,
    rg_registry: &ReadGroupRegistry,
) -> Result<(), ExternalPlanError> {
    if entries.is_empty() {
        return Ok(());
    }
    let set_size = u64::try_from(entries.len()).unwrap_or(u64::MAX);
    let library_id = entries[0].library_id;
    if entries.len() < 2 {
        add_duplicate_set(summary, set_size, Some(set_size));
        add_duplicate_set(
            library_registry.summary_mut(library_id),
            set_size,
            Some(set_size),
        );
        return Ok(());
    }

    let Some((rep_idx, rep_entry)) = entries.iter().enumerate().max_by(|(_, left), (_, right)| {
        let left_loc = tie_break_coords(left.optical_coords);
        let right_loc = tie_break_coords(right.optical_coords);
        let left_ord = left.left_ordinal();
        let right_ord = right.left_ordinal();
        left.combined_score
            .cmp(&right.combined_score)
            .then_with(|| right_loc.cmp(&left_loc))
            .then_with(|| right_ord.cmp(&left_ord))
    }) else {
        return Ok(());
    };
    let rep_left_ordinal = rep_entry.left_ordinal();

    let optical_keys = if matches!(
        processing_config.read_name_parser,
        ReadNameLocationParser::Disabled
    ) {
        HashSet::default()
    } else {
        let mut reads = entries
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
                let left_ord = entry.left_ordinal();
                (
                    (left_ord, idx),
                    OpticalRead {
                        name: idx.to_le_bytes().to_vec(),
                        orientation: optical_orientation_pair(
                            entry.first_flags,
                            entry.second_flags,
                        ),
                        location: entry.optical_coords.map(|(tile, x, y)| ReadLocation {
                            read_group: rg_registry.get(entry.rg_id).map(<[u8]>::to_vec),
                            tile: i64::from(tile),
                            x: i64::from(x),
                            y: i64::from(y),
                        }),
                    },
                )
            })
            .collect::<Vec<_>>();
        reads.sort_by_key(|(order, _)| *order);
        let optical_reads: Vec<OpticalRead> = reads.into_iter().map(|(_, read)| read).collect();
        let rep_optical_name = rep_idx.to_le_bytes();
        find_optical_duplicate_names(
            &optical_reads,
            &rep_optical_name,
            i64::from(
                processing_config
                    .config
                    .optical_duplicate_pixel_distance
                    .unwrap_or(100),
            ),
        )
    };

    let optical_names_count = u64::try_from(optical_keys.len()).unwrap_or(u64::MAX);
    if processing_config.track_duplicate_set_histogram {
        let non_optical_size =
            (optical_names_count < set_size).then_some(set_size - optical_names_count);
        add_duplicate_set(summary, set_size, non_optical_size);
        add_duplicate_set(
            library_registry.summary_mut(library_id),
            set_size,
            non_optical_size,
        );
    }
    summary.read_pair_optical_duplicates = summary
        .read_pair_optical_duplicates
        .saturating_add(optical_names_count);
    let library_summary = library_registry.summary_mut(library_id);
    library_summary.read_pair_optical_duplicates = library_summary
        .read_pair_optical_duplicates
        .saturating_add(optical_names_count);

    let duplicate_set_tags = (processing_config.config.tag_duplicate_set_members
        && !processing_config.config.remove_duplicates)
        .then(|| {
            (
                i32::try_from(set_size).unwrap_or(i32::MAX),
                i32::try_from(rep_left_ordinal).unwrap_or(i32::MAX),
            )
        });

    for (idx, entry) in entries.iter().enumerate() {
        let is_representative = idx == rep_idx;
        if is_representative && duplicate_set_tags.is_none() {
            continue;
        }
        let is_optical = !is_representative
            && !optical_keys.is_empty()
            && optical_keys.contains(idx.to_le_bytes().as_slice());
        decisions.record_decision(
            &DecisionTarget {
                ordinal: entry.first_ordinal,
                library_id: entry.library_id,
                flags: entry.first_flags,
                is_duplicate: !is_representative,
                is_optical_duplicate: is_optical,
                duplicate_set_tags,
            },
            summary,
            library_registry,
        )?;
        decisions.record_decision(
            &DecisionTarget {
                ordinal: entry.second_ordinal,
                library_id: entry.library_id,
                flags: entry.second_flags,
                is_duplicate: !is_representative,
                is_optical_duplicate: is_optical,
                duplicate_set_tags,
            },
            summary,
            library_registry,
        )?;
    }
    Ok(())
}

#[cfg(test)]
fn process_external_duplicate_groups(
    sorter: ExternalSorter,
    decisions: &mut ExternalSorter,
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
    paired_groups: bool,
    processing_config: &ExternalDuplicateProcessingConfig<'_>,
    paired_fragments: Option<&mut FragmentStage>,
) -> Result<(), MarkDuplicatesError> {
    let mut store = DecisionStore::External(Box::new(std::mem::replace(
        decisions,
        external_sorter(std::env::temp_dir().as_path(), "placeholder")?,
    )));
    let result = process_external_duplicate_groups_with_store(
        sorter,
        &mut store,
        summary,
        library_registry,
        paired_groups,
        processing_config,
        paired_fragments,
    );
    if let DecisionStore::External(updated) = store {
        *decisions = *updated;
    }
    result
}

fn process_external_duplicate_groups_with_store(
    sorter: ExternalSorter,
    decisions: &mut DecisionStore,
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
    paired_groups: bool,
    processing_config: &ExternalDuplicateProcessingConfig<'_>,
    mut paired_fragments: Option<&mut FragmentStage>,
) -> Result<(), MarkDuplicatesError> {
    let mut current_key = None::<Vec<u8>>;
    let mut pending = Vec::<SortItem>::with_capacity(2);
    let mut group = Vec::<ExternalPlanRecord>::new();
    let mut flush = |pending: &mut Vec<SortItem>,
                     group: &mut Vec<ExternalPlanRecord>,
                     decisions: &mut DecisionStore| {
        if group.is_empty() {
            if paired_groups {
                if let Some(item) = pending.first() {
                    let [first, _second] = decode_borrowed_external_pair(&item.key, &item.payload)?;
                    add_duplicate_set(summary, 1, Some(1));
                    add_duplicate_set(library_registry.summary_mut(first.library_id), 1, Some(1));
                }
                pending.clear();
                return Ok(());
            }
            let first = pending
                .first()
                .map(|item| decode_borrowed_external_plan_record(&item.key, &item.payload, true))
                .transpose()?;
            let second = pending
                .get(1)
                .map(|item| decode_borrowed_external_plan_record(&item.key, &item.payload, true))
                .transpose()?;
            match (first, second) {
                (Some(first), Some(second))
                    if duplicate_candidate_is_pair(first.flags)
                        == duplicate_candidate_is_pair(second.flags)
                        && first.qname == second.qname
                        && first.read_group == second.read_group =>
                {
                    pending.clear();
                    return Ok(());
                }
                (_, None) => {
                    pending.clear();
                    return Ok(());
                }
                _ => {}
            }
            for item in pending.drain(..) {
                append_external_group_item(group, &item, paired_groups)?;
            }
        }
        process_external_duplicate_group_with_store(
            group,
            decisions,
            summary,
            library_registry,
            paired_groups,
            processing_config,
        )?;
        group.clear();
        Ok::<(), ExternalPlanError>(())
    };
    sorter.finish_into(|item: SortItem| {
        if let Some(stage) = paired_fragments.as_deref_mut() {
            for member in decode_borrowed_external_pair(&item.key, &item.payload)? {
                stage.push_paired_if_tainted(
                    member.ordinal,
                    member.library_id,
                    member.flags,
                    member.reference_id,
                    member.unclipped_position,
                    member.qname,
                    member.read_group,
                    &ExternalBarcodeValues {
                        primary: member.barcode[0].map(<[u8]>::to_vec),
                        read_one: member.barcode[1].map(<[u8]>::to_vec),
                        read_two: member.barcode[2].map(<[u8]>::to_vec),
                    },
                )?;
            }
        }
        if current_key.as_deref() != Some(item.key.as_slice()) {
            flush(&mut pending, &mut group, decisions)?;
            let key = current_key.get_or_insert_with(Vec::new);
            key.clear();
            key.extend_from_slice(&item.key);
        }
        let pending_limit = if paired_groups { 1 } else { 2 };
        if group.is_empty() && pending.len() < pending_limit {
            pending.push(item);
        } else {
            for item in pending.drain(..) {
                append_external_group_item(&mut group, &item, paired_groups)?;
            }
            append_external_group_item(&mut group, &item, paired_groups)?;
        }
        Ok(())
    })?;
    Ok(flush(&mut pending, &mut group, decisions)?)
}

#[cfg(test)]
fn process_external_duplicate_group(
    group: &[ExternalPlanRecord],
    decisions: &mut ExternalSorter,
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
    paired_groups: bool,
    processing_config: &ExternalDuplicateProcessingConfig<'_>,
) -> Result<(), ExternalPlanError> {
    let mut store = DecisionStore::External(Box::new(std::mem::replace(
        decisions,
        external_sorter(std::env::temp_dir().as_path(), "placeholder")
            .map_err(|error| ExternalPlanError::Sort(SortError::Sink(error.to_string())))?,
    )));
    let result = process_external_duplicate_group_with_store(
        group,
        &mut store,
        summary,
        library_registry,
        paired_groups,
        processing_config,
    );
    if let DecisionStore::External(updated) = store {
        *decisions = *updated;
    }
    result
}

fn process_external_duplicate_group_with_store(
    group: &[ExternalPlanRecord],
    decisions: &mut DecisionStore,
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
    paired_groups: bool,
    processing_config: &ExternalDuplicateProcessingConfig<'_>,
) -> Result<(), ExternalPlanError> {
    if group.len() < 2 {
        return Ok(());
    }

    let mut names = HashMap::<&[u8], (u64, u64)>::default();
    for member in group {
        let entry = names
            .entry(member.template_key.as_slice())
            .or_insert((0, member.ordinal));
        entry.0 = entry.0.saturating_add(member.quality_score);
        entry.1 = entry.1.min(member.ordinal);
    }
    if !paired_groups {
        let has_pair = group
            .iter()
            .any(|member| duplicate_candidate_is_pair(member.flags));
        let has_unpaired = group
            .iter()
            .any(|member| !duplicate_candidate_is_pair(member.flags));
        if names.len() < 2 && !(has_pair && has_unpaired) {
            return Ok(());
        }
        return process_external_fragment_group(
            group,
            &names,
            decisions,
            summary,
            library_registry,
            processing_config.read_name_parser,
        );
    }
    let set_size = u64::try_from(names.len()).unwrap_or(u64::MAX);

    if names.len() < 2 {
        add_duplicate_set(summary, set_size, Some(set_size));
        if let Some(first) = group.first() {
            add_duplicate_set(
                library_registry.summary_mut(first.library_id),
                set_size,
                Some(set_size),
            );
        }
        return Ok(());
    }

    let Some(representative_name) =
        representative_external_name(group, &names, processing_config.read_name_parser)
    else {
        return Ok(());
    };
    let optical_names = if matches!(
        processing_config.read_name_parser,
        ReadNameLocationParser::Disabled
    ) {
        HashSet::default()
    } else {
        let mut by_key = HashMap::<&[u8], Vec<&ExternalPlanRecord>>::default();
        for member in group {
            by_key
                .entry(member.template_key.as_slice())
                .or_default()
                .push(member);
        }
        let mut reads = by_key
            .into_iter()
            .filter_map(|(template_key, members)| {
                let first = *members.first()?;
                let orientation = if let Some(second) = members.get(1) {
                    optical_orientation_pair(first.flags, second.flags)
                } else {
                    optical_orientation(first.flags)
                };
                Some(OpticalRead {
                    name: template_key.to_vec(),
                    orientation,
                    location: processing_config
                        .read_name_parser
                        .coordinates(first.qname.as_slice())
                        .map(|(tile, x, y)| ReadLocation {
                            read_group: first.read_group.clone(),
                            tile,
                            x,
                            y,
                        }),
                })
            })
            .collect::<Vec<_>>();
        reads.sort_by_key(|read| {
            names
                .get(read.name.as_slice())
                .map_or(u64::MAX, |(_, ordinal)| *ordinal)
        });
        find_optical_duplicate_names(
            &reads,
            representative_name,
            i64::from(
                processing_config
                    .config
                    .optical_duplicate_pixel_distance
                    .unwrap_or(100),
            ),
        )
    };
    if processing_config.track_duplicate_set_histogram {
        let optical_names_count = u64::try_from(optical_names.len()).unwrap_or(u64::MAX);
        let non_optical_size =
            (optical_names_count < set_size).then_some(set_size - optical_names_count);
        add_duplicate_set(summary, set_size, non_optical_size);
        if let Some(first) = group.first() {
            add_duplicate_set(
                library_registry.summary_mut(first.library_id),
                set_size,
                non_optical_size,
            );
        }
    }
    let optical_names_count = u64::try_from(optical_names.len()).unwrap_or(u64::MAX);
    summary.read_pair_optical_duplicates = summary
        .read_pair_optical_duplicates
        .saturating_add(optical_names_count);
    if let Some(first) = group.first() {
        let library_summary = library_registry.summary_mut(first.library_id);
        library_summary.read_pair_optical_duplicates = library_summary
            .read_pair_optical_duplicates
            .saturating_add(optical_names_count);
    }
    let duplicate_set_tags = (processing_config.config.tag_duplicate_set_members
        && !processing_config.config.remove_duplicates)
        .then(|| {
            let duplicate_set_index = group
                .iter()
                .filter(|member| member.template_key.as_slice() == representative_name)
                .map(|member| i32::try_from(member.ordinal).unwrap_or(i32::MAX))
                .min()
                .unwrap_or(i32::MAX);
            (
                i32::try_from(set_size).unwrap_or(i32::MAX),
                duplicate_set_index,
            )
        });
    for member in group {
        let is_representative = member.template_key.as_slice() == representative_name;
        if is_representative && duplicate_set_tags.is_none() {
            continue;
        }
        decisions.record_decision(
            &DecisionTarget {
                ordinal: member.ordinal,
                library_id: member.library_id,
                flags: member.flags,
                is_duplicate: !is_representative,
                is_optical_duplicate: !is_representative
                    && optical_names.contains(member.template_key.as_slice()),
                duplicate_set_tags,
            },
            summary,
            library_registry,
        )?;
    }
    Ok(())
}

fn process_external_fragment_group(
    group: &[ExternalPlanRecord],
    names: &HashMap<&[u8], (u64, u64)>,
    decisions: &mut DecisionStore,
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
    read_name_parser: &ReadNameLocationParser,
) -> Result<(), ExternalPlanError> {
    if group
        .iter()
        .any(|member| duplicate_candidate_is_pair(member.flags))
    {
        for member in group {
            if !duplicate_candidate_is_pair(member.flags) {
                decisions.record_decision(
                    &DecisionTarget {
                        ordinal: member.ordinal,
                        library_id: member.library_id,
                        flags: member.flags,
                        is_duplicate: true,
                        is_optical_duplicate: false,
                        duplicate_set_tags: None,
                    },
                    summary,
                    library_registry,
                )?;
            }
        }
        return Ok(());
    }

    let Some(representative_name) = representative_external_name(group, names, read_name_parser)
    else {
        return Ok(());
    };
    for member in group {
        if member.template_key.as_slice() != representative_name {
            decisions.record_decision(
                &DecisionTarget {
                    ordinal: member.ordinal,
                    library_id: member.library_id,
                    flags: member.flags,
                    is_duplicate: true,
                    is_optical_duplicate: false,
                    duplicate_set_tags: None,
                },
                summary,
                library_registry,
            )?;
        }
    }
    Ok(())
}

fn representative_external_name<'a>(
    group: &[ExternalPlanRecord],
    names: &HashMap<&'a [u8], (u64, u64)>,
    read_name_parser: &ReadNameLocationParser,
) -> Option<&'a [u8]> {
    let locations = group
        .iter()
        .map(|member| {
            (
                member.template_key.as_slice(),
                read_location_tie_break(read_name_parser, member.qname.as_slice()),
            )
        })
        .collect::<HashMap<_, _>>();
    let location = |name: &[u8]| {
        locations
            .get(name)
            .copied()
            .unwrap_or(UNPARSED_READ_LOCATION)
    };
    names
        .iter()
        .max_by(|left, right| {
            left.1
                .0
                .cmp(&right.1.0)
                .then_with(|| location(right.0).cmp(&location(left.0)))
                .then_with(|| right.1.1.cmp(&left.1.1))
        })
        .map(|(name, _)| *name)
}

fn read_location_tie_break(
    read_name_parser: &ReadNameLocationParser,
    name: &[u8],
) -> (i64, i64, i64) {
    read_name_parser
        .coordinates(name)
        .unwrap_or(UNPARSED_READ_LOCATION)
}

fn merge_external_decisions(
    left: ExternalDecision,
    right: ExternalDecision,
) -> Result<ExternalDecision, ExternalPlanError> {
    let duplicate_set_size = match (left.duplicate_set_size, right.duplicate_set_size) {
        (Some(left), Some(right)) if left != right => {
            return Err(ExternalPlanError::ConflictingDuplicateSetSizes);
        }
        (Some(value), _) | (_, Some(value)) => Some(value),
        (None, None) => None,
    };
    let duplicate_set_index = match (left.duplicate_set_index, right.duplicate_set_index) {
        (Some(left), Some(right)) if left != right => {
            return Err(ExternalPlanError::ConflictingDuplicateSetIndices);
        }
        (Some(value), _) | (_, Some(value)) => Some(value),
        (None, None) => None,
    };
    Ok(ExternalDecision {
        flags: left.flags | right.flags,
        duplicate_set_size,
        duplicate_set_index,
    })
}

fn write_external_duplicate_ordinals(
    sorter: ExternalSorter,
    path: &Path,
) -> Result<(), MarkDuplicatesError> {
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    let mut previous = None::<(u64, ExternalDecision)>;
    sorter.finish_into(|item| {
        if item.key.len() != size_of::<u64>() {
            return Err(ExternalPlanError::InvalidDecisionKeyLength.into());
        }
        let decision = decode_external_decision_payload(&item.payload)?;
        let mut bytes = [0_u8; 8];
        bytes.copy_from_slice(&item.key);
        let ordinal = u64::from_be_bytes(bytes);
        match previous {
            Some((previous_ordinal, previous_decision)) if previous_ordinal == ordinal => {
                previous = Some((
                    previous_ordinal,
                    merge_external_decisions(previous_decision, decision)?,
                ));
            }
            Some((previous_ordinal, previous_decision)) => {
                write_external_decision(&mut writer, previous_ordinal, previous_decision)?;
                previous = Some((ordinal, decision));
            }
            None => previous = Some((ordinal, decision)),
        }
        Ok(())
    })?;
    if let Some((ordinal, decision)) = previous {
        write_external_decision(&mut writer, ordinal, decision)?;
    }
    writer.flush()?;
    Ok(())
}

fn write_external_decision(
    writer: &mut BufWriter<File>,
    ordinal: u64,
    decision: ExternalDecision,
) -> Result<(), ExternalPlanError> {
    writer.write_all(&ordinal.to_be_bytes())?;
    writer.write_all(&encode_external_decision_payload(&decision))?;
    Ok(())
}

fn read_external_duplicate_decision(
    reader: &mut impl IoRead,
) -> Result<Option<(u64, ExternalDecision)>, std::io::Error> {
    let mut ordinal_bytes = [0_u8; 8];
    if reader.read(&mut ordinal_bytes[..1])? == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut ordinal_bytes[1..])?;
    let mut payload = [0_u8; EXTERNAL_DECISION_PAYLOAD_BYTES];
    reader.read_exact(&mut payload)?;
    let decision = decode_external_decision_payload(&payload)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    Ok(Some((u64::from_be_bytes(ordinal_bytes), decision)))
}

fn write_external_plan_records_bitset(
    reader: &mut bam::Reader,
    bitset: &DecisionBitset,
    ordinal: &mut u64,
    config: &MarkDuplicatesConfig,
    program_groups: &ProgramGroups,
    writer: &mut bam::Writer,
) -> Result<(), MarkDuplicatesError> {
    let mut record = bam::Record::new();
    while let Some(result) = reader.read(&mut record) {
        result?;
        let (is_duplicate, is_optical_duplicate) = bitset.get(*ordinal);
        let mut flags = record.flags() & !DUPLICATE_FLAG;
        if is_duplicate {
            flags |= DUPLICATE_FLAG;
        }
        if record.flags() != flags {
            record.set_flags(flags);
        }
        write_bam_record(
            &mut record,
            is_optical_duplicate,
            config,
            program_groups,
            writer,
        )?;
        *ordinal = (*ordinal)
            .checked_add(1)
            .ok_or(MarkDuplicatesError::TooManyRecords)?;
    }
    Ok(())
}

fn write_external_plan_records(
    reader: &mut bam::Reader,
    decisions: &mut impl IoRead,
    ordinal: &mut u64,
    next_duplicate: &mut Option<(u64, ExternalDecision)>,
    config: &MarkDuplicatesConfig,
    program_groups: &ProgramGroups,
    writer: &mut bam::Writer,
) -> Result<(), MarkDuplicatesError> {
    let mut record = bam::Record::new();
    while let Some(result) = reader.read(&mut record) {
        result?;
        let mut flags = record.flags() & !DUPLICATE_FLAG;
        let mut is_optical_duplicate = false;
        if let Some((duplicate_ordinal, decision)) = *next_duplicate {
            if duplicate_ordinal < *ordinal {
                return Err(ExternalPlanError::DecisionOrdinalsNotMonotonic.into());
            }
            if duplicate_ordinal == *ordinal {
                if decision.flags & EXTERNAL_DECISION_DUPLICATE != 0 {
                    flags |= DUPLICATE_FLAG;
                    is_optical_duplicate = decision.flags & EXTERNAL_DECISION_OPTICAL != 0;
                }
                if config.tag_duplicate_set_members
                    && !config.remove_duplicates
                    && let (Some(size), Some(index)) =
                        (decision.duplicate_set_size, decision.duplicate_set_index)
                {
                    replace_i32_aux(&mut record, b"DS", size)?;
                    replace_i32_aux(&mut record, b"DI", index)?;
                }
                *next_duplicate = read_external_duplicate_decision(decisions)?;
            }
        }
        if record.flags() != flags {
            record.set_flags(flags);
        }
        write_bam_record(
            &mut record,
            is_optical_duplicate,
            config,
            program_groups,
            writer,
        )?;
        *ordinal = (*ordinal)
            .checked_add(1)
            .ok_or(MarkDuplicatesError::TooManyRecords)?;
    }
    Ok(())
}

fn try_run_single_bam_compact_plan(
    config: &MarkDuplicatesConfig,
) -> Result<Option<MarkDuplicatesSummary>, MarkDuplicatesError> {
    if config.inputs.len() != 1 {
        return Ok(None);
    }

    let first_input = &config.inputs[0];
    let mut reader = open_markdup_reader(config, first_input)?;
    let mut library_registry = LibraryRegistry::new();
    let first_library_lookup = library_lookup(reader.header(), &mut library_registry)?;
    let library = library_registry
        .summary(first_library_lookup.first_library_id)
        .library
        .clone();
    let mut header = bam::Header::from_template(reader.header());
    let mut records = Vec::new();
    let mut read_ends = Vec::new();
    let mut eligible_indices = Vec::new();
    let mut barcode_registry = BarcodeRegistry::default();
    let mut program_groups_seen = ProgramGroupsSeen::default();
    let mut summary = MarkDuplicatesSummary {
        library,
        unpaired_reads_examined: 0,
        read_pairs_examined: 0,
        paired_records_examined: 0,
        secondary_or_supplementary_records: 0,
        unpaired_duplicate_records: 0,
        duplicate_pair_records: 0,
        read_pair_optical_duplicates: 0,
        unmapped_records: 0,
        duplicate_set_histogram: BTreeMap::new(),
    };

    {
        let mut read_state = BamRecordReadState {
            records: &mut records,
            read_ends: &mut read_ends,
            eligible_indices: &mut eligible_indices,
            barcode_registry: &mut barcode_registry,
            config,
            summary: &mut summary,
            compact_plan: true,
            program_groups_seen: &mut program_groups_seen,
            memory_budget: in_memory_plan_budget_bytes(),
        };
        read_state.read(&mut reader, &first_library_lookup, &mut library_registry)?;
    }

    let optical_duplicate_records = mark_duplicate_plan(
        &mut records,
        &mut read_ends,
        &eligible_indices,
        &mut barcode_registry,
        &mut summary,
        &mut library_registry,
        config,
    )?;
    drop(reader);

    let program_groups = chain_program_groups(&mut header, &program_groups_seen, config);
    append_config_comments(&mut header, config);
    let mut writer = open_markdup_writer(config, &config.output, &header)?;
    let mut replay_reader = open_markdup_reader_pipelined(config, first_input)?;
    write_compact_plan_records(
        &mut replay_reader,
        &records,
        &optical_duplicate_records,
        config,
        &program_groups,
        &mut writer,
    )?;
    drop(writer);

    finish_markdup_output(config, &library_registry)?;
    Ok(Some(summary))
}

fn mark_duplicate_plan(
    records: &mut [bam::Record],
    read_ends: &mut [ReadEndMetadata],
    eligible_indices: &[usize],
    barcode_registry: &mut BarcodeRegistry,
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
    config: &MarkDuplicatesConfig,
) -> Result<Vec<bool>, MarkDuplicatesError> {
    let duplicate_groups =
        duplicate_groups(records, read_ends, eligible_indices, barcode_registry)?;
    let mut optical_duplicate_records = vec![false; records.len()];
    let track_duplicate_set_histogram = tracks_duplicate_set_histogram(config);
    let read_name_parser = ReadNameLocationParser::from_config(config)?;

    for group in duplicate_groups.values() {
        if group.len() < 2 {
            continue;
        }
        let paired_set_size = paired_duplicate_set_size(group, records);
        if !has_multiple_read_names(group, records) {
            if let Some(set_size) = paired_set_size {
                add_duplicate_set(summary, set_size, Some(set_size));
                if let Some(index) = group.first() {
                    add_duplicate_set(
                        library_registry.summary_mut(read_ends[*index].library_id),
                        set_size,
                        Some(set_size),
                    );
                }
            }
            continue;
        }

        let Some(representative_index) =
            best_duplicate_representative_index(group, records, read_ends, &read_name_parser)
        else {
            continue;
        };
        let representative_name = records[representative_index].qname().to_vec();
        let optical_duplicates = optical_duplicate_record_indices(
            group,
            records,
            representative_name.as_slice(),
            &read_name_parser,
            config.optical_duplicate_pixel_distance,
        );
        if let Some(set_size) = paired_set_size {
            let optical_names = u64::try_from(optical_duplicates.read_names).unwrap_or(u64::MAX);
            let non_optical_size = (optical_names < set_size).then_some(set_size - optical_names);
            if track_duplicate_set_histogram {
                add_duplicate_set(summary, set_size, non_optical_size);
                if let Some(index) = group.first() {
                    let library_summary =
                        library_registry.summary_mut(read_ends[*index].library_id);
                    add_duplicate_set(library_summary, set_size, non_optical_size);
                }
            }
        }
        summary.read_pair_optical_duplicates += optical_duplicates.read_names as u64;
        if let Some(index) = group.first() {
            library_registry
                .summary_mut(read_ends[*index].library_id)
                .read_pair_optical_duplicates += optical_duplicates.read_names as u64;
        }
        for index in optical_duplicates.record_indices {
            optical_duplicate_records[index] = true;
        }
        if config.tag_duplicate_set_members && !config.remove_duplicates {
            add_duplicate_set_member_tags(group, records, representative_name.as_slice())?;
        }

        for index in group.iter().copied() {
            if records[index].qname() == representative_name.as_slice() {
                continue;
            }
            let flag = records[index].flags();
            if duplicate_candidate_is_pair(flag) {
                summary.duplicate_pair_records += 1;
                library_registry
                    .summary_mut(read_ends[index].library_id)
                    .duplicate_pair_records += 1;
            } else {
                summary.unpaired_duplicate_records += 1;
                library_registry
                    .summary_mut(read_ends[index].library_id)
                    .unpaired_duplicate_records += 1;
            }
            records[index].set_flags(flag | DUPLICATE_FLAG);
        }
    }
    mark_fragment_duplicate_groups(
        records,
        read_ends,
        eligible_indices,
        summary,
        library_registry,
        &read_name_parser,
    );
    Ok(optical_duplicate_records)
}

fn write_compact_plan_records(
    reader: &mut bam::Reader,
    plan_records: &[bam::Record],
    optical_duplicate_records: &[bool],
    config: &MarkDuplicatesConfig,
    program_groups: &ProgramGroups,
    writer: &mut bam::Writer,
) -> Result<(), MarkDuplicatesError> {
    let mut record_count = 0usize;
    let mut record = bam::Record::new();
    while let Some(result) = reader.read(&mut record) {
        result?;
        let plan = plan_records
            .get(record_count)
            .ok_or(MarkDuplicatesError::ReplayReadMoreThanCompactPlan)?;
        record.set_flags(plan.flags());
        if config.tag_duplicate_set_members && !config.remove_duplicates {
            copy_duplicate_set_member_tags(plan, &mut record)?;
        }
        let optical_duplicate = optical_duplicate_records
            .get(record_count)
            .copied()
            .ok_or(MarkDuplicatesError::MissingOpticalDuplicateDecision)?;
        write_bam_record(
            &mut record,
            optical_duplicate,
            config,
            program_groups,
            writer,
        )?;
        record_count += 1;
    }
    if record_count != plan_records.len() {
        return Err(MarkDuplicatesError::ReplayReadFewerThanCompactPlan);
    }
    Ok(())
}

fn try_run_small_single_bam_compact_plan(
    config: &MarkDuplicatesConfig,
) -> Result<Option<MarkDuplicatesSummary>, MarkDuplicatesError> {
    if config.inputs.len() != 1 {
        return Ok(None);
    }
    if fs::metadata(&config.inputs[0])
        .ok()
        .is_none_or(|meta| meta.len() > SMALL_SINGLE_BAM_FAST_BYTES)
    {
        return Ok(None);
    }

    let mut reader = open_markdup_reader(config, &config.inputs[0])?;
    if !matches!(
        detect_input_order_mode(reader.header(), config),
        InputOrderMode::Coordinate
    ) {
        return Ok(None);
    }
    if read_group_ids(reader.header()).len() > 1 {
        return Ok(None);
    }
    let mut record = bam::Record::new();
    let mut record_index = 0_usize;
    while let Some(result) = reader.read(&mut record) {
        result?;
        if record_index >= COMPACT_MARKDUP_MAX_RECORDS {
            return Ok(None);
        }
        record_index += 1;
    }

    try_run_single_bam_compact_plan(config)
}

fn copy_duplicate_set_member_tags(
    plan: &bam::Record,
    record: &mut bam::Record,
) -> Result<(), MarkDuplicatesError> {
    for tag in [b"DS".as_slice(), b"DI".as_slice()] {
        let Ok(Aux::I32(value)) = plan.aux(tag) else {
            continue;
        };
        if record.aux(tag).is_ok() {
            record.remove_aux(tag)?;
        }
        record.push_aux(tag, Aux::I32(value))?;
    }
    Ok(())
}

fn finish_markdup_output(
    config: &MarkDuplicatesConfig,
    library_registry: &LibraryRegistry,
) -> Result<(), MarkDuplicatesError> {
    finish_markdup_output_with_md5(config, library_registry, true)
}

fn finish_markdup_output_with_md5(
    config: &MarkDuplicatesConfig,
    library_registry: &LibraryRegistry,
    write_md5: bool,
) -> Result<(), MarkDuplicatesError> {
    let mut library_summaries = library_registry.summary_refs();
    library_summaries.sort_by(|left, right| left.library.cmp(&right.library));
    fs::write(
        &config.metrics_file,
        metrics_text_for_libraries(library_summaries),
    )?;
    if write_md5 && config.create_md5_file {
        write_md5_sidecar(&config.output)?;
    }
    if config.create_index {
        index::build(
            &config.output,
            Some(&picard_bai_path(&config.output)),
            index::Type::Bai,
            turbo_picard_core::bgzf_threads::htslib_worker_threads(),
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[derive(Debug)]
struct FastPairRecord {
    library_id: LibraryId,
    reference_id: i32,
    position: i64,
    mate_reference_id: i32,
    mate_position: i64,
    template_length: i64,
    barcode: Option<Vec<u8>>,
}

#[cfg(test)]
fn try_run_single_bam_no_duplicate_fast_path(
    config: &MarkDuplicatesConfig,
) -> Result<Option<MarkDuplicatesSummary>, MarkDuplicatesError> {
    if config.add_pg_tag_to_reads {
        return Ok(None);
    }
    if config.inputs.len() != 1
        || config.tag_duplicate_set_members
        || config.barcode_tag.is_some()
        || config.read_one_barcode_tag.is_some()
        || config.read_two_barcode_tag.is_some()
    {
        return Ok(None);
    }

    let mut reader = open_markdup_reader(config, &config.input)?;
    if read_group_ids(reader.header()).len() > 1 {
        return Ok(None);
    }
    let mut library_registry = LibraryRegistry::new();
    let library_lookup = library_lookup(reader.header(), &mut library_registry)?;
    let library = library_registry
        .summary(library_lookup.first_library_id)
        .library
        .clone();
    let mut summary = MarkDuplicatesSummary {
        library,
        unpaired_reads_examined: 0,
        read_pairs_examined: 0,
        paired_records_examined: 0,
        secondary_or_supplementary_records: 0,
        unpaired_duplicate_records: 0,
        duplicate_pair_records: 0,
        read_pair_optical_duplicates: 0,
        unmapped_records: 0,
        duplicate_set_histogram: BTreeMap::new(),
    };
    let mut seen_single_keys = HashMap::<BamDuplicateKey, Vec<u8>>::default();
    let mut last_pair_key = None::<(BamDuplicateKey, Vec<u8>)>;
    let mut adjacent_pending_pair = None::<(Vec<u8>, FastPairRecord)>;
    let mut pending_pairs = HashMap::<Vec<u8>, FastPairRecord>::default();
    let copy_input_on_success = can_copy_input_without_rewrite(config);
    let temp_output = (!copy_input_on_success).then(|| temp_hts_output_path(&config.output));
    let program_groups = ProgramGroups::default();
    let mut writer = if let Some(temp_output) = temp_output.as_deref() {
        let header = bam::Header::from_template(reader.header());
        let writer = open_markdup_writer(config, temp_output, &header)?;
        Some(writer)
    } else {
        None
    };
    let mut should_fallback = false;

    for (record_index, result) in reader.records().enumerate() {
        let mut record = result?;
        if record_index >= COMPACT_MARKDUP_MAX_RECORDS {
            should_fallback = true;
            break;
        }
        let flag = record.flags();
        if flag & DUPLICATE_FLAG != 0 {
            should_fallback = true;
            break;
        }
        let library_id = record_library_id(&record, &library_lookup);

        if flag & UNMAPPED_FLAG != 0 {
            summary.unmapped_records += 1;
            library_registry.summary_mut(library_id).unmapped_records += 1;
            if let Some(writer) = writer.as_mut() {
                write_bam_record(&mut record, false, config, &program_groups, writer)?;
            }
            continue;
        }
        if flag & SECONDARY_OR_SUPPLEMENTARY_FLAGS != 0 {
            summary.secondary_or_supplementary_records += 1;
            library_registry
                .summary_mut(library_id)
                .secondary_or_supplementary_records += 1;
            if let Some(writer) = writer.as_mut() {
                write_bam_record(&mut record, false, config, &program_groups, writer)?;
            }
            continue;
        }

        let is_pair = duplicate_candidate_is_pair(flag);
        if (is_pair && summary.unpaired_reads_examined > 0)
            || (!is_pair && summary.paired_records_examined > 0)
        {
            should_fallback = true;
            break;
        }
        if is_pair {
            summary.paired_records_examined += 1;
            library_registry
                .summary_mut(library_id)
                .paired_records_examined += 1;
            if flag & FIRST_IN_PAIR_FLAG != 0 {
                summary.read_pairs_examined += 1;
                library_registry.summary_mut(library_id).read_pairs_examined += 1;
            }
            let qname = record.qname();
            let current = fast_pair_record(&record, library_id, config);
            if let Some((pending_qname, first)) = adjacent_pending_pair.take() {
                if pending_qname.as_slice() == qname {
                    if fast_pair_key_requires_fallback(&mut last_pair_key, &first, &current, qname)
                    {
                        should_fallback = true;
                        break;
                    }
                    add_duplicate_set(&mut summary, 1, Some(1));
                    add_duplicate_set(library_registry.summary_mut(library_id), 1, Some(1));
                } else {
                    pending_pairs.insert(pending_qname, first);
                    if let Some(first) = pending_pairs.remove(qname) {
                        if fast_pair_key_requires_fallback(
                            &mut last_pair_key,
                            &first,
                            &current,
                            qname,
                        ) {
                            should_fallback = true;
                            break;
                        }
                        add_duplicate_set(&mut summary, 1, Some(1));
                        add_duplicate_set(library_registry.summary_mut(library_id), 1, Some(1));
                    } else {
                        adjacent_pending_pair = Some((qname.to_vec(), current));
                    }
                }
            } else if let Some(first) = pending_pairs.remove(qname) {
                if fast_pair_key_requires_fallback(&mut last_pair_key, &first, &current, qname) {
                    should_fallback = true;
                    break;
                }
                add_duplicate_set(&mut summary, 1, Some(1));
                add_duplicate_set(library_registry.summary_mut(library_id), 1, Some(1));
            } else {
                adjacent_pending_pair = Some((qname.to_vec(), current));
            }
        } else {
            summary.unpaired_reads_examined += 1;
            library_registry
                .summary_mut(library_id)
                .unpaired_reads_examined += 1;
            let key = single_duplicate_key_bam(
                &record,
                library_id,
                bam_barcode(&record, config).as_deref(),
            );
            if duplicate_key_seen_with_different_name(&mut seen_single_keys, key, record.qname()) {
                should_fallback = true;
                break;
            }
        }
        if let Some(writer) = writer.as_mut() {
            write_bam_record(&mut record, false, config, &program_groups, writer)?;
        }
    }

    if !should_fallback && let Some((qname, record)) = adjacent_pending_pair {
        let key = fast_single_duplicate_key(&record);
        if duplicate_key_seen_with_different_name(&mut seen_single_keys, key, &qname) {
            should_fallback = true;
        }
    }

    if !should_fallback {
        for (qname, record) in pending_pairs {
            let key = fast_single_duplicate_key(&record);
            if duplicate_key_seen_with_different_name(&mut seen_single_keys, key, &qname) {
                should_fallback = true;
                break;
            }
        }
    }

    drop(writer);
    if should_fallback {
        if let Some(temp_output) = temp_output.as_deref() {
            let _ = fs::remove_file(temp_output);
        }
        return Ok(None);
    }
    if Path::new(&config.output).exists() {
        fs::remove_file(&config.output)?;
    }
    if copy_input_on_success {
        hts_io::copy_alignment(&config.input, &config.output, config.create_md5_file)?;
    } else if let Some(temp_output) = temp_output.as_deref() {
        fs::rename(temp_output, &config.output)?;
    }
    let mut library_summaries = library_registry.summary_refs();
    library_summaries.sort_by(|left, right| left.library.cmp(&right.library));
    fs::write(
        &config.metrics_file,
        metrics_text_for_libraries(library_summaries),
    )?;
    if config.create_md5_file && !copy_input_on_success {
        write_md5_sidecar(&config.output)?;
    }
    if config.create_index {
        index::build(
            &config.output,
            Some(&picard_bai_path(&config.output)),
            index::Type::Bai,
            turbo_picard_core::bgzf_threads::htslib_worker_threads(),
        )?;
    }
    Ok(Some(summary))
}

#[cfg(test)]
fn fast_pair_key_requires_fallback(
    last_pair_key: &mut Option<(BamDuplicateKey, Vec<u8>)>,
    first: &FastPairRecord,
    current: &FastPairRecord,
    qname: &[u8],
) -> bool {
    let barcode = first.barcode.clone().or_else(|| current.barcode.clone());
    let key = fast_pair_duplicate_key(first, current, barcode);
    !matches!(
        ordered_duplicate_key_state(last_pair_key, key, qname),
        DuplicateKeyState::Unique
    )
}

#[cfg(test)]
fn temp_hts_output_path(output: &str) -> String {
    let extension = hts_io::path_extension_lower(output).unwrap_or_else(|| "bam".to_string());
    format!("{}.tmp.{}.{}", output, std::process::id(), extension)
}

fn can_copy_input_without_rewrite(config: &MarkDuplicatesConfig) -> bool {
    config.inputs.len() == 1
        && !config.add_pg_tag_to_reads
        && !config.clear_dt
        && config.comments.is_empty()
        && config.compression_level.is_none()
        && hts_io::path_format(&config.input) == hts_io::path_format(&config.output)
        && hts_io::path_format(&config.input) == Some(bam::Format::Bam)
        && !hts_io::same_path(Path::new(&config.input), Path::new(&config.output))
}

#[cfg(test)]
enum DuplicateKeyState {
    Unique,
    Duplicate,
    OutOfOrder,
}

#[cfg(test)]
fn ordered_duplicate_key_state(
    last_key_and_name: &mut Option<(BamDuplicateKey, Vec<u8>)>,
    key: BamDuplicateKey,
    qname: &[u8],
) -> DuplicateKeyState {
    let Some((last_key, last_qname)) = last_key_and_name else {
        *last_key_and_name = Some((key, qname.to_vec()));
        return DuplicateKeyState::Unique;
    };

    match key.cmp(last_key) {
        Ordering::Greater => {
            *last_key = key;
            last_qname.clear();
            last_qname.extend_from_slice(qname);
            DuplicateKeyState::Unique
        }
        Ordering::Equal if last_qname.as_slice() != qname => DuplicateKeyState::Duplicate,
        Ordering::Equal | Ordering::Less => DuplicateKeyState::OutOfOrder,
    }
}

#[cfg(test)]
fn duplicate_key_seen_with_different_name(
    seen_keys: &mut HashMap<BamDuplicateKey, Vec<u8>>,
    key: BamDuplicateKey,
    qname: &[u8],
) -> bool {
    if let Some(existing_qname) = seen_keys.get(&key) {
        return existing_qname.as_slice() != qname;
    }
    seen_keys.insert(key, qname.to_vec());
    false
}

#[cfg(test)]
fn fast_pair_record(
    record: &bam::Record,
    library_id: LibraryId,
    config: &MarkDuplicatesConfig,
) -> FastPairRecord {
    FastPairRecord {
        library_id,
        reference_id: record.tid(),
        position: unclipped_record_position(record),
        mate_reference_id: record.mtid(),
        mate_position: record.mpos(),
        template_length: record.insert_size(),
        barcode: bam_barcode(record, config),
    }
}

#[cfg(test)]
fn fast_pair_duplicate_key(
    first: &FastPairRecord,
    second: &FastPairRecord,
    barcode: Option<Vec<u8>>,
) -> BamDuplicateKey {
    let (left, right) =
        if (first.reference_id, first.position) <= (second.reference_id, second.position) {
            (first, second)
        } else {
            (second, first)
        };

    BamDuplicateKey {
        library_id: first.library_id,
        reference_id: left.reference_id,
        position: left.position,
        mate_reference_id: right.reference_id,
        mate_position: right.position,
        template_length: first
            .template_length
            .abs()
            .max(second.template_length.abs()),
        reverse_strand: false,
        barcode,
    }
}

#[cfg(test)]
fn fast_single_duplicate_key(record: &FastPairRecord) -> BamDuplicateKey {
    BamDuplicateKey {
        library_id: record.library_id,
        reference_id: record.reference_id,
        position: record.position,
        mate_reference_id: record.mate_reference_id,
        mate_position: record.mate_position,
        template_length: record.template_length,
        reverse_strand: false,
        barcode: record.barcode.clone(),
    }
}

struct BamRecordReadState<'a> {
    records: &'a mut Vec<bam::Record>,
    read_ends: &'a mut Vec<ReadEndMetadata>,
    eligible_indices: &'a mut Vec<usize>,
    barcode_registry: &'a mut BarcodeRegistry,
    config: &'a MarkDuplicatesConfig,
    summary: &'a mut MarkDuplicatesSummary,
    compact_plan: bool,
    program_groups_seen: &'a mut ProgramGroupsSeen,
    memory_budget: u64,
}

impl BamRecordReadState<'_> {
    fn read<R: Read>(
        &mut self,
        reader: &mut R,
        library_lookup: &LibraryLookup,
        library_registry: &mut LibraryRegistry,
    ) -> Result<(), MarkDuplicatesError> {
        for result in reader.records() {
            let mut record = result?;
            self.program_groups_seen.observe(&record);
            let flag = record.flags() & !DUPLICATE_FLAG;
            if record.flags() != flag {
                record.set_flags(flag);
            }
            let library_id = record_library_id(&record, library_lookup);
            let record_index = self.records.len();

            if flag & UNMAPPED_FLAG != 0 {
                self.summary.unmapped_records += 1;
                library_registry.summary_mut(library_id).unmapped_records += 1;
                self.read_ends.push(ReadEndMetadata {
                    library_id,
                    unclipped_position: 0,
                    quality_score: UNCOMPUTED_QUALITY_SCORE,
                    barcode_id: None,
                });
                self.store_record(record)?;
                continue;
            }
            if flag & SECONDARY_OR_SUPPLEMENTARY_FLAGS != 0 {
                self.summary.secondary_or_supplementary_records += 1;
                library_registry
                    .summary_mut(library_id)
                    .secondary_or_supplementary_records += 1;
                self.read_ends.push(ReadEndMetadata {
                    library_id,
                    unclipped_position: 0,
                    quality_score: UNCOMPUTED_QUALITY_SCORE,
                    barcode_id: None,
                });
                self.store_record(record)?;
                continue;
            }

            if duplicate_candidate_is_pair(flag) {
                self.summary.paired_records_examined += 1;
                library_registry
                    .summary_mut(library_id)
                    .paired_records_examined += 1;
                if flag & FIRST_IN_PAIR_FLAG != 0 {
                    self.summary.read_pairs_examined += 1;
                    library_registry.summary_mut(library_id).read_pairs_examined += 1;
                }
            } else {
                self.summary.unpaired_reads_examined += 1;
                library_registry
                    .summary_mut(library_id)
                    .unpaired_reads_examined += 1;
            }
            let read_end = ReadEndMetadata {
                library_id,
                unclipped_position: unclipped_record_position(&record),
                quality_score: quality_score(&record),
                barcode_id: self
                    .barcode_registry
                    .intern_values(external_barcode_values(&record, self.config))?,
            };
            self.eligible_indices.push(record_index);
            self.read_ends.push(read_end);
            self.store_record(record)?;
        }

        Ok(())
    }

    fn store_record(&mut self, record: bam::Record) -> Result<(), MarkDuplicatesError> {
        let stored_record = if self.compact_plan {
            compact_plan_record(&record)
        } else {
            record
        };
        self.records.push(stored_record);
        if self
            .records
            .len()
            .is_multiple_of(RESIDENT_CHECK_INTERVAL_RECORDS)
        {
            check_in_memory_budget(process_resident_bytes(), self.memory_budget)?;
        }
        Ok(())
    }
}

fn compact_plan_record(record: &bam::Record) -> bam::Record {
    let mut compact = bam::Record::new();
    compact.set(record.qname(), None, &[], &[]);
    compact.set_tid(record.tid());
    compact.set_pos(record.pos());
    compact.set_mapq(record.mapq());
    compact.set_flags(record.flags());
    compact.set_mtid(record.mtid());
    compact.set_mpos(record.mpos());
    compact.set_insert_size(record.insert_size());
    if let Ok(rg) = record.aux(b"RG") {
        let _ = compact.push_aux(b"RG", rg);
    }
    compact
}

fn compare_bam_output_order(left: &bam::Record, right: &bam::Record) -> Ordering {
    bounded_plan::coordinate_key(left.tid(), left.pos())
        .cmp(&bounded_plan::coordinate_key(right.tid(), right.pos()))
        .then_with(|| left.qname().cmp(right.qname()))
        .then_with(|| left.flags().cmp(&right.flags()))
}

fn write_bam_records(
    records: impl IntoIterator<Item = (bam::Record, bool)>,
    config: &MarkDuplicatesConfig,
    program_groups: &ProgramGroups,
    writer: &mut bam::Writer,
) -> Result<(), MarkDuplicatesError> {
    for (mut record, is_optical_duplicate) in records {
        write_bam_record(
            &mut record,
            is_optical_duplicate,
            config,
            program_groups,
            writer,
        )?;
    }
    Ok(())
}

fn write_bam_record(
    record: &mut bam::Record,
    is_optical_duplicate: bool,
    config: &MarkDuplicatesConfig,
    program_groups: &ProgramGroups,
    writer: &mut bam::Writer,
) -> Result<(), MarkDuplicatesError> {
    let flags = record.flags();
    let is_duplicate = flags & DUPLICATE_FLAG != 0;
    if (config.remove_duplicates && is_duplicate)
        || (config.remove_sequencing_duplicates && is_optical_duplicate)
    {
        return Ok(());
    }
    if config.clear_dt {
        clear_duplicate_type_tag(record)?;
    }
    if let Some(duplicate_type) = duplicate_type_tag(config, flags, is_optical_duplicate) {
        if !config.clear_dt && record.aux(b"DT").is_ok() {
            record.remove_aux(b"DT")?;
        }
        record.push_aux(b"DT", Aux::String(duplicate_type))?;
    }
    if config.add_pg_tag_to_reads {
        program_groups.retag(record)?;
    }
    writer.write(record)?;
    Ok(())
}

fn clear_duplicate_type_tag(record: &mut bam::Record) -> Result<(), MarkDuplicatesError> {
    if record.aux(b"DT").is_ok() {
        record.remove_aux(b"DT")?;
    }
    Ok(())
}

fn duplicate_type_tag(
    config: &MarkDuplicatesConfig,
    flags: u16,
    is_optical_duplicate: bool,
) -> Option<&str> {
    if flags & DUPLICATE_FLAG == 0 {
        return None;
    }
    if is_optical_duplicate {
        return match config.tagging_policy.as_deref() {
            Some("All" | "OpticalOnly") => Some("SQ"),
            _ => None,
        };
    }
    if config.tagging_policy.as_deref() == Some("All") {
        Some("LB")
    } else {
        None
    }
}

struct OpticalDuplicateRecords {
    read_names: usize,
    record_indices: Vec<usize>,
}

#[derive(Debug)]
enum ReadNameLocationParser {
    Disabled,
    Default,
    Custom(Regex),
}

impl ReadNameLocationParser {
    fn from_config(config: &MarkDuplicatesConfig) -> Result<Self, MarkDuplicatesError> {
        match config.read_name_regex.as_deref() {
            Some("null") => Ok(Self::Disabled),
            Some(pattern) => Regex::new(&format!("^(?:{pattern})$"))
                .map(Self::Custom)
                .map_err(MarkDuplicatesError::InvalidReadNameRegex),
            None => Ok(Self::Default),
        }
    }

    fn coordinates(&self, name: &[u8]) -> Option<(i64, i64, i64)> {
        self.parsed_coordinates(name)
            .map(|(tile, x, y)| (java_short(tile), java_short(x), java_short(y)))
    }

    pub(crate) fn coordinates_i16(&self, name: &[u8]) -> Option<(i16, i16, i16)> {
        let (tile, x, y) = self.coordinates(name)?;
        Some((
            i16::try_from(tile).ok()?,
            i16::try_from(x).ok()?,
            i16::try_from(y).ok()?,
        ))
    }

    fn parsed_coordinates(&self, name: &[u8]) -> Option<(i64, i64, i64)> {
        let text = std::str::from_utf8(name).ok()?;
        match self {
            Self::Disabled => None,
            Self::Default => parse_default_read_coordinates(text),
            Self::Custom(regex) => {
                let captures = regex.captures(text)?;
                let whole = captures.get(0)?;
                if whole.start() != 0 || whole.end() != text.len() {
                    return None;
                }
                let tile: i32 = captures.get(1)?.as_str().parse().ok()?;
                let x: i32 = captures.get(2)?.as_str().parse().ok()?;
                let y: i32 = captures.get(3)?.as_str().parse().ok()?;
                Some((i64::from(tile), i64::from(x), i64::from(y)))
            }
        }
    }
}

fn java_short(value: i64) -> i64 {
    value.wrapping_add(32_768).rem_euclid(65_536) - 32_768
}

fn optical_duplicate_record_indices(
    group: &[usize],
    records: &[bam::Record],
    representative_name: &[u8],
    read_name_parser: &ReadNameLocationParser,
    optical_duplicate_pixel_distance: Option<u32>,
) -> OpticalDuplicateRecords {
    let mut order = Vec::<&[u8]>::new();
    let mut by_name = HashMap::<&[u8], Vec<usize>>::default();
    for index in group.iter().copied() {
        let name = records[index].qname();
        let entry = by_name.entry(name).or_insert_with(|| {
            order.push(name);
            Vec::new()
        });
        entry.push(index);
    }
    let mut reads = Vec::with_capacity(order.len());
    for name in order {
        let Some(indices) = by_name.get(name) else {
            continue;
        };
        let first_idx = indices[0];
        let orientation = if let Some(&second_idx) = indices.get(1) {
            optical_orientation_pair(records[first_idx].flags(), records[second_idx].flags())
        } else {
            optical_orientation(records[first_idx].flags())
        };
        reads.push(OpticalRead {
            name: name.to_vec(),
            orientation,
            location: read_location_for_record(&records[first_idx], read_name_parser),
        });
    }

    let optical_names = find_optical_duplicate_names(
        &reads,
        representative_name,
        i64::from(optical_duplicate_pixel_distance.unwrap_or(100)),
    );
    let record_indices = group
        .iter()
        .copied()
        .filter(|index| optical_names.contains(records[*index].qname()))
        .collect();
    OpticalDuplicateRecords {
        read_names: optical_names.len(),
        record_indices,
    }
}

fn tracks_duplicate_set_histogram(config: &MarkDuplicatesConfig) -> bool {
    config.read_name_regex.as_deref() != Some("null")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReadLocation {
    read_group: Option<Vec<u8>>,
    tile: i64,
    x: i64,
    y: i64,
}

impl ReadLocation {
    fn is_within(&self, other: &Self, pixel_distance: i64) -> bool {
        pixel_distance >= 0
            && self.read_group == other.read_group
            && self.tile == other.tile
            && self.x.abs_diff(other.x) <= pixel_distance.cast_unsigned()
            && self.y.abs_diff(other.y) <= pixel_distance.cast_unsigned()
    }
}

fn read_location_for_record(
    record: &bam::Record,
    read_name_parser: &ReadNameLocationParser,
) -> Option<ReadLocation> {
    let (tile, x, y) = read_name_parser.coordinates(record.qname())?;
    Some(ReadLocation {
        read_group: record_read_group(record),
        tile,
        x,
        y,
    })
}

fn parse_default_read_coordinates(text: &str) -> Option<(i64, i64, i64)> {
    let mut fields = text.rsplit(':');
    let y = parse_numeric_prefix(fields.next()?)?;
    let x = parse_numeric_prefix(fields.next()?)?;
    let tile = parse_numeric_prefix(fields.next()?)?;
    match fields.count() {
        2 | 4 => Some((tile, x, y)),
        _ => None,
    }
}

fn parse_numeric_prefix(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    let mut end = 0_usize;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    if end == 0 {
        return None;
    }
    value[..end].parse::<i32>().ok().map(i64::from)
}

#[derive(Debug, Clone)]
struct OpticalRead {
    name: Vec<u8>,
    location: Option<ReadLocation>,
    orientation: Option<OpticalOrientation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpticalOrientation {
    ForwardForward,
    ForwardReverse,
    ReverseForward,
    ReverseReverse,
}

fn optical_orientation_pair(first_flags: u16, second_flags: u16) -> Option<OpticalOrientation> {
    if first_flags & 0x1 == 0 {
        return None;
    }
    let first_rev = first_flags & 0x10 != 0;
    let second_rev = second_flags & 0x10 != 0;
    let (r1_rev, r2_rev) = if first_flags & FIRST_IN_PAIR_FLAG != 0 {
        (first_rev, second_rev)
    } else if second_flags & FIRST_IN_PAIR_FLAG != 0 {
        (second_rev, first_rev)
    } else {
        (first_rev, second_rev)
    };
    Some(match (r1_rev, r2_rev) {
        (false, false) => OpticalOrientation::ForwardForward,
        (false, true) => OpticalOrientation::ForwardReverse,
        (true, false) => OpticalOrientation::ReverseForward,
        (true, true) => OpticalOrientation::ReverseReverse,
    })
}

fn optical_orientation(flags: u16) -> Option<OpticalOrientation> {
    if flags & 0x1 == 0 {
        return None;
    }
    let own_reverse = flags & 0x10 != 0;
    let mate_reverse = flags & 0x20 != 0;
    let (first_reverse, second_reverse) = if flags & 0x40 != 0 {
        (own_reverse, mate_reverse)
    } else {
        (mate_reverse, own_reverse)
    };
    Some(match (first_reverse, second_reverse) {
        (false, false) => OpticalOrientation::ForwardForward,
        (false, true) => OpticalOrientation::ForwardReverse,
        (true, false) => OpticalOrientation::ReverseForward,
        (true, true) => OpticalOrientation::ReverseReverse,
    })
}

const OPTICAL_GRAPH_MODE_MIN_READS: usize = 4;

fn find_optical_duplicate_names(
    reads: &[OpticalRead],
    representative_name: &[u8],
    pixel_distance: i64,
) -> HashSet<Vec<u8>> {
    let has = |wanted| reads.iter().any(|read| read.orientation == Some(wanted));
    if has(OpticalOrientation::ForwardReverse) && has(OpticalOrientation::ReverseForward) {
        let mut names = HashSet::default();
        for wanted in [
            OpticalOrientation::ForwardReverse,
            OpticalOrientation::ReverseForward,
        ] {
            let partition = reads
                .iter()
                .filter(|read| read.orientation == Some(wanted))
                .cloned()
                .collect::<Vec<_>>();
            names.extend(find_optical_duplicate_names_in_partition(
                &partition,
                representative_name,
                pixel_distance,
            ));
        }
        return names;
    }
    find_optical_duplicate_names_in_partition(reads, representative_name, pixel_distance)
}

fn find_optical_duplicate_names_in_partition(
    reads: &[OpticalRead],
    representative_name: &[u8],
    pixel_distance: i64,
) -> HashSet<Vec<u8>> {
    if reads.len() < 2 || reads.len() > DEFAULT_MAX_OPTICAL_DUPLICATE_SET_SIZE {
        return HashSet::default();
    }

    let keeper_index = reads
        .iter()
        .position(|read| read.name.as_slice() == representative_name && read.location.is_some());
    let mut flags = vec![false; reads.len()];

    if reads.len() < OPTICAL_GRAPH_MODE_MIN_READS {
        if let Some(keeper_index) = keeper_index {
            for (index, read) in reads.iter().enumerate() {
                flags[index] = reads[keeper_index]
                    .location
                    .as_ref()
                    .zip(read.location.as_ref())
                    .is_some_and(|(keeper, other)| {
                        keeper.is_within(other, pixel_distance) && index != keeper_index
                    });
            }
        }
        for index in 0..reads.len() {
            if Some(index) == keeper_index {
                continue;
            }
            for other_index in (index + 1)..reads.len() {
                if Some(other_index) == keeper_index || (flags[index] && flags[other_index]) {
                    continue;
                }
                let close = reads[index]
                    .location
                    .as_ref()
                    .zip(reads[other_index].location.as_ref())
                    .is_some_and(|(left, right)| left.is_within(right, pixel_distance));
                if close {
                    let optical_index = if flags[other_index] {
                        index
                    } else {
                        other_index
                    };
                    flags[optical_index] = true;
                }
            }
        }
    } else {
        let mut union_find = UnionFind::new(reads.len());
        let bucket_size = pixel_distance.max(1);
        let mut buckets = HashMap::<OpticalBucket, Vec<usize>>::default();
        for (index, read) in reads.iter().enumerate() {
            let Some(location) = read.location.as_ref() else {
                continue;
            };
            let bucket = optical_bucket(location, bucket_size);
            for delta_x in -1..=1 {
                for delta_y in -1..=1 {
                    let (Some(x), Some(y)) =
                        (bucket.x.checked_add(delta_x), bucket.y.checked_add(delta_y))
                    else {
                        continue;
                    };
                    let neighbour = OpticalBucket {
                        read_group: bucket.read_group.clone(),
                        tile: bucket.tile,
                        x,
                        y,
                    };
                    if let Some(indices) = buckets.get(&neighbour) {
                        for other_index in indices {
                            let close = reads[*other_index]
                                .location
                                .as_ref()
                                .is_some_and(|other| location.is_within(other, pixel_distance));
                            if close {
                                union_find.union(index, *other_index);
                            }
                        }
                    }
                }
            }
            buckets.entry(bucket).or_default().push(index);
        }

        let keeper_root = keeper_index.map(|index| union_find.find(index));
        let mut components = HashMap::<usize, Vec<usize>>::default();
        for (index, read) in reads.iter().enumerate() {
            if read.location.is_some() {
                let root = union_find.find(index);
                components.entry(root).or_default().push(index);
            }
        }
        for (root, indices) in components {
            let Some(representative) =
                keeper_index
                    .filter(|_| keeper_root == Some(root))
                    .or_else(|| {
                        indices.iter().copied().min_by_key(|index| {
                            reads[*index]
                                .location
                                .as_ref()
                                .map(|location| (location.x, location.y))
                        })
                    })
            else {
                continue;
            };
            for index in indices {
                if index != representative {
                    flags[index] = true;
                }
            }
        }
    }

    reads
        .iter()
        .enumerate()
        .filter(|(index, _)| flags[*index])
        .map(|(_, read)| read.name.clone())
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct OpticalBucket {
    read_group: Option<Vec<u8>>,
    tile: i64,
    x: i64,
    y: i64,
}

fn optical_bucket(location: &ReadLocation, bucket_size: i64) -> OpticalBucket {
    OpticalBucket {
        read_group: location.read_group.clone(),
        tile: location.tile,
        x: location.x.div_euclid(bucket_size),
        y: location.y.div_euclid(bucket_size),
    }
}

#[derive(Debug)]
struct UnionFind {
    parents: Vec<usize>,
    ranks: Vec<u8>,
}

impl UnionFind {
    fn new(size: usize) -> Self {
        Self {
            parents: (0..size).collect(),
            ranks: vec![0; size],
        }
    }

    fn find(&mut self, index: usize) -> usize {
        if self.parents[index] != index {
            let root = self.find(self.parents[index]);
            self.parents[index] = root;
        }
        self.parents[index]
    }

    fn union(&mut self, left: usize, right: usize) {
        let mut left_root = self.find(left);
        let mut right_root = self.find(right);
        if left_root == right_root {
            return;
        }
        if self.ranks[left_root] < self.ranks[right_root] {
            std::mem::swap(&mut left_root, &mut right_root);
        }
        self.parents[right_root] = left_root;
        if self.ranks[left_root] == self.ranks[right_root] {
            self.ranks[left_root] = self.ranks[left_root].saturating_add(1);
        }
    }
}

fn add_duplicate_set_member_tags(
    group: &[usize],
    records: &mut [bam::Record],
    representative_name: &[u8],
) -> Result<(), MarkDuplicatesError> {
    if !group
        .iter()
        .any(|index| duplicate_candidate_is_pair(records[*index].flags()))
    {
        return Ok(());
    }

    let mut member_names = HashSet::<&[u8]>::default();
    for index in group.iter().copied() {
        member_names.insert(records[index].qname());
    }
    if member_names.len() < 2 {
        return Ok(());
    }

    let rep_indices = group
        .iter()
        .copied()
        .filter(|index| records[*index].qname() == representative_name)
        .collect::<Vec<_>>();
    let duplicate_set_index = if rep_indices.len() == 2 {
        let a = rep_indices[0];
        let b = rep_indices[1];
        if codec::pair_first_is_left(
            records[a].tid(),
            unclipped_record_position(&records[a]),
            records[a].flags(),
            records[b].tid(),
            unclipped_record_position(&records[b]),
            records[b].flags(),
        ) {
            a
        } else {
            b
        }
    } else {
        rep_indices.into_iter().min().unwrap_or(group[0])
    };
    let duplicate_set_size = i32::try_from(member_names.len()).unwrap_or(i32::MAX);
    let duplicate_set_index = i32::try_from(duplicate_set_index).unwrap_or(i32::MAX);

    for index in group.iter().copied() {
        replace_i32_aux(&mut records[index], b"DS", duplicate_set_size)?;
        replace_i32_aux(&mut records[index], b"DI", duplicate_set_index)?;
    }

    Ok(())
}

fn replace_i32_aux(
    record: &mut bam::Record,
    tag: &[u8],
    value: i32,
) -> Result<(), MarkDuplicatesError> {
    if record.aux(tag).is_ok() {
        record.remove_aux(tag)?;
    }
    record.push_aux(tag, Aux::I32(value))?;
    Ok(())
}

const RESIDENT_CHECK_INTERVAL_RECORDS: usize = 1 << 16;
const IN_MEMORY_BYTES_PER_INPUT_BYTE: u64 = 6;

fn projected_in_memory_bytes(config: &MarkDuplicatesConfig) -> u64 {
    config
        .inputs
        .iter()
        .filter_map(|input| fs::metadata(input).ok())
        .map(|metadata| metadata.len())
        .fold(0_u64, u64::saturating_add)
        .saturating_mul(IN_MEMORY_BYTES_PER_INPUT_BYTE)
}
const PROC_PAGE_BYTES: u64 = 4096;

fn in_memory_plan_budget_bytes() -> u64 {
    fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| mem_available_bytes(&text))
        .map_or(u64::MAX, |available| {
            process_resident_bytes().saturating_add(available / 2)
        })
}

fn process_resident_bytes() -> u64 {
    fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|text| resident_bytes_from_statm(&text))
        .unwrap_or(0)
}

fn resident_bytes_from_statm(statm: &str) -> Option<u64> {
    statm
        .split_whitespace()
        .nth(1)?
        .parse::<u64>()
        .ok()?
        .checked_mul(PROC_PAGE_BYTES)
}

fn mem_available_bytes(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let kilobytes = line
            .strip_prefix("MemAvailable:")?
            .split_whitespace()
            .next()?;
        kilobytes.parse::<u64>().ok()?.checked_mul(1024)
    })
}

fn check_in_memory_budget(
    resident_bytes: u64,
    budget_bytes: u64,
) -> Result<(), MarkDuplicatesError> {
    if resident_bytes > budget_bytes {
        return Err(MarkDuplicatesError::InMemoryPlanTooLarge { budget_bytes });
    }
    Ok(())
}

fn program_version() -> String {
    format!("turbo-picard {}", env!("CARGO_PKG_VERSION"))
}

fn program_command_line() -> String {
    std::env::args().collect::<Vec<_>>().join(" ")
}

fn chain_program_groups(
    header: &mut bam::Header,
    seen: &ProgramGroupsSeen,
    config: &MarkDuplicatesConfig,
) -> ProgramGroups {
    if !config.add_pg_tag_to_reads {
        return ProgramGroups::default();
    }
    let Some(record_id) = config.program_record_id.as_deref() else {
        return ProgramGroups::default();
    };
    let program_name = config
        .program_group_name
        .as_deref()
        .unwrap_or(program_groups::PROGRAM_RECORD_ID);
    let version = config
        .program_group_version
        .clone()
        .unwrap_or_else(program_version);
    let command_line = config
        .program_group_command_line
        .clone()
        .unwrap_or_else(program_command_line);
    ProgramGroups::chain(
        header,
        seen,
        record_id,
        program_name,
        &version,
        &command_line,
    )
}

fn picard_bai_path(output: &str) -> String {
    Path::new(output)
        .with_extension("bai")
        .display()
        .to_string()
}

fn write_md5_sidecar(output: &str) -> Result<(), MarkDuplicatesError> {
    hts_io::write_md5_sidecar(output)?;
    Ok(())
}

fn validate_sam_fields(
    fields: &[String],
    flag: u16,
    line_number: usize,
) -> Result<(), MarkDuplicatesError> {
    let position = parse_sam_integer(&fields[3], "POS", line_number)?;
    parse_sam_integer(&fields[7], "MATE_POS", line_number)?;
    parse_sam_integer(&fields[8], "TLEN", line_number)?;
    if flag & UNMAPPED_FLAG == 0 {
        let position =
            position
                .checked_sub(1)
                .ok_or_else(|| MarkDuplicatesError::MalformedSam {
                    line_number,
                    reason: "invalid POS value".into(),
                })?;
        unclipped_five_prime_position(position, &fields[5], flag & 0x10 != 0, line_number)?;
    }
    Ok(())
}

fn parse_sam_integer(
    value: &str,
    field_name: &str,
    line_number: usize,
) -> Result<i64, MarkDuplicatesError> {
    value
        .parse::<i64>()
        .map_err(|_| MarkDuplicatesError::MalformedSam {
            line_number,
            reason: format!("invalid {field_name} value: {value}"),
        })
}

fn duplicate_groups(
    records: &[bam::Record],
    read_ends: &[ReadEndMetadata],
    eligible_indices: &[usize],
    barcode_registry: &mut BarcodeRegistry,
) -> Result<HashMap<ReadEndDuplicateKey, Vec<usize>>, MarkDuplicatesError> {
    let mut paired_by_name = HashMap::<(Option<Vec<u8>>, &[u8]), usize>::default();
    let mut duplicate_groups = HashMap::<ReadEndDuplicateKey, Vec<usize>>::default();

    for index in eligible_indices.iter().copied() {
        let record = &records[index];
        if duplicate_candidate_is_pair(record.flags()) {
            let key_pair = (record_read_group(record), record.qname());
            if let Some(first_index) = paired_by_name.remove(&key_pair) {
                let indices = [first_index, index];
                let barcode_id = barcode_registry.merge_pair(
                    read_ends[first_index].barcode_id,
                    records[first_index].flags(),
                    read_ends[index].barcode_id,
                    record.flags(),
                )?;
                let key = pair_duplicate_key(
                    &records[first_index],
                    record,
                    &read_ends[first_index],
                    &read_ends[index],
                    barcode_id,
                );
                duplicate_groups.entry(key).or_default().extend(indices);
            } else {
                paired_by_name.insert(key_pair, index);
            }
        }
    }

    Ok(duplicate_groups)
}

fn mark_fragment_duplicate_groups(
    records: &mut [bam::Record],
    read_ends: &mut [ReadEndMetadata],
    eligible_indices: &[usize],
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
    read_name_parser: &ReadNameLocationParser,
) {
    let mut fragment_groups = HashMap::<ReadEndDuplicateKey, Vec<usize>>::default();
    for index in eligible_indices.iter().copied() {
        let key = fragment_duplicate_key(&records[index], &read_ends[index]);
        fragment_groups.entry(key).or_default().push(index);
    }

    for group in fragment_groups.values() {
        if group.len() < 2 || !has_multiple_read_names(group, records) {
            continue;
        }

        let contains_complete_pair = group
            .iter()
            .any(|index| duplicate_candidate_is_pair(records[*index].flags()));
        if contains_complete_pair {
            for index in group.iter().copied() {
                if duplicate_candidate_is_pair(records[index].flags()) {
                    continue;
                }
                mark_unpaired_duplicate_record(
                    index,
                    records,
                    read_ends,
                    summary,
                    library_registry,
                );
            }
            continue;
        }

        let Some(representative_index) =
            best_duplicate_representative_index(group, records, read_ends, read_name_parser)
        else {
            continue;
        };
        let representative_name = records[representative_index].qname().to_vec();
        for index in group.iter().copied() {
            if records[index].qname() == representative_name.as_slice() {
                continue;
            }
            mark_unpaired_duplicate_record(index, records, read_ends, summary, library_registry);
        }
    }
}

fn mark_unpaired_duplicate_record(
    index: usize,
    records: &mut [bam::Record],
    read_ends: &[ReadEndMetadata],
    summary: &mut MarkDuplicatesSummary,
    library_registry: &mut LibraryRegistry,
) {
    let flag = records[index].flags();
    if flag & DUPLICATE_FLAG != 0 {
        return;
    }
    summary.unpaired_duplicate_records += 1;
    library_registry
        .summary_mut(read_ends[index].library_id)
        .unpaired_duplicate_records += 1;
    records[index].set_flags(flag | DUPLICATE_FLAG);
}

#[cfg(test)]
fn bam_barcode(record: &bam::Record, config: &MarkDuplicatesConfig) -> Option<Vec<u8>> {
    if let Some(tag) = config.barcode_tag.as_deref() {
        return bam_tag_value(record, tag);
    }

    combined_barcode(
        config
            .read_one_barcode_tag
            .as_deref()
            .and_then(|tag| bam_tag_value(record, tag)),
        config
            .read_two_barcode_tag
            .as_deref()
            .and_then(|tag| bam_tag_value(record, tag)),
    )
}

fn bam_tag_value(record: &bam::Record, tag: &str) -> Option<Vec<u8>> {
    match record.aux(tag.as_bytes()) {
        Ok(Aux::String(value)) => Some(value.as_bytes().to_vec()),
        Ok(Aux::Char(value)) => Some(vec![value]),
        _ => None,
    }
}

#[cfg(test)]
fn combined_barcode<T>(read_one: Option<T>, read_two: Option<T>) -> Option<Vec<u8>>
where
    T: AsRef<[u8]>,
{
    match (read_one, read_two) {
        (None, None) => None,
        (read_one, read_two) => {
            let mut barcode = Vec::new();
            if let Some(value) = read_one {
                barcode.extend_from_slice(value.as_ref());
            }
            barcode.push(b'|');
            if let Some(value) = read_two {
                barcode.extend_from_slice(value.as_ref());
            }
            Some(barcode)
        }
    }
}

#[cfg(test)]
fn single_duplicate_key_bam(
    record: &bam::Record,
    library_id: LibraryId,
    barcode: Option<&[u8]>,
) -> BamDuplicateKey {
    let reverse_strand = record.flags() & 0x10 != 0;
    let position = unclipped_record_position(record);
    BamDuplicateKey {
        library_id,
        reference_id: record.tid(),
        position,
        mate_reference_id: record.mtid(),
        mate_position: record.mpos(),
        template_length: record.insert_size(),
        reverse_strand,
        barcode: barcode.map(<[u8]>::to_vec),
    }
}

fn fragment_duplicate_key(record: &bam::Record, read_end: &ReadEndMetadata) -> ReadEndDuplicateKey {
    let reverse_strand = record.flags() & 0x10 != 0;
    ReadEndDuplicateKey {
        library_id: read_end.library_id,
        reference_id: record.tid(),
        position: read_end.unclipped_position,
        mate_reference_id: -1,
        mate_position: -1,
        orientation: 0,
        reverse_strand,
        barcode_id: read_end.barcode_id,
    }
}

fn pair_duplicate_key(
    first: &bam::Record,
    second: &bam::Record,
    first_read_end: &ReadEndMetadata,
    second_read_end: &ReadEndMetadata,
    barcode_id: Option<BarcodeId>,
) -> ReadEndDuplicateKey {
    let first_position = first_read_end.unclipped_position;
    let second_position = second_read_end.unclipped_position;
    let (left, right) = if codec::pair_first_is_left(
        first.tid(),
        first_position,
        first.flags(),
        second.tid(),
        second_position,
        second.flags(),
    ) {
        ((first, first_read_end), (second, second_read_end))
    } else {
        ((second, second_read_end), (first, first_read_end))
    };

    ReadEndDuplicateKey {
        library_id: first_read_end.library_id,
        reference_id: left.0.tid(),
        position: left.1.unclipped_position,
        mate_reference_id: right.0.tid(),
        mate_position: right.1.unclipped_position,
        orientation: pair_orientation_code(left.0, right.0),
        reverse_strand: false,
        barcode_id,
    }
}

fn pair_orientation_code(left: &bam::Record, right: &bam::Record) -> u8 {
    let left_reverse = u8::from(left.flags() & 0x10 != 0);
    let right_reverse = u8::from(right.flags() & 0x10 != 0);
    (left_reverse << 1) | right_reverse
}

fn unclipped_record_position(record: &bam::Record) -> i64 {
    let reverse_strand = record.flags() & 0x10 != 0;
    let cigar = record.raw_cigar();
    if reverse_strand {
        let mut reference_len = 0_i64;
        for &operation in cigar {
            if raw_cigar_consumes_reference(operation) {
                reference_len += raw_cigar_len(operation);
            }
        }
        let mut trailing_clip = 0_i64;
        for &operation in cigar.iter().rev() {
            if raw_cigar_is_clip(operation) {
                trailing_clip += raw_cigar_len(operation);
            } else {
                break;
            }
        }
        record.pos() + reference_len + trailing_clip - 1
    } else {
        let mut leading_clip = 0_i64;
        for &operation in cigar {
            if raw_cigar_is_clip(operation) {
                leading_clip += raw_cigar_len(operation);
            } else {
                break;
            }
        }
        record.pos() - leading_clip
    }
}

fn raw_cigar_len(operation: u32) -> i64 {
    i64::from(operation >> 4)
}

fn raw_cigar_op(operation: u32) -> u32 {
    operation & 0x0f
}

fn raw_cigar_consumes_reference(operation: u32) -> bool {
    matches!(raw_cigar_op(operation), 0 | 2 | 3 | 7 | 8)
}

fn raw_cigar_is_clip(operation: u32) -> bool {
    matches!(raw_cigar_op(operation), 4 | 5)
}

fn unclipped_five_prime_position(
    position: i64,
    cigar: &str,
    reverse_strand: bool,
    line_number: usize,
) -> Result<i64, MarkDuplicatesError> {
    let operations = parse_cigar(cigar, line_number)?;
    if reverse_strand {
        let reference_len: i64 = operations
            .iter()
            .filter(|(_, op)| matches!(op, 'M' | 'D' | 'N' | '=' | 'X'))
            .map(|(len, _)| *len)
            .sum();
        let trailing_clip = operations
            .iter()
            .rev()
            .take_while(|(_, op)| matches!(op, 'S' | 'H'))
            .map(|(len, _)| *len)
            .sum::<i64>();
        Ok(position + reference_len + trailing_clip - 1)
    } else {
        let leading_clip = operations
            .iter()
            .take_while(|(_, op)| matches!(op, 'S' | 'H'))
            .map(|(len, _)| *len)
            .sum::<i64>();
        Ok(position - leading_clip)
    }
}

fn parse_cigar(cigar: &str, line_number: usize) -> Result<Vec<(i64, char)>, MarkDuplicatesError> {
    let mut operations = Vec::new();
    let mut length = 0i64;
    let mut seen_operation = false;

    for character in cigar.bytes() {
        if character.is_ascii_digit() {
            length = length
                .checked_mul(10)
                .and_then(|value| value.checked_add(i64::from(character - b'0')))
                .filter(|value| *value >= 0)
                .ok_or_else(|| MarkDuplicatesError::MalformedSam {
                    line_number,
                    reason: format!("invalid CIGAR value: {cigar}"),
                })?;
            continue;
        }
        if length == 0 {
            return Err(MarkDuplicatesError::MalformedSam {
                line_number,
                reason: format!("invalid CIGAR value: {cigar}"),
            });
        }
        if !matches!(
            character as char,
            'M' | 'I' | 'D' | 'N' | 'S' | 'H' | 'P' | '=' | 'X'
        ) {
            return Err(MarkDuplicatesError::MalformedSam {
                line_number,
                reason: format!("invalid CIGAR value: {cigar}"),
            });
        }
        operations.push((length, character as char));
        length = 0;
        seen_operation = true;
    }

    if !seen_operation {
        return Err(MarkDuplicatesError::MalformedSam {
            line_number,
            reason: format!("invalid CIGAR value: {cigar}"),
        });
    }

    if length != 0 {
        return Err(MarkDuplicatesError::MalformedSam {
            line_number,
            reason: format!("invalid CIGAR value: {cigar}"),
        });
    }

    Ok(operations)
}

const MAX_SINGLE_READ_SCORE: u64 = 16_383;
const QC_PASS_SCORE_BIAS: u64 = 16_384;
const QC_FAIL_FLAG: u16 = 0x200;

fn quality_score(record: &bam::Record) -> u64 {
    let qualities = hts_io::base_qualities(record);
    let mut sum = 0_u64;
    for &quality in qualities {
        if quality >= 15 {
            sum += u64::from(quality);
            if sum >= MAX_SINGLE_READ_SCORE {
                sum = MAX_SINGLE_READ_SCORE;
                break;
            }
        }
    }
    if record.flags() & QC_FAIL_FLAG == 0 {
        sum + QC_PASS_SCORE_BIAS
    } else {
        sum
    }
}

fn has_multiple_read_names(group: &[usize], records: &[bam::Record]) -> bool {
    let Some(first_index) = group.first() else {
        return false;
    };
    let first_name = records[*first_index].qname();
    group
        .iter()
        .skip(1)
        .any(|index| records[*index].qname() != first_name)
}

fn paired_duplicate_set_size(group: &[usize], records: &[bam::Record]) -> Option<u64> {
    if !group
        .iter()
        .any(|index| duplicate_candidate_is_pair(records[*index].flags()))
    {
        return None;
    }
    let mut names = HashSet::<&[u8]>::default();
    for index in group.iter().copied() {
        names.insert(records[index].qname());
    }
    u64::try_from(names.len()).ok().filter(|size| *size > 0)
}

fn best_duplicate_representative_index(
    group: &[usize],
    records: &[bam::Record],
    read_ends: &mut [ReadEndMetadata],
    read_name_parser: &ReadNameLocationParser,
) -> Option<usize> {
    let mut scores_by_name = HashMap::<&[u8], (usize, usize, u64, (i64, i64, i64))>::default();

    for index in group.iter().copied() {
        let score = if read_ends[index].quality_score == UNCOMPUTED_QUALITY_SCORE {
            let score = quality_score(&records[index]);
            read_ends[index].quality_score = score;
            score
        } else {
            read_ends[index].quality_score
        };
        let name = records[index].qname();
        let entry = scores_by_name.entry(name).or_insert_with(|| {
            (
                index,
                index,
                0,
                read_location_tie_break(read_name_parser, name),
            )
        });
        if entry.0 != index {
            let a = entry.0;
            if !codec::pair_first_is_left(
                records[a].tid(),
                read_ends[a].unclipped_position,
                records[a].flags(),
                records[index].tid(),
                read_ends[index].unclipped_position,
                records[index].flags(),
            ) {
                entry.1 = index;
            }
        }
        entry.2 += score;
    }

    scores_by_name
        .into_values()
        .max_by(|left, right| {
            left.2
                .cmp(&right.2)
                .then_with(|| right.3.cmp(&left.3))
                .then_with(|| right.1.cmp(&left.1))
        })
        .map(|(index, _, _, _)| index)
}

fn add_duplicate_set(
    summary: &mut MarkDuplicatesSummary,
    all_set_size: u64,
    non_optical_set_size: Option<u64>,
) {
    if all_set_size == 0 {
        return;
    }
    summary
        .duplicate_set_histogram
        .entry(all_set_size)
        .or_default()
        .all += 1;
    if let Some(non_optical_set_size) = non_optical_set_size.filter(|size| *size > 0) {
        summary
            .duplicate_set_histogram
            .entry(non_optical_set_size)
            .or_default()
            .non_optical += 1;
    }
    let optical_set_size = non_optical_set_size
        .and_then(|non_optical| all_set_size.checked_sub(non_optical))
        .filter(|optical| *optical > 0)
        .and_then(|optical| optical.checked_add(1));
    if let Some(optical_set_size) = optical_set_size {
        summary
            .duplicate_set_histogram
            .entry(optical_set_size)
            .or_default()
            .optical += 1;
    }
}

#[cfg(test)]
fn metrics_text(summary: &MarkDuplicatesSummary) -> String {
    metrics_text_for_libraries(std::iter::once(summary))
}

fn metrics_text_for_libraries<'a>(
    summaries: impl IntoIterator<Item = &'a MarkDuplicatesSummary>,
) -> String {
    let summaries = summaries.into_iter().collect::<Vec<_>>();
    let mut output = concat!(
        "## METRICS CLASS\tpicard.sam.DuplicationMetrics\n",
        "LIBRARY\tUNPAIRED_READS_EXAMINED\tREAD_PAIRS_EXAMINED\tSECONDARY_OR_SUPPLEMENTARY_RDS\tUNMAPPED_READS\tUNPAIRED_READ_DUPLICATES\tREAD_PAIR_DUPLICATES\tREAD_PAIR_OPTICAL_DUPLICATES\tPERCENT_DUPLICATION\tESTIMATED_LIBRARY_SIZE\n",
    )
    .to_string();

    for summary in &summaries {
        output.push_str(&metrics_row(summary));
    }
    let histogram = combined_duplicate_set_histogram(summaries.iter().copied());
    let roi = if let [summary] = summaries.as_slice() {
        let pairs = summary.effective_read_pairs_examined();
        let unique = pairs.saturating_sub(summary.read_pair_duplicates());
        estimate_library_size(
            pairs.saturating_sub(summary.read_pair_optical_duplicates),
            unique,
        )
        .map(|size| (size, pairs, unique))
    } else {
        None
    };
    let all_sets = histogram.values().any(|counts| counts.all > 0);
    let optical_sets = histogram.values().any(|counts| counts.optical > 0);
    let non_optical_sets = histogram.values().any(|counts| counts.non_optical > 0);
    if roi.is_some() || all_sets || optical_sets || non_optical_sets {
        output.push_str("\n## HISTOGRAM\tjava.lang.Double\n");
        output.push_str(if roi.is_some() { "BIN" } else { "set_size" });
        if roi.is_some() {
            output.push_str("\tCoverageMult");
        }
        if all_sets {
            output.push_str("\tall_sets");
        }
        if optical_sets {
            output.push_str("\toptical_sets");
        }
        if non_optical_sets {
            output.push_str("\tnon_optical_sets");
        }
        output.push('\n');
        let mut bins = histogram.keys().copied().collect::<BTreeSet<_>>();
        if roi.is_some() {
            bins.extend(1..=100);
        }
        for bin in bins {
            let counts = histogram.get(&bin).copied().unwrap_or_default();
            let mut cells = vec![format!("{:.1}", bin as f64)];
            if let Some((size, pairs, unique)) = roi {
                let value = if bin <= 100 {
                    estimate_roi(size, bin as f64, pairs, unique)
                } else {
                    0.0
                };
                cells.push(format!("\t{}", format_metric_float(value)));
            }
            if all_sets {
                cells.push(format!("\t{}", counts.all));
            }
            if optical_sets {
                cells.push(format!("\t{}", counts.optical));
            }
            if non_optical_sets {
                cells.push(format!("\t{}", counts.non_optical));
            }
            cells.push("\n".to_string());
            output.push_str(&cells.concat());
        }
    }

    output
}

fn metrics_row(summary: &MarkDuplicatesSummary) -> String {
    let read_pairs_examined = summary.effective_read_pairs_examined();
    let duplicate_fragments =
        summary.unpaired_duplicate_records + (summary.read_pair_duplicates() * 2);
    let examined_fragments = summary.unpaired_reads_examined + (read_pairs_examined * 2);
    let percent_duplication = if examined_fragments == 0 {
        0.0
    } else {
        duplicate_fragments as f64 / examined_fragments as f64
    };
    let read_pair_duplicates = summary.read_pair_duplicates();
    let estimated_library_size = estimate_library_size(
        summary
            .effective_read_pairs_examined()
            .saturating_sub(summary.read_pair_optical_duplicates),
        summary
            .effective_read_pairs_examined()
            .saturating_sub(read_pair_duplicates),
    )
    .map(|value| value.to_string())
    .unwrap_or_default();

    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        summary.library,
        summary.unpaired_reads_examined,
        read_pairs_examined,
        summary.secondary_or_supplementary_records,
        summary.unmapped_records,
        summary.unpaired_duplicate_records,
        summary.read_pair_duplicates(),
        summary.read_pair_optical_duplicates,
        format_metric_float(percent_duplication),
        estimated_library_size
    )
}

fn combined_duplicate_set_histogram<'a>(
    summaries: impl IntoIterator<Item = &'a MarkDuplicatesSummary>,
) -> BTreeMap<u64, DuplicateSetCounts> {
    let mut combined = BTreeMap::<u64, DuplicateSetCounts>::new();
    for summary in summaries {
        for (set_size, counts) in &summary.duplicate_set_histogram {
            let target = combined.entry(*set_size).or_default();
            target.all += counts.all;
            target.optical += counts.optical;
            target.non_optical += counts.non_optical;
        }
    }
    combined
}

fn format_metric_float(value: f64) -> String {
    let formatted = format!("{value:.6}");
    formatted
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

fn estimate_library_size(read_pairs: u64, unique_read_pairs: u64) -> Option<u64> {
    let read_pair_duplicates = read_pairs.checked_sub(unique_read_pairs)?;
    if read_pairs == 0 || read_pair_duplicates == 0 {
        return None;
    }

    let unique_read_pairs = unique_read_pairs as f64;
    let read_pairs = read_pairs as f64;
    let mut lower = 1.0;
    let mut upper = 100.0;
    if unique_read_pairs >= read_pairs
        || estimate_library_size_function(lower * unique_read_pairs, unique_read_pairs, read_pairs)
            < 0.0
    {
        return None;
    }

    while estimate_library_size_function(upper * unique_read_pairs, unique_read_pairs, read_pairs)
        > 0.0
    {
        upper *= 10.0;
    }

    for _ in 0..40 {
        let midpoint = f64::midpoint(lower, upper);
        let value = estimate_library_size_function(
            midpoint * unique_read_pairs,
            unique_read_pairs,
            read_pairs,
        );
        match value.total_cmp(&0.0) {
            Ordering::Equal => break,
            Ordering::Greater => lower = midpoint,
            Ordering::Less => upper = midpoint,
        }
    }

    Some(truncate_to_u64(unique_read_pairs * (lower + upper) / 2.0))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "library size estimates are finite non-negative and are truncated toward zero by definition"
)]
fn truncate_to_u64(value: f64) -> u64 {
    value as u64
}

fn estimate_roi(
    estimated_library_size: u64,
    coverage_multiple: f64,
    read_pairs: u64,
    unique_read_pairs: u64,
) -> f64 {
    let library_size = estimated_library_size as f64;
    let read_pairs = read_pairs as f64;
    let unique_read_pairs = unique_read_pairs as f64;
    library_size * (1.0 - (-(coverage_multiple * read_pairs) / library_size).exp())
        / unique_read_pairs
}

fn estimate_library_size_function(
    library_size: f64,
    unique_read_pairs: f64,
    read_pairs: f64,
) -> f64 {
    unique_read_pairs / library_size - 1.0 + (-read_pairs / library_size).exp()
}

const PAIRED_FLAG: u16 = 0x1;
const MATE_UNMAPPED_FLAG: u16 = 0x8;
const FIRST_IN_PAIR_FLAG: u16 = 0x40;
const SECONDARY_OR_SUPPLEMENTARY_FLAGS: u16 = 0x100 | 0x800;

fn duplicate_candidate_is_pair(flag: u16) -> bool {
    flag & PAIRED_FLAG != 0 && flag & MATE_UNMAPPED_FLAG == 0
}

impl MarkDuplicatesSummary {
    fn read_pair_duplicates(&self) -> u64 {
        self.duplicate_pair_records / 2
    }

    fn effective_read_pairs_examined(&self) -> u64 {
        if self.paired_records_examined > 0 {
            self.paired_records_examined / 2
        } else {
            self.read_pairs_examined
        }
    }
}

struct LibraryLookup {
    by_read_group: HashMap<Vec<u8>, LibraryId>,
    first_library_id: LibraryId,
    unknown_id: LibraryId,
}

struct LibraryRegistry {
    ids_by_name: HashMap<String, LibraryId>,
    summaries: Vec<MarkDuplicatesSummary>,
}

impl LibraryRegistry {
    fn new() -> Self {
        Self {
            ids_by_name: HashMap::default(),
            summaries: Vec::new(),
        }
    }

    fn intern(&mut self, library: &str) -> Result<LibraryId, MarkDuplicatesError> {
        if let Some(id) = self.ids_by_name.get(library) {
            return Ok(*id);
        }
        let id = LibraryId::try_from(self.summaries.len())
            .map_err(|_| MarkDuplicatesError::TooManyLibraries)?;
        self.ids_by_name.insert(library.to_string(), id);
        self.summaries.push(MarkDuplicatesSummary {
            library: library.to_string(),
            unpaired_reads_examined: 0,
            read_pairs_examined: 0,
            paired_records_examined: 0,
            secondary_or_supplementary_records: 0,
            unpaired_duplicate_records: 0,
            duplicate_pair_records: 0,
            read_pair_optical_duplicates: 0,
            unmapped_records: 0,
            duplicate_set_histogram: BTreeMap::new(),
        });
        Ok(id)
    }

    fn summary(&self, id: LibraryId) -> &MarkDuplicatesSummary {
        &self.summaries[id as usize]
    }

    fn summary_mut(&mut self, id: LibraryId) -> &mut MarkDuplicatesSummary {
        &mut self.summaries[id as usize]
    }

    fn summary_refs(&self) -> Vec<&MarkDuplicatesSummary> {
        self.summaries
            .iter()
            .filter(|summary| !summary.is_empty())
            .collect()
    }
}

impl MarkDuplicatesSummary {
    fn is_empty(&self) -> bool {
        self.unpaired_reads_examined == 0
            && self.read_pairs_examined == 0
            && self.secondary_or_supplementary_records == 0
            && self.unpaired_duplicate_records == 0
            && self.duplicate_pair_records == 0
            && self.read_pair_optical_duplicates == 0
            && self.unmapped_records == 0
            && self.paired_records_examined == 0
            && self.duplicate_set_histogram.is_empty()
    }
}

fn library_lookup(
    header: &bam::HeaderView,
    registry: &mut LibraryRegistry,
) -> Result<LibraryLookup, MarkDuplicatesError> {
    let mut lookup = HashMap::<Vec<u8>, LibraryId>::default();
    let unknown_id = registry.intern("Unknown Library")?;
    let mut first_library_id = None::<LibraryId>;
    let header_text = String::from_utf8_lossy(header.as_bytes());
    for line in header_text.lines() {
        if !line.starts_with("@RG\t") {
            continue;
        }
        let mut read_group = None::<Vec<u8>>;
        let mut library_name = None::<&str>;
        for field in line.split('\t') {
            if let Some(id) = field.strip_prefix("ID:") {
                read_group = Some(id.as_bytes().to_vec());
            }
            if let Some(library) = field.strip_prefix("LB:") {
                library_name = Some(library);
            }
        }
        if let Some(read_group) = read_group {
            let library_id = registry.intern(library_name.unwrap_or("Unknown Library"))?;
            first_library_id.get_or_insert(library_id);
            lookup.insert(read_group, library_id);
        }
    }

    Ok(LibraryLookup {
        by_read_group: lookup,
        first_library_id: first_library_id.unwrap_or(unknown_id),
        unknown_id,
    })
}

fn read_group_ids(header: &bam::HeaderView) -> HashSet<Vec<u8>> {
    let header_text = String::from_utf8_lossy(header.as_bytes());
    header_text
        .lines()
        .filter(|line| line.starts_with("@RG\t"))
        .filter_map(read_group_id)
        .collect()
}

fn append_missing_read_groups(
    header: &mut bam::Header,
    source: &bam::HeaderView,
    known_read_groups: &mut HashSet<Vec<u8>>,
) {
    let header_text = String::from_utf8_lossy(source.as_bytes());
    for line in header_text.lines().filter(|line| line.starts_with("@RG\t")) {
        let Some(read_group_id) = read_group_id(line) else {
            continue;
        };
        if !known_read_groups.insert(read_group_id) {
            continue;
        }
        let mut record = HeaderRecord::new(b"RG");
        for field in line.split('\t').skip(1) {
            if let Some((tag, value)) = field.split_once(':') {
                record.push_tag(tag.as_bytes(), value);
            }
        }
        header.push_record(&record);
    }
}

fn read_group_id(line: &str) -> Option<Vec<u8>> {
    line.split('\t')
        .find_map(|field| field.strip_prefix("ID:"))
        .map(|id| id.as_bytes().to_vec())
}

fn record_rg_id(record: &bam::Record, rg_registry: &ReadGroupRegistry) -> u32 {
    match record.aux(b"RG") {
        Ok(Aux::String(read_group)) => rg_registry.lookup(read_group.as_bytes()).unwrap_or(0),
        Ok(Aux::Char(read_group)) => rg_registry.lookup(&[read_group]).unwrap_or(0),
        _ => 0,
    }
}

fn rg_and_library_from_bytes(
    read_group: Option<&[u8]>,
    lookup: &LibraryLookup,
    rg_registry: &mut ReadGroupRegistry,
) -> (u32, LibraryId) {
    let Some(bytes) = read_group else {
        return (0, lookup.unknown_id);
    };
    let library_id = if lookup.by_read_group.is_empty() {
        lookup.unknown_id
    } else {
        lookup
            .by_read_group
            .get(bytes)
            .copied()
            .unwrap_or(lookup.unknown_id)
    };
    (rg_registry.intern(bytes), library_id)
}

fn record_read_group(record: &bam::Record) -> Option<Vec<u8>> {
    match record.aux(b"RG") {
        Ok(Aux::String(read_group)) => Some(read_group.as_bytes().to_vec()),
        Ok(Aux::Char(read_group)) => Some(vec![read_group]),
        _ => None,
    }
}

fn record_library_id(record: &bam::Record, lookup: &LibraryLookup) -> LibraryId {
    match record.aux(b"RG") {
        Ok(Aux::String(read_group)) => lookup
            .by_read_group
            .get(read_group.as_bytes())
            .copied()
            .unwrap_or(lookup.unknown_id),
        _ => lookup.unknown_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn sam_markdup_config() -> MarkDuplicatesConfig {
        MarkDuplicatesConfig {
            input: String::new(),
            inputs: Vec::new(),
            output: String::new(),
            metrics_file: String::new(),
            remove_duplicates: false,
            remove_sequencing_duplicates: false,
            assume_sorted: true,
            assume_sort_order: None,
            validation_stringency: None,
            quiet: true,
            create_index: false,
            create_md5_file: false,
            add_pg_tag_to_reads: true,
            tag_duplicate_set_members: false,
            duplicate_scoring_strategy: None,
            read_name_regex: None,
            tagging_policy: None,
            barcode_tag: None,
            read_one_barcode_tag: None,
            read_two_barcode_tag: None,
            clear_dt: true,
            optical_duplicate_pixel_distance: None,
            compression_level: None,
            reference_sequence: None,
            tmp_dir: None,
            program_record_id: Some("MarkDuplicates".into()),
            program_group_name: None,
            program_group_version: None,
            program_group_command_line: None,
            comments: Vec::new(),
            max_records_in_ram: None,
        }
    }

    fn valid_sam_fields() -> Vec<String> {
        vec![
            "r1".to_string(),
            "0".to_string(),
            "chr1".to_string(),
            "1".to_string(),
            "60".to_string(),
            "10M".to_string(),
            "*".to_string(),
            "0".to_string(),
            "0".to_string(),
            "NNNNNNNNNN".to_string(),
            "*".to_string(),
        ]
    }

    fn assert_malformed_sam_err(
        result: Result<(), MarkDuplicatesError>,
        expected_line: usize,
        field: &str,
    ) {
        let error = result.expect_err("expected malformed SAM error");
        let MarkDuplicatesError::MalformedSam {
            line_number,
            reason,
        } = error
        else {
            panic!("expected malformed SAM error");
        };
        assert_eq!(line_number, expected_line);
        assert!(reason.contains(field));
    }

    fn record_with_name_and_qualities(qname: &[u8], qualities: &[u8], flags: u16) -> bam::Record {
        let mut record = bam::Record::new();
        let sequence = vec![b'A'; qualities.len()];
        record.set(qname, None, &sequence, qualities);
        record.set_flags(flags);
        record
    }

    #[test]
    fn fragment_stage_keeps_only_pairs_that_can_change_a_decision() {
        let tmp = tempdir().unwrap();
        let config = sam_markdup_config();
        let mut stage = FragmentStage::new(external_sorter(tmp.path(), "fragment").unwrap());

        let mut candidate = record_with_name_and_qualities(b"candidate", &[30], 0);
        candidate.set_tid(0);
        candidate.set_pos(100);
        let candidate_plan = external_plan_record(0, &candidate, 0, &config);
        stage.push_required(&candidate_plan).unwrap();

        let mut same_key = record_with_name_and_qualities(b"same-key", &[30], 0x1);
        same_key.set_tid(0);
        same_key.set_pos(100);
        let same_key_plan = external_plan_record(1, &same_key, 0, &config);
        stage.push_paired(&same_key_plan).unwrap();

        let mut other_key = record_with_name_and_qualities(b"other-key", &[30], 0x1);
        other_key.set_tid(0);
        other_key.set_pos(500);
        let other_key_plan = external_plan_record(2, &other_key, 0, &config);
        stage.push_paired(&other_key_plan).unwrap();

        let sorter = stage.take_sorter().expect("fragment sorter is present");
        let mut keys = Vec::new();
        sorter
            .finish_into(|item| {
                keys.push(item.key);
                Ok::<(), SortError>(())
            })
            .unwrap();
        assert_eq!(
            keys.len(),
            2,
            "expected the candidate and the tainted pair only"
        );
    }

    fn read_ends_for_records(records: &[bam::Record]) -> Vec<ReadEndMetadata> {
        records
            .iter()
            .map(|record| ReadEndMetadata {
                library_id: 0,
                unclipped_position: unclipped_record_position(record),
                quality_score: quality_score(record),
                barcode_id: None,
            })
            .collect()
    }

    #[test]
    fn best_duplicate_representative_index_aggregates_score_by_read_name() {
        let records = [
            record_with_name_and_qualities(b"dup-a", &[20], 0),
            record_with_name_and_qualities(b"dup-a", &[15], 0),
            record_with_name_and_qualities(b"dup-b", &[35], 0),
            record_with_name_and_qualities(b"dup-c", &[5], 0),
        ];

        let mut read_ends = read_ends_for_records(&records);
        let representative_index = best_duplicate_representative_index(
            &[0, 1, 2, 3],
            &records,
            &mut read_ends,
            &ReadNameLocationParser::Default,
        );
        assert_eq!(representative_index, Some(0));
    }

    #[test]
    fn best_duplicate_representative_index_tie_keeps_first_seen_index() {
        let records = [
            record_with_name_and_qualities(b"dup-a", &[20], 0),
            record_with_name_and_qualities(b"dup-b", &[10], 0),
            record_with_name_and_qualities(b"dup-c", &[10], 0),
        ];

        let mut read_ends = read_ends_for_records(&records);
        let representative_index = best_duplicate_representative_index(
            &[0, 1, 2],
            &records,
            &mut read_ends,
            &ReadNameLocationParser::Default,
        );
        assert_eq!(representative_index, Some(0));
    }

    #[test]
    fn best_duplicate_representative_index_tie_prefers_lower_tile_then_x_then_y() {
        let records = [
            record_with_name_and_qualities(b"SIM:1:FC1:1:1103:22014:10026", &[10], 0),
            record_with_name_and_qualities(b"SIM:1:FC1:1:1101:2344:3496", &[10], 0),
            record_with_name_and_qualities(b"SIM:1:FC1:1:1101:2344:3000", &[10], 0),
            record_with_name_and_qualities(b"SIM:1:FC1:1:1101:9000:1", &[10], 0),
        ];

        let mut read_ends = read_ends_for_records(&records);
        assert_eq!(
            best_duplicate_representative_index(
                &[0, 1, 2, 3],
                &records,
                &mut read_ends,
                &ReadNameLocationParser::Default
            ),
            Some(2)
        );
        assert_eq!(
            best_duplicate_representative_index(
                &[0, 1],
                &records,
                &mut read_ends,
                &ReadNameLocationParser::Disabled
            ),
            Some(0)
        );
    }

    #[test]
    fn barcode_registry_interns_equal_values_without_collisions() {
        let mut registry = BarcodeRegistry::default();
        let first = registry
            .intern(Some(b"ACGT".to_vec()))
            .expect("first barcode");
        let equal = registry
            .intern(Some(b"ACGT".to_vec()))
            .expect("equal barcode");
        let distinct = registry
            .intern(Some(b"TGCA".to_vec()))
            .expect("distinct barcode");

        assert_eq!(first, equal);
        assert_ne!(first, distinct);
        assert_eq!(registry.by_value.len(), 2);
        assert_eq!(registry.intern(None).expect("missing barcode"), None);
    }

    #[test]
    fn read_end_metadata_stays_compact() {
        assert!(size_of::<ReadEndMetadata>() <= 24);
        assert!(size_of::<ReadEndDuplicateKey>() <= 40);
    }

    #[test]
    fn external_plan_payload_round_trips_qname_and_duplicate_metadata() {
        let record = record_with_name_and_qualities(b"read-17", &[20, 30], 0x41);
        let config = sam_markdup_config();
        let plan = external_plan_record(17, &record, 3, &config);

        let qname_payload = encode_external_plan_record(&plan, false);
        let qname_round_trip =
            decode_external_plan_record(plan.template_key.as_slice(), &qname_payload, false)
                .expect("qname-sort payload decodes");
        assert_eq!(qname_round_trip.ordinal, 17);
        assert_eq!(qname_round_trip.library_id, 3);
        assert_eq!(qname_round_trip.flags, 0x41);
        assert_eq!(qname_round_trip.qname, b"read-17");
        assert_eq!(qname_round_trip.template_key, plan.template_key);

        let member_payload = encode_external_plan_record(&plan, true);
        let member_round_trip =
            decode_external_plan_record(b"duplicate-key", &member_payload, true)
                .expect("duplicate-member payload decodes");
        assert_eq!(member_round_trip.qname, b"read-17");
        assert_eq!(
            member_round_trip.unclipped_position,
            plan.unclipped_position
        );
        assert_eq!(member_round_trip.quality_score, plan.quality_score);
    }

    #[test]
    fn lazy_external_groups_match_eager_decisions_and_histograms() {
        for spill in [false, true] {
            for paired in [false, true] {
                for histogram in [false, true] {
                    for tags in [false, true] {
                        for remove in [false, true] {
                            let mut config = sam_markdup_config();
                            config.tag_duplicate_set_members = tags;
                            config.remove_duplicates = remove;
                            let parser = ReadNameLocationParser::from_config(&config).unwrap();
                            let processing = ExternalDuplicateProcessingConfig {
                                config: &config,
                                read_name_parser: &parser,
                                track_duplicate_set_histogram: histogram,
                            };
                            let mut families = vec![Vec::new()];
                            for size in 1..=6 {
                                let mut family = Vec::new();
                                for index in 0..size {
                                    let name =
                                        format!("INST:RUN:FLOW:1:1:{}:{}", 100 + index / 2, 100);
                                    let record = record_with_name_and_qualities(
                                        name.as_bytes(),
                                        &[20 + u8::try_from(index).unwrap()],
                                        if paired { 0x41 } else { 0 },
                                    );
                                    family.push(external_plan_record(
                                        u64::try_from(index).unwrap(),
                                        &record,
                                        0,
                                        &config,
                                    ));
                                }
                                families.push(family);
                            }
                            let record = record_with_name_and_qualities(b"shared", &[30], 0x41);
                            for groups in [
                                [None, Some(Vec::new())],
                                [Some(b"rg1".to_vec()), Some(b"rg2".to_vec())],
                                [Some(b"rg1".to_vec()), Some(b"rg1".to_vec())],
                            ] {
                                let mut family = Vec::new();
                                for (index, rg) in groups.into_iter().enumerate() {
                                    let mut plan =
                                        external_plan_record(index as u64, &record, 0, &config);
                                    plan.read_group = rg;
                                    plan.template_key = bounded_plan::template_key(
                                        plan.read_group.as_deref(),
                                        &plan.qname,
                                    );
                                    family.push(plan);
                                }
                                families.push(family);
                            }
                            if paired {
                                for family in &mut families {
                                    *family = family
                                        .drain(..)
                                        .flat_map(|first| {
                                            let mut second = first.clone();
                                            second.flags = 0x81;
                                            second.ordinal += 100;
                                            [first, second]
                                        })
                                        .collect();
                                }
                            }
                            let run = |lazy: bool| {
                                let tmp = tempdir().unwrap();
                                let mut sort_config = ExternalSortConfig::new(tmp.path());
                                if spill {
                                    sort_config.max_records_in_ram = 1;
                                }
                                sort_config.prefix = "groups".into();
                                let mut groups = ExternalSorter::new(sort_config.clone()).unwrap();
                                sort_config.prefix = "decisions".into();
                                let mut decisions = ExternalSorter::new(sort_config).unwrap();
                                let mut libraries = LibraryRegistry::new();
                                let id = libraries.intern("library").unwrap();
                                let mut summary = libraries.summary(id).clone();
                                for (index, family) in families.iter().enumerate() {
                                    if lazy {
                                        for members in family.chunks(if paired { 2 } else { 1 }) {
                                            let payload = if paired {
                                                encode_external_pair(&members[0], &members[1])
                                            } else {
                                                encode_external_plan_record(&members[0], true)
                                            };
                                            groups
                                                .push(
                                                    (index as u64).to_be_bytes().to_vec(),
                                                    payload,
                                                )
                                                .unwrap();
                                        }
                                    } else {
                                        process_external_duplicate_group(
                                            family,
                                            &mut decisions,
                                            &mut summary,
                                            &mut libraries,
                                            paired,
                                            &processing,
                                        )
                                        .unwrap();
                                    }
                                }
                                if lazy {
                                    process_external_duplicate_groups(
                                        groups,
                                        &mut decisions,
                                        &mut summary,
                                        &mut libraries,
                                        paired,
                                        &processing,
                                        None,
                                    )
                                    .unwrap();
                                }
                                let mut output = Vec::new();
                                decisions
                                    .finish_into(|item| {
                                        output.push((item.key, item.payload));
                                        Ok(())
                                    })
                                    .unwrap();
                                (output, summary, libraries.summaries)
                            };
                            assert_eq!(
                                run(true),
                                run(false),
                                "spill={spill}, paired={paired}, histogram={histogram}, tags={tags}, remove={remove}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn lazy_singleton_groups_reject_corrupt_payloads() {
        let config = sam_markdup_config();
        let record = record_with_name_and_qualities(b"singleton", &[30], 0);
        let mut plan = external_plan_record(0, &record, 0, &config);
        plan.read_group = Some(b"group".to_vec());
        plan.barcode.primary = Some(b"barcode".to_vec());
        let payload = encode_external_plan_record(&plan, true);
        let mut malformed: Vec<Vec<u8>> = (0..payload.len())
            .map(|end| payload[..end].to_vec())
            .collect();
        let mut trailing = payload.clone();
        trailing.push(0);
        malformed.push(trailing);
        let marker = 62 + 4 + plan.qname.len();
        let mut bad_marker = payload.clone();
        bad_marker[marker] = 2;
        malformed.push(bad_marker);
        let parser = ReadNameLocationParser::from_config(&config).unwrap();
        let processing = ExternalDuplicateProcessingConfig {
            config: &config,
            read_name_parser: &parser,
            track_duplicate_set_histogram: false,
        };
        for invalid in malformed {
            let tmp = tempdir().unwrap();
            let mut groups = external_sorter(tmp.path(), "groups").unwrap();
            groups.push(b"key".to_vec(), invalid).unwrap();
            let mut decisions = external_sorter(tmp.path(), "decisions").unwrap();
            let mut libraries = LibraryRegistry::new();
            let id = libraries.intern("library").unwrap();
            let mut summary = libraries.summary(id).clone();
            assert!(
                process_external_duplicate_groups(
                    groups,
                    &mut decisions,
                    &mut summary,
                    &mut libraries,
                    false,
                    &processing,
                    None
                )
                .is_err()
            );
        }
    }

    #[test]
    fn packed_pair_rejects_truncation_lengths_trailing_bytes_and_identity_changes() {
        let config = sam_markdup_config();
        let first = external_plan_record(
            7,
            &record_with_name_and_qualities(b"paired", &[30], 99),
            0,
            &config,
        );
        let mut second = first.clone();
        second.ordinal = 19;
        second.flags = 147;
        second.quality_score = 10;
        let payload = encode_external_pair(&first, &second);
        let [decoded_first, decoded_second] =
            decode_borrowed_external_pair(b"key", &payload).unwrap();
        assert_eq!(decoded_first.ordinal, 7);
        assert_eq!(decoded_second.ordinal, 19);
        assert_eq!(decoded_first.quality_score, 16_384 + 30);
        assert_eq!(decoded_second.quality_score, 10);

        let mut invalid: Vec<_> = (0..payload.len())
            .map(|end| payload[..end].to_vec())
            .collect();
        let mut trailing = payload.clone();
        trailing.push(0);
        invalid.push(trailing);
        for length in [0, 1, payload.len() as u64, u64::MAX] {
            let mut changed = payload.clone();
            changed[..8].copy_from_slice(&length.to_le_bytes());
            invalid.push(changed);
        }
        second.qname = b"other".to_vec();
        invalid.push(encode_external_pair(&first, &second));
        second.qname = first.qname.clone();
        second.read_group = Some(Vec::new());
        invalid.push(encode_external_pair(&first, &second));
        let parser = ReadNameLocationParser::from_config(&config).unwrap();
        let processing = ExternalDuplicateProcessingConfig {
            config: &config,
            read_name_parser: &parser,
            track_duplicate_set_histogram: true,
        };
        for payload in invalid {
            let tmp = tempdir().unwrap();
            let mut groups = external_sorter(tmp.path(), "pairs").unwrap();
            groups.push(b"key".to_vec(), payload).unwrap();
            let mut decisions = external_sorter(tmp.path(), "decisions").unwrap();
            let mut libraries = LibraryRegistry::new();
            let id = libraries.intern("library").unwrap();
            let mut summary = libraries.summary(id).clone();
            assert!(
                process_external_duplicate_groups(
                    groups,
                    &mut decisions,
                    &mut summary,
                    &mut libraries,
                    true,
                    &processing,
                    None,
                )
                .is_err()
            );
        }
    }

    #[test]
    fn randomized_plan_and_pair_payloads_round_trip() {
        fn next(state: &mut u64) -> u64 {
            *state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            *state
        }
        fn bytes(state: &mut u64, len: usize) -> Vec<u8> {
            (0..len).map(|_| (next(state) % 251) as u8).collect()
        }
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        for iteration in 0..400 {
            let qname_len = 1 + (next(&mut state) % 12) as usize;
            let qname = bytes(&mut state, qname_len);
            let has_read_group = next(&mut state).is_multiple_of(2);
            let read_group_len = 1 + (next(&mut state) % 6) as usize;
            let read_group = has_read_group.then(|| bytes(&mut state, read_group_len));
            let primary_len = (next(&mut state) % 5) as usize;
            let has_primary = next(&mut state).is_multiple_of(2);
            let primary = has_primary.then(|| bytes(&mut state, primary_len));
            let read_one_len = (next(&mut state) % 5) as usize;
            let has_read_one = next(&mut state).is_multiple_of(2);
            let read_one = has_read_one.then(|| bytes(&mut state, read_one_len));
            let read_two_len = (next(&mut state) % 5) as usize;
            let has_read_two = next(&mut state).is_multiple_of(2);
            let read_two = has_read_two.then(|| bytes(&mut state, read_two_len));
            let barcode = ExternalBarcodeValues {
                primary,
                read_one,
                read_two,
            };
            let template_key = bounded_plan::template_key(read_group.as_deref(), &qname);
            let ordinal = next(&mut state) % 10_000;
            let library_id = (next(&mut state) % 4) as LibraryId;
            let reference_id = (next(&mut state) % 7) as i32;
            let position = (next(&mut state) % 100_000).cast_signed();
            let mate_reference_id = (next(&mut state) % 7) as i32;
            let mate_position = (next(&mut state) % 100_000).cast_signed();
            let template_length = (next(&mut state) % 2000).cast_signed() - 1000;
            let unclipped_position = (next(&mut state) % 100_000).cast_signed();
            let quality_score = next(&mut state) % 1000;
            let first = ExternalPlanRecord {
                ordinal,
                library_id,
                read_group: read_group.clone(),
                template_key: template_key.clone(),
                flags: 99,
                reference_id,
                position,
                mate_reference_id,
                mate_position,
                template_length,
                unclipped_position,
                quality_score,
                qname: qname.clone(),
                barcode: barcode.clone(),
            };
            let second_quality = next(&mut state) % 1000;
            let mut second = first.clone();
            second.ordinal = first.ordinal + 1;
            second.flags = 147;
            second.quality_score = second_quality;

            let payload = encode_external_plan_record(&first, true);
            let decoded = decode_borrowed_external_plan_record(b"key", &payload, true).unwrap();
            assert_eq!(decoded.ordinal, first.ordinal, "iteration {iteration}");
            assert_eq!(decoded.qname, first.qname);
            assert_eq!(decoded.read_group, first.read_group.as_deref());
            assert_eq!(decoded.flags, first.flags);
            assert_eq!(decoded.position, first.position);
            assert_eq!(decoded.mate_position, first.mate_position);
            assert_eq!(decoded.barcode[0], first.barcode.primary.as_deref());
            assert_eq!(decoded.barcode[1], first.barcode.read_one.as_deref());
            assert_eq!(decoded.barcode[2], first.barcode.read_two.as_deref());

            let pair = encode_external_pair(&first, &second);
            let [decoded_first, decoded_second] =
                decode_borrowed_external_pair(&template_key, &pair).unwrap();
            assert_eq!(decoded_first.ordinal, first.ordinal);
            assert_eq!(decoded_second.ordinal, second.ordinal);
            assert_eq!(decoded_first.qname, decoded_second.qname);
            assert_eq!(decoded_first.read_group, decoded_second.read_group);
            assert_eq!(decoded_second.flags, 147);
            assert_eq!(decoded_second.quality_score, second.quality_score);
            assert_eq!(decoded_second.barcode[0], second.barcode.primary.as_deref());
        }
    }

    #[test]
    fn external_decision_payload_round_trips_duplicate_set_metadata() {
        let decision = ExternalDecision {
            flags: EXTERNAL_DECISION_DUPLICATE
                | EXTERNAL_DECISION_OPTICAL
                | EXTERNAL_DECISION_SET_MEMBERS,
            duplicate_set_size: Some(7),
            duplicate_set_index: Some(42),
        };

        let encoded = encode_external_decision_payload(&decision);

        assert_eq!(
            decode_external_decision_payload(&encoded).unwrap(),
            decision
        );
    }

    #[test]
    fn external_decisions_merge_duplicate_flags_and_set_metadata() {
        let duplicate = ExternalDecision {
            flags: EXTERNAL_DECISION_DUPLICATE,
            duplicate_set_size: None,
            duplicate_set_index: None,
        };
        let tags = ExternalDecision {
            flags: EXTERNAL_DECISION_SET_MEMBERS,
            duplicate_set_size: Some(2),
            duplicate_set_index: Some(0),
        };

        assert_eq!(
            merge_external_decisions(duplicate, tags).unwrap(),
            ExternalDecision {
                flags: EXTERNAL_DECISION_DUPLICATE | EXTERNAL_DECISION_SET_MEMBERS,
                duplicate_set_size: Some(2),
                duplicate_set_index: Some(0),
            }
        );
    }

    #[test]
    fn external_duplicate_ordinals_are_sorted_and_deduplicated() {
        let temporary = tempdir().expect("temporary directory");
        let mut sorter = external_sorter(temporary.path(), "test-decisions").expect("sorter");
        for ordinal in [9_u64, 2, 9, 4] {
            sorter
                .push(
                    ordinal.to_be_bytes().to_vec(),
                    encode_external_decision_payload(&ExternalDecision {
                        flags: EXTERNAL_DECISION_DUPLICATE,
                        duplicate_set_size: None,
                        duplicate_set_index: None,
                    }),
                )
                .expect("decision ordinal");
        }
        let path = temporary.path().join("duplicate-ordinals.bin");
        write_external_duplicate_ordinals(sorter, &path).expect("ordinal stream");

        let mut reader = File::open(path).expect("ordinal stream file");
        let mut ordinals = Vec::new();
        while let Some((ordinal, _)) =
            read_external_duplicate_decision(&mut reader).expect("ordinal")
        {
            ordinals.push(ordinal);
        }
        assert_eq!(ordinals, vec![2, 4, 9]);
    }

    #[test]
    fn external_plan_requires_an_explicit_reference_for_cram() {
        let mut config = sam_markdup_config();
        config.input = "input.cram".to_string();
        config.inputs = vec![config.input.clone()];
        config.read_name_regex = Some("null".to_string());

        assert!(!supports_external_markdup_plan(&config));

        config.reference_sequence = Some("fixtures/reference/chrM.fa".to_string());
        assert!(supports_external_markdup_plan(&config));
    }

    #[test]
    fn external_plan_accepts_multiple_supported_alignment_inputs() {
        let mut config = sam_markdup_config();
        config.inputs = vec!["lane-1.bam".to_string(), "lane-2.bam".to_string()];
        config.read_name_regex = Some("null".to_string());

        assert!(supports_external_markdup_plan(&config));

        config.tag_duplicate_set_members = true;
        assert!(supports_external_markdup_plan(&config));

        config.inputs.push("lane-3.sam".to_string());
        assert!(supports_external_markdup_plan(&config));

        config.inputs.push("unsupported.fastq".to_string());
        assert!(!supports_external_markdup_plan(&config));
    }

    #[test]
    fn representative_selection_uses_cached_quality_score() {
        let records = [
            record_with_name_and_qualities(b"first", &[40], 0),
            record_with_name_and_qualities(b"second", &[10], 0),
        ];
        let mut read_ends = read_ends_for_records(&records);
        read_ends[0].quality_score = 1;
        read_ends[1].quality_score = 100;

        assert_eq!(
            best_duplicate_representative_index(
                &[0, 1],
                &records,
                &mut read_ends,
                &ReadNameLocationParser::Default
            ),
            Some(1)
        );
    }

    #[test]
    fn paired_duplicate_set_size_uses_unique_read_names_for_pairs() {
        let records = [
            record_with_name_and_qualities(b"dup-a", &[10], 0x1),
            record_with_name_and_qualities(b"dup-a", &[20], 0x1),
            record_with_name_and_qualities(b"dup-b", &[30], 0x0),
            record_with_name_and_qualities(b"dup-b", &[40], 0x1),
        ];

        assert_eq!(paired_duplicate_set_size(&[0, 1, 2, 3], &records), Some(2));
    }

    #[test]
    fn paired_duplicate_set_size_none_without_paired_candidate() {
        let records = [
            record_with_name_and_qualities(b"dup-a", &[10], 0x0),
            record_with_name_and_qualities(b"dup-a", &[20], 0x0),
        ];

        assert_eq!(paired_duplicate_set_size(&[0, 1], &records), None);
    }

    fn record_with_name_and_flags(qname: &[u8], flags: u16) -> bam::Record {
        let mut record = bam::Record::new();
        let qualities = [0x1f_u8];
        record.set(qname, None, &vec![b'A'; qualities.len()], &qualities);
        record.set_flags(flags);
        record.set_tid(0);
        record.set_pos(0);
        record.set_mtid(-1);
        record.set_mpos(-1);
        record.set_insert_size(0);
        record
    }

    #[test]
    fn optical_duplicate_indices_count_each_read_name_once() {
        let records = [
            record_with_name_and_flags(b"INST:RUN:FLOW:1:1:100:100", 0x1),
            record_with_name_and_flags(b"INST:RUN:FLOW:1:1:110:110", 0x1),
            record_with_name_and_flags(b"INST:RUN:FLOW:1:1:110:110", 0x1),
            record_with_name_and_flags(b"INST:RUN:FLOW:1:1:1000:1000", 0x1),
        ];
        let mut config = sam_markdup_config();
        config.optical_duplicate_pixel_distance = Some(100);
        let parser = ReadNameLocationParser::from_config(&config).expect("parser");

        let optical = optical_duplicate_record_indices(
            &[0, 1, 2, 3],
            &records,
            records[0].qname(),
            &parser,
            config.optical_duplicate_pixel_distance,
        );

        assert_eq!(optical.read_names, 1);
        assert_eq!(optical.record_indices, vec![1, 2]);
    }

    #[test]
    fn metrics_preserve_optical_histogram_counts_when_combining_libraries() {
        let mut summary = MarkDuplicatesSummary {
            library: "lib".to_string(),
            unpaired_reads_examined: 0,
            read_pairs_examined: 2,
            paired_records_examined: 4,
            secondary_or_supplementary_records: 0,
            unpaired_duplicate_records: 0,
            duplicate_pair_records: 1,
            read_pair_optical_duplicates: 1,
            unmapped_records: 0,
            duplicate_set_histogram: BTreeMap::new(),
        };
        add_duplicate_set(&mut summary, 2, Some(1));

        let metrics = metrics_text_for_libraries([&summary]);

        assert!(metrics.contains("set_size\tall_sets\toptical_sets\tnon_optical_sets"));
        assert!(metrics.contains("1.0\t0\t0\t1"));
        assert!(metrics.contains("2.0\t1\t1\t0"));
    }

    #[test]
    fn metrics_write_roi_without_duplicate_set_bins() {
        let mut libraries = LibraryRegistry::new();
        let id = libraries.intern("library").unwrap();
        let summary = libraries.summary_mut(id);
        summary.read_pairs_examined = 20_000;
        summary.paired_records_examined = 40_000;
        summary.duplicate_pair_records = 39_998;
        let text = metrics_text(summary);
        let histogram = text
            .split("## HISTOGRAM\tjava.lang.Double\n")
            .nth(1)
            .unwrap();
        let mut expected = String::from("BIN\tCoverageMult\n");
        for bin in 1..=100 {
            writeln!(expected, "{bin}.0\t1").unwrap();
        }
        assert_eq!(histogram, expected);
    }

    #[test]
    fn metrics_do_not_compute_roi_across_distinct_libraries() {
        let mut libraries = LibraryRegistry::new();
        let first = libraries.intern("first").unwrap();
        let second = libraries.intern("second").unwrap();
        for id in [first, second] {
            let summary = libraries.summary_mut(id);
            summary.paired_records_examined = 4;
            summary.read_pairs_examined = 2;
            summary.duplicate_pair_records = 2;
            add_duplicate_set(summary, 2, Some(2));
        }
        let text = metrics_text_for_libraries(libraries.summaries.iter());
        assert!(!text.contains("CoverageMult"));
        assert!(text.ends_with("set_size\tall_sets\tnon_optical_sets\n2.0\t2\t2\n"));
    }

    #[test]
    fn metrics_use_sparse_family_bins_beyond_roi_range() {
        let mut libraries = LibraryRegistry::new();
        let id = libraries.intern("library").unwrap();
        let summary = libraries.summary_mut(id);
        summary.read_pairs_examined = 20_000;
        summary.paired_records_examined = 40_000;
        summary.duplicate_pair_records = 39_998;
        add_duplicate_set(summary, 20_000, Some(20_000));
        let text = metrics_text(summary);
        let histogram = text
            .split("## HISTOGRAM\tjava.lang.Double\n")
            .nth(1)
            .unwrap();
        assert_eq!(histogram.lines().count(), 102);
        assert!(histogram.ends_with("20000.0\t0\t1\t1\n"));
    }

    #[test]
    fn add_duplicate_set_member_tags_uses_unique_read_names_for_duplicate_set_size() {
        let mut records = [
            record_with_name_and_flags(b"dup-a", 0x1),
            record_with_name_and_flags(b"dup-a", 0x1),
            record_with_name_and_flags(b"dup-b", 0x1),
            record_with_name_and_flags(b"dup-c", 0x1),
        ];

        add_duplicate_set_member_tags(&[0, 1, 2, 3], &mut records, b"dup-a").expect("tags applied");

        for index in [0usize, 1, 2, 3] {
            let di = records[index].aux(b"DI").expect("DI tag exists");
            let ds = records[index].aux(b"DS").expect("DS tag exists");
            assert!(matches!(di, Aux::I32(0)));
            assert!(matches!(ds, Aux::I32(3)));
        }
    }

    #[test]
    fn add_duplicate_set_member_tags_skips_groups_without_paired_record() {
        let mut records = [
            record_with_name_and_flags(b"dup-a", 0x0),
            record_with_name_and_flags(b"dup-a", 0x0),
        ];

        add_duplicate_set_member_tags(&[0, 1], &mut records, b"dup-a").expect("returns");

        assert!(records[0].aux(b"DI").is_err());
        assert!(records[1].aux(b"DI").is_err());
    }

    #[test]
    fn duplicate_key_rejects_invalid_position() {
        let mut fields = valid_sam_fields();
        fields[3] = "bad".to_string();

        let key = validate_sam_fields(&fields, 0, 7);
        assert_malformed_sam_err(key, 7, "POS");
    }

    #[test]
    fn duplicate_key_rejects_invalid_mate_position() {
        let mut fields = valid_sam_fields();
        fields[7] = "bad".to_string();

        let key = validate_sam_fields(&fields, 0, 11);
        assert_malformed_sam_err(key, 11, "MATE_POS");
    }

    #[test]
    fn duplicate_key_rejects_invalid_template_length() {
        let mut fields = valid_sam_fields();
        fields[8] = "bad".to_string();

        let key = validate_sam_fields(&fields, 0, 13);
        assert_malformed_sam_err(key, 13, "TLEN");
    }

    #[test]
    fn duplicate_key_rejects_invalid_cigar() {
        let mut fields = valid_sam_fields();
        fields[5] = "10M5".to_string();

        let key = validate_sam_fields(&fields, 0, 17);
        assert_malformed_sam_err(key, 17, "CIGAR");
    }

    #[test]
    fn duplicate_key_rejects_zero_length_cigar_op() {
        let mut fields = valid_sam_fields();
        fields[5] = "0M".to_string();

        let key = validate_sam_fields(&fields, 0, 19);
        assert_malformed_sam_err(key, 19, "CIGAR");
    }

    #[test]
    fn duplicate_key_rejects_empty_cigar() {
        let mut fields = valid_sam_fields();
        fields[5] = String::new();

        let key = validate_sam_fields(&fields, 0, 23);
        assert_malformed_sam_err(key, 23, "CIGAR");
    }

    #[test]
    fn scan_pass1_aux_extracts_rg_pg_dt_and_barcodes_in_one_pass() {
        let mut config = sam_markdup_config();
        config.barcode_tag = Some("RX".to_string());
        config.read_one_barcode_tag = Some("BX".to_string());
        config.read_two_barcode_tag = Some("QX".to_string());
        let tags = Pass1BarcodeTags::from_config(&config);

        let mut record = record_with_name_and_qualities(b"read-1", &[30, 30], 0x41);
        record.push_aux(b"RG", Aux::String("rg1")).unwrap();
        record.push_aux(b"PG", Aux::Char(b'P')).unwrap();
        record.push_aux(b"DT", Aux::String("LB")).unwrap();
        record.push_aux(b"RX", Aux::String("ACGT")).unwrap();
        record.push_aux(b"BX", Aux::String("TTTT")).unwrap();
        record.push_aux(b"QX", Aux::String("GGGG")).unwrap();

        let scanned = scan_pass1_aux(&record, true, true, Some(tags));
        assert_eq!(
            scanned.read_group.as_ref().map(AuxTagBytes::as_slice),
            Some(b"rg1".as_slice())
        );
        assert_eq!(
            scanned.program_group.as_ref().map(AuxTagBytes::as_slice),
            Some(b"P".as_slice())
        );
        assert!(scanned.saw_dt);
        assert_eq!(
            scanned.barcode_values(),
            ExternalBarcodeValues {
                primary: Some(b"ACGT".to_vec()),
                read_one: Some(b"TTTT".to_vec()),
                read_two: None,
            }
        );

        let mut second = record_with_name_and_qualities(b"read-2", &[30, 30], 0x81);
        second.push_aux(b"RG", Aux::Char(b'R')).unwrap();
        second.push_aux(b"BX", Aux::String("TTTT")).unwrap();
        second.push_aux(b"QX", Aux::String("GGGG")).unwrap();
        let scanned_second = scan_pass1_aux(&second, false, false, Some(tags));
        assert_eq!(
            scanned_second
                .read_group
                .as_ref()
                .map(AuxTagBytes::as_slice),
            Some(b"R".as_slice())
        );
        assert!(scanned_second.program_group.is_none());
        assert!(!scanned_second.saw_dt);
        assert_eq!(
            scanned_second.barcode_values(),
            ExternalBarcodeValues {
                primary: None,
                read_one: None,
                read_two: Some(b"GGGG".to_vec()),
            }
        );
    }

    #[test]
    fn duplicate_key_rejects_star_cigar() {
        let mut fields = valid_sam_fields();
        fields[5] = "*".to_string();

        let key = validate_sam_fields(&fields, 0, 31);
        assert_malformed_sam_err(key, 31, "CIGAR");
    }
}

#[cfg(test)]
mod optical_hot_path_tests {
    use super::*;

    fn previous_parser(text: &str) -> Option<(i64, i64, i64)> {
        let fields = text.split(':').collect::<Vec<_>>();
        if fields.len() != 5 && fields.len() != 7 {
            return None;
        }
        let start = fields.len() - 3;
        Some((
            parse_numeric_prefix(fields[start])?,
            parse_numeric_prefix(fields[start + 1])?,
            parse_numeric_prefix(fields[start + 2])?,
        ))
    }

    #[test]
    fn allocation_free_parser_preserves_previous_semantics() {
        for fields in 0..10 {
            for tail in [
                "",
                "0",
                "-12",
                "42/1",
                "77#tag",
                "abc",
                "é",
                "+1",
                "-",
                "9223372036854775807",
                "-9223372036854775808",
                "9223372036854775808",
            ] {
                for position in 0..fields.max(1) {
                    let mut name = vec!["123"; fields];
                    if position < fields {
                        name[position] = tail;
                    }
                    let name = name.join(":");
                    assert_eq!(
                        parse_default_read_coordinates(&name),
                        previous_parser(&name),
                        "{name}"
                    );
                }
            }
        }
    }

    #[test]
    fn coordinate_distance_cannot_overflow_or_wrap() {
        let location = |x, y| ReadLocation {
            read_group: None,
            tile: 1,
            x,
            y,
        };
        assert!(!location(i64::MIN, 0).is_within(&location(i64::MAX, 0), 100));
        assert!(!location(0, i64::MIN).is_within(&location(0, i64::MAX), 100));
        assert!(location(i64::MIN, 0).is_within(&location(i64::MIN + 100, 0), 100));
        assert!(!location(0, 0).is_within(&location(0, 0), -1));
        let reads = [i64::MIN, i64::MIN, 0, i64::MAX, i64::MAX]
            .iter()
            .enumerate()
            .map(|(index, &x)| OpticalRead {
                name: format!("read{index}").into_bytes(),
                orientation: None,
                location: Some(location(x, x)),
            })
            .collect::<Vec<_>>();
        let duplicates = find_optical_duplicate_names(&reads, b"read0", 0);
        assert_eq!(duplicates.len(), 2);
        assert!(!duplicates.contains(b"read0".as_slice()));
    }

    #[test]
    fn in_memory_plan_refuses_before_exhausting_memory() {
        assert_eq!(
            mem_available_bytes("MemTotal:  100 kB\nMemAvailable:   2048 kB\n"),
            Some(2048 * 1024)
        );
        assert_eq!(mem_available_bytes("MemTotal: 1 kB\n"), None);
        assert_eq!(
            resident_bytes_from_statm("1000 250 30 1 0 400 0"),
            Some(250 * 4096)
        );
        assert_eq!(resident_bytes_from_statm(""), None);
        assert!(check_in_memory_budget(10, 10).is_ok());
        assert!(matches!(
            check_in_memory_budget(11, 10),
            Err(MarkDuplicatesError::InMemoryPlanTooLarge { budget_bytes: 10 })
        ));
    }

    #[test]
    fn optical_coordinates_wrap_to_java_short_like_picard_read_ends() {
        let parser = ReadNameLocationParser::Default;
        assert_eq!(
            parser.coordinates(b"A00217:72:HFKHYDSXX:1:2211:20799:27837"),
            Some((2211, 20799, 27837))
        );
        assert_eq!(
            parser.coordinates(b"A00217:72:HFKHYDSXX:1:2553:1841:33489"),
            Some((2553, 1841, 33489 - 65_536))
        );
        assert_eq!(
            parser.coordinates(b"A:1:F:1:1101:65536:98303"),
            Some((1101, 0, 32_767))
        );
        let read = |name: &str| OpticalRead {
            name: name.as_bytes().to_vec(),
            orientation: None,
            location: parser
                .coordinates(name.as_bytes())
                .map(|(tile, x, y)| ReadLocation {
                    read_group: None,
                    tile,
                    x,
                    y,
                }),
        };
        let straddling = [
            read("A:1:F:1:1101:500:32760"),
            read("A:1:F:1:1101:500:32800"),
        ];
        assert!(
            find_optical_duplicate_names(&straddling, b"A:1:F:1:1101:500:32760", 100).is_empty()
        );
        let both_wrapped = [
            read("A:1:F:1:1101:500:40000"),
            read("A:1:F:1:1101:500:40050"),
        ];
        assert_eq!(
            find_optical_duplicate_names(&both_wrapped, b"A:1:F:1:1101:500:40000", 100).len(),
            1
        );
    }

    #[test]
    fn optical_detection_splits_mixed_fr_rf_sets_like_picard() {
        let read = |name: &str, x: i64, flags: u16| OpticalRead {
            name: name.as_bytes().to_vec(),
            orientation: optical_orientation(flags),
            location: Some(ReadLocation {
                read_group: None,
                tile: 1101,
                x,
                y: 500,
            }),
        };
        let forward_reverse = 0x1 | 0x40 | 0x20;
        let reverse_forward = 0x1 | 0x40 | 0x10;
        let mixed = [
            read("keeper", 100, forward_reverse),
            read("fr", 150, forward_reverse),
            read("rf", 120, reverse_forward),
        ];
        let flagged = find_optical_duplicate_names(&mixed, b"keeper", 100);
        assert_eq!(flagged.len(), 1);
        assert!(flagged.contains(b"fr".as_slice()));
        let pooled = [
            read("keeper", 100, forward_reverse),
            read("fr", 150, forward_reverse),
            read("fr2", 120, forward_reverse),
        ];
        assert_eq!(
            find_optical_duplicate_names(&pooled, b"keeper", 100).len(),
            2
        );
        assert_eq!(
            optical_orientation(0x1 | 0x80 | 0x10),
            Some(OpticalOrientation::ForwardReverse)
        );
        assert_eq!(optical_orientation(0x0), None);
    }

    #[test]
    fn optical_graph_mode_needs_four_reads_even_when_the_keeper_is_elsewhere() {
        let read = |name: &str, x: i64| OpticalRead {
            name: name.as_bytes().to_vec(),
            orientation: None,
            location: Some(ReadLocation {
                read_group: None,
                tile: 1101,
                x,
                y: 500,
            }),
        };
        let chain = [read("b", 200), read("a", 100), read("c", 300)];
        let flagged = find_optical_duplicate_names(&chain, b"elsewhere", 100);
        assert!(flagged.contains(b"a".as_slice()));
        assert!(flagged.contains(b"c".as_slice()));
        assert!(!flagged.contains(b"b".as_slice()));
    }

    #[test]
    #[ignore = "microbenchmark: run in release mode with --ignored --nocapture"]
    fn benchmark_default_coordinate_parser() {
        use std::hint::black_box;
        use std::time::Instant;
        let names = [
            "A00123:45:HXYZ:1:1101:12345:67890",
            "instrument:run:1101:123:456/1",
            "A:1:F:2:2202:987:654",
            "not-a-coordinate",
        ];
        let measure = |parser: fn(&str) -> Option<(i64, i64, i64)>| {
            let start = Instant::now();
            for _ in 0..250_000 {
                for name in &names {
                    black_box(parser(black_box(name)));
                }
            }
            start.elapsed().as_secs_f64()
        };
        let mut before = Vec::new();
        let mut after = Vec::new();
        for run in 0..7 {
            if run % 2 == 0 {
                before.push(measure(previous_parser));
                after.push(measure(parse_default_read_coordinates));
            } else {
                after.push(measure(parse_default_read_coordinates));
                before.push(measure(previous_parser));
            }
        }
        before.sort_by(f64::total_cmp);
        after.sort_by(f64::total_cmp);
        println!(
            "scope=coordinate-parser-only calls=1000000 repeats=7 median_previous_seconds={:.6} median_new_seconds={:.6} ratio={:.3}x production_speedup=not-measured",
            before[3],
            after[3],
            before[3] / after[3]
        );
    }

    #[test]
    fn compact_pair_entries_do_not_coalesce_identical_coords_or_hashes() {
        let config = MarkDuplicatesConfig {
            input: String::new(),
            inputs: Vec::new(),
            output: String::new(),
            metrics_file: String::new(),
            remove_duplicates: false,
            remove_sequencing_duplicates: false,
            assume_sorted: true,
            assume_sort_order: None,
            validation_stringency: None,
            quiet: true,
            create_index: false,
            create_md5_file: false,
            add_pg_tag_to_reads: false,
            tag_duplicate_set_members: true,
            duplicate_scoring_strategy: None,
            read_name_regex: None,
            tagging_policy: Some("All".to_string()),
            barcode_tag: None,
            read_one_barcode_tag: None,
            read_two_barcode_tag: None,
            clear_dt: true,
            optical_duplicate_pixel_distance: Some(100),
            compression_level: None,
            reference_sequence: None,
            tmp_dir: None,
            program_record_id: Some("MarkDuplicates".into()),
            program_group_name: None,
            program_group_version: None,
            program_group_command_line: None,
            comments: Vec::new(),
            max_records_in_ram: None,
        };
        let parser = ReadNameLocationParser::from_config(&config).unwrap();
        let processing = ExternalDuplicateProcessingConfig {
            config: &config,
            read_name_parser: &parser,
            track_duplicate_set_histogram: true,
        };
        let mut libraries = LibraryRegistry::new();
        let lib_id = libraries.intern("lib").unwrap();
        let mut rg_registry = ReadGroupRegistry::default();
        let rg_id = rg_registry.intern(b"rg1");
        let tmp = tempdir().unwrap();
        let mut summary = libraries.summary(lib_id).clone();
        let mut decisions = DecisionStore::new(4, &config, tmp.path()).unwrap();

        let entries = [
            CompactPairEntry {
                first_ordinal: 0,
                second_ordinal: 1,
                first_flags: 99,
                second_flags: 147,
                library_id: lib_id,
                rg_id,
                combined_score: 500,
                first_is_left: true,
                optical_coords: Some((1101, 100, 100)),
            },
            CompactPairEntry {
                first_ordinal: 2,
                second_ordinal: 3,
                first_flags: 99,
                second_flags: 147,
                library_id: lib_id,
                rg_id,
                combined_score: 500,
                first_is_left: true,
                optical_coords: Some((1101, 100, 100)),
            },
        ];
        process_compact_pair_group(
            &entries,
            &mut decisions,
            &mut summary,
            &mut libraries,
            &processing,
            &rg_registry,
        )
        .unwrap();
        assert_eq!(summary.duplicate_pair_records, 2);
        assert_eq!(summary.read_pair_optical_duplicates, 1);

        let decision_path = tmp.path().join("no-coalesce.bin");
        let DecisionStore::External(dec_sorter) = decisions else {
            panic!("expected external decision store");
        };
        write_external_duplicate_ordinals(*dec_sorter, &decision_path).unwrap();
        let mut reader = File::open(&decision_path).unwrap();
        let mut rows = Vec::new();
        while let Some(item) = read_external_duplicate_decision(&mut reader).unwrap() {
            rows.push(item);
        }
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].1.flags & EXTERNAL_DECISION_DUPLICATE, 0);
        assert_eq!(rows[0].1.duplicate_set_size, Some(2));
        assert_eq!(rows[0].1.duplicate_set_index, Some(0));
        assert_ne!(rows[2].1.flags & EXTERNAL_DECISION_DUPLICATE, 0);
        assert_ne!(rows[2].1.flags & EXTERNAL_DECISION_OPTICAL, 0);
        assert_eq!(rows[2].1.duplicate_set_size, Some(2));
        assert_eq!(rows[2].1.duplicate_set_index, Some(0));

        let mut frag_decisions = DecisionStore::new(2, &config, tmp.path()).unwrap();
        let mut frag_summary = libraries.summary(lib_id).clone();
        let paired_member = ExternalPlanRecord {
            ordinal: 0,
            library_id: lib_id,
            read_group: Some(b"rg1".to_vec()),
            template_key: bounded_plan::template_key(Some(b"rg1"), b""),
            flags: 99,
            reference_id: 0,
            position: 100,
            mate_reference_id: 0,
            mate_position: 200,
            template_length: 120,
            unclipped_position: 100,
            quality_score: 0,
            qname: Vec::new(),
            barcode: ExternalBarcodeValues::empty(),
        };
        let frag_member = ExternalPlanRecord {
            ordinal: 1,
            library_id: lib_id,
            read_group: Some(b"rg1".to_vec()),
            template_key: bounded_plan::template_key(Some(b"rg1"), b""),
            flags: 0,
            reference_id: 0,
            position: 100,
            mate_reference_id: -1,
            mate_position: -1,
            template_length: 0,
            unclipped_position: 100,
            quality_score: 50,
            qname: Vec::new(),
            barcode: ExternalBarcodeValues::empty(),
        };
        process_external_duplicate_group_with_store(
            &[paired_member, frag_member],
            &mut frag_decisions,
            &mut frag_summary,
            &mut libraries,
            false,
            &processing,
        )
        .unwrap();
        assert_eq!(frag_summary.unpaired_duplicate_records, 1);
    }

    #[test]
    fn compressed_pair_spill_bytes_per_pair_stays_compact() {
        use codec::{append_compact_pair, compact_pair_key_into};
        use external_mates::PendingMate;
        use tempfile::tempdir;

        let tmp = tempdir().unwrap();
        let mut sorter =
            external_unordered_sorter_with_bytes(tmp.path(), "compact-pair-size", 512 * 1024)
                .unwrap();
        let parser = ReadNameLocationParser::Default;
        let mut key = Vec::new();
        let mut payload = Vec::new();
        for index in 0..20_000_u64 {
            let pos = i64::try_from(1_000_000 + (index / 2) * 3).unwrap();
            let qname = format!(
                "LH00123:45:223344556:1:1101:{}:{}",
                1000 + (index % 1500),
                2000 + ((index * 7) % 1500)
            );
            let first = PendingMate {
                ordinal: index * 2,
                library_id: 0,
                rg_id: 1,
                flags: 99,
                reference_id: 0,
                position: pos,
                mate_reference_id: 0,
                unclipped_position: pos,
                quality_score: 3000 + (index % 200),
                barcode: ExternalBarcodeValues::empty(),
            };
            let second = PendingMate {
                ordinal: index * 2 + 1,
                library_id: 0,
                rg_id: 1,
                flags: 147,
                reference_id: 0,
                position: pos + 300,
                mate_reference_id: 0,
                unclipped_position: pos + 350,
                quality_score: 3000 + (index % 200),
                barcode: ExternalBarcodeValues::empty(),
            };
            let first_is_left = compact_pair_key_into(&mut key, &first, &second, false);
            append_compact_pair(
                &mut payload,
                &first,
                &second,
                parser.coordinates_i16(qname.as_bytes()),
                first_is_left,
                false,
            );
            sorter.push_slice(&key, &payload).unwrap();
        }
        let metrics = sorter.finish_slices(|_, _| Ok(())).unwrap();
        assert!(metrics.spills >= 1);
        let bytes_per_pair = metrics.bytes_written / 20_000;
        assert!(
            bytes_per_pair < 40,
            "expected < 40 bytes/pair written on disk, got {bytes_per_pair} (total={})",
            metrics.bytes_written
        );
    }

    #[test]
    fn compressed_pair_pipeline_matches_optical_tie_break_and_tags() {
        use codec::{append_compact_pair, compact_pair_key_into};
        use external_mates::PendingMate;
        use tempfile::tempdir;

        let config = MarkDuplicatesConfig {
            input: String::new(),
            inputs: Vec::new(),
            output: String::new(),
            metrics_file: String::new(),
            remove_duplicates: false,
            remove_sequencing_duplicates: false,
            assume_sorted: true,
            assume_sort_order: None,
            validation_stringency: None,
            quiet: true,
            create_index: false,
            create_md5_file: false,
            add_pg_tag_to_reads: false,
            tag_duplicate_set_members: true,
            duplicate_scoring_strategy: None,
            read_name_regex: None,
            tagging_policy: Some("All".to_string()),
            barcode_tag: None,
            read_one_barcode_tag: None,
            read_two_barcode_tag: None,
            clear_dt: true,
            optical_duplicate_pixel_distance: Some(100),
            compression_level: None,
            reference_sequence: None,
            tmp_dir: None,
            program_record_id: Some("MarkDuplicates".into()),
            program_group_name: None,
            program_group_version: None,
            program_group_command_line: None,
            comments: Vec::new(),
            max_records_in_ram: None,
        };
        let parser = ReadNameLocationParser::from_config(&config).unwrap();
        let processing = ExternalDuplicateProcessingConfig {
            config: &config,
            read_name_parser: &parser,
            track_duplicate_set_histogram: true,
        };
        let mut libraries = LibraryRegistry::new();
        let lib_id = libraries.intern("lib").unwrap();
        let mut rg_registry = ReadGroupRegistry::default();
        let rg_id = rg_registry.intern(b"rg1");
        let tmp = tempdir().unwrap();
        let mut pairs =
            external_unordered_sorter_with_bytes(tmp.path(), "compact-opt", 128).unwrap();
        let mut key = Vec::new();
        let mut payload = Vec::new();

        let templates = [
            (0_u64, 1_u64, b"SIM:1:FC:1:1101:5000:5000".as_slice()),
            (2, 3, b"SIM:1:FC:1:1101:100:100".as_slice()),
            (4, 5, b"SIM:1:FC:1:1101:120:120".as_slice()),
        ];
        for &(ord1, ord2, qname) in &templates {
            let first = PendingMate {
                ordinal: ord1,
                library_id: lib_id,
                rg_id,
                flags: 99,
                reference_id: 0,
                position: 100,
                mate_reference_id: 0,
                unclipped_position: 100,
                quality_score: 500,
                barcode: ExternalBarcodeValues::empty(),
            };
            let second = PendingMate {
                ordinal: ord2,
                library_id: lib_id,
                rg_id,
                flags: 147,
                reference_id: 0,
                position: 300,
                mate_reference_id: 0,
                unclipped_position: 350,
                quality_score: 500,
                barcode: ExternalBarcodeValues::empty(),
            };
            let first_is_left = compact_pair_key_into(&mut key, &first, &second, false);
            append_compact_pair(
                &mut payload,
                &first,
                &second,
                parser.coordinates_i16(qname),
                first_is_left,
                false,
            );
            pairs.push_slice(&key, &payload).unwrap();
        }
        let mut summary = libraries.summary(lib_id).clone();
        let mut decisions = DecisionStore::new(6, &config, tmp.path()).unwrap();
        process_compact_pair_groups(
            pairs,
            &mut decisions,
            &mut summary,
            &mut libraries,
            &processing,
            &rg_registry,
            false,
            None,
        )
        .unwrap();
        assert_eq!(summary.duplicate_pair_records, 4);
        assert_eq!(summary.read_pair_optical_duplicates, 1);

        let decision_path = tmp.path().join("decisions.bin");
        let DecisionStore::External(dec_sorter) = decisions else {
            panic!("expected external decision store");
        };
        write_external_duplicate_ordinals(*dec_sorter, &decision_path).unwrap();
        let mut reader = File::open(&decision_path).unwrap();
        let mut rows = Vec::new();
        while let Some(item) = read_external_duplicate_decision(&mut reader).unwrap() {
            rows.push(item);
        }
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[2].1.flags & EXTERNAL_DECISION_DUPLICATE, 0);
        assert_eq!(rows[2].1.duplicate_set_index, Some(2));
        assert_eq!(rows[2].1.duplicate_set_size, Some(3));
        assert_ne!(rows[0].1.flags & EXTERNAL_DECISION_DUPLICATE, 0);
        assert_eq!(rows[0].1.flags & EXTERNAL_DECISION_OPTICAL, 0);
        assert_ne!(rows[4].1.flags & EXTERNAL_DECISION_DUPLICATE, 0);
        assert_ne!(rows[4].1.flags & EXTERNAL_DECISION_OPTICAL, 0);
    }
}
