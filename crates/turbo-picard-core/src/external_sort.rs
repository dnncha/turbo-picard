use crate::merge_tree::MergeTree;
use crate::sort_error::SortError;
use crate::spill_codec;
use crate::temp_runs::OwnedRuns;
use std::cmp::Ordering;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

static SORTER_ID: AtomicU64 = AtomicU64::new(0);

const DEFAULT_MAX_RECORDS: usize = 500_000;
const DEFAULT_MAX_BYTES: usize = 256 * 1024 * 1024;
const DEFAULT_MERGE_FAN_IN: usize = 32;
const PARALLEL_SORT_THRESHOLD: usize = 16_384;
const COMPRESSED_RUN_MAGIC: [u8; 4] = *b"TPZ1";
const COMPRESSED_FLAG_OMIT_ORDINAL: u8 = 0x01;
const COMPRESSED_BLOCK_RAW_BYTES: usize = 64 * 1024;
const MAX_COMPRESSED_BLOCK_BYTES: usize = 256 * 1024 * 1024;
const CODEC_RAW: u8 = 0;
const CODEC_LZ4: u8 = 1;

#[derive(Debug, Clone)]
pub struct ExternalSortConfig {
    pub tmp_dir: PathBuf,
    pub max_records_in_ram: usize,
    pub max_bytes_in_ram: usize,
    pub merge_fan_in: usize,
    pub threads: usize,
    pub prefix: String,
    pub compress_runs: bool,
    pub stable_order: bool,
}

impl ExternalSortConfig {
    pub fn new(tmp_dir: impl Into<PathBuf>) -> Self {
        Self {
            tmp_dir: tmp_dir.into(),
            max_records_in_ram: DEFAULT_MAX_RECORDS,
            max_bytes_in_ram: DEFAULT_MAX_BYTES,
            merge_fan_in: DEFAULT_MERGE_FAN_IN,
            threads: 1,
            prefix: "turbo-picard-sort".to_string(),
            compress_runs: false,
            stable_order: true,
        }
    }
}

const SORT_IO_BUFFER_BYTES: usize = 1 << 18;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExternalSortMetrics {
    pub spills: usize,
    pub max_resident_records: usize,
    pub max_estimated_bytes: usize,
    pub run_count: usize,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortItem {
    pub key: Vec<u8>,
    pub ordinal: u64,
    pub payload: Vec<u8>,
}

impl SortItem {
    fn new(key: Vec<u8>, ordinal: u64, payload: Vec<u8>) -> Self {
        Self {
            key,
            ordinal,
            payload,
        }
    }

    #[cfg(test)]
    fn estimated_bytes(&self) -> usize {
        size_of::<Self>()
            .saturating_add(self.key.capacity())
            .saturating_add(self.payload.capacity())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ArenaEntry {
    key_offset: usize,
    key_len: u32,
    payload_len: u32,
    ordinal: u64,
}

impl ArenaEntry {
    fn key<'a>(&self, arena: &'a [u8]) -> &'a [u8] {
        let start = self.key_offset;
        let end = start + self.key_len as usize;
        &arena[start..end]
    }

    fn payload<'a>(&self, arena: &'a [u8]) -> &'a [u8] {
        let start = self.key_offset + self.key_len as usize;
        let end = start + self.payload_len as usize;
        &arena[start..end]
    }
}

pub struct ExternalSorter {
    config: ExternalSortConfig,
    arena: Vec<u8>,
    entries: Vec<ArenaEntry>,
    already_sorted: bool,
    runs: Vec<PathBuf>,
    owned_runs: OwnedRuns,
    next_ordinal: u64,
    metrics: ExternalSortMetrics,
    instance_id: u64,
    next_run_index: u64,
}

impl ExternalSorter {
    pub fn new(config: ExternalSortConfig) -> Result<Self, SortError> {
        fs::create_dir_all(&config.tmp_dir)?;
        Ok(Self {
            config,
            arena: Vec::new(),
            entries: Vec::new(),
            already_sorted: true,
            runs: Vec::new(),
            owned_runs: OwnedRuns::default(),
            next_ordinal: 0,
            metrics: ExternalSortMetrics::default(),
            instance_id: SORTER_ID.fetch_add(1, AtomicOrdering::Relaxed),
            next_run_index: 0,
        })
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "preserves existing owned-Vec API; prefer push_slice to avoid allocations"
    )]
    pub fn push(&mut self, key: Vec<u8>, payload: Vec<u8>) -> Result<(), SortError> {
        self.push_slice(&key, &payload)
    }

    pub fn push_slice(&mut self, key: &[u8], payload: &[u8]) -> Result<(), SortError> {
        let key_len = u32::try_from(key.len()).map_err(|_| SortError::PayloadTooLarge)?;
        let payload_len = u32::try_from(payload.len()).map_err(|_| SortError::PayloadTooLarge)?;
        let item_data_bytes = key.len().saturating_add(payload.len());
        let budget = self.config.max_bytes_in_ram.max(1);
        let entry_size = size_of::<ArenaEntry>();
        let required_arena_len = self.arena.len().saturating_add(item_data_bytes);

        if self.entries.len() < self.entries.capacity()
            && required_arena_len <= self.arena.capacity()
        {
            if self.already_sorted
                && let Some(last) = self.entries.last()
                && last.key(&self.arena) > key
            {
                self.already_sorted = false;
            }
            let key_offset = self.arena.len();
            self.arena.extend_from_slice(key);
            self.arena.extend_from_slice(payload);
            let ordinal = self.next_ordinal;
            self.next_ordinal = self.next_ordinal.wrapping_add(1);
            self.entries.push(ArenaEntry {
                key_offset,
                key_len,
                payload_len,
                ordinal,
            });
            let estimated_bytes = self
                .arena
                .capacity()
                .saturating_add(self.entries.capacity().saturating_mul(entry_size));
            self.metrics.max_resident_records =
                self.metrics.max_resident_records.max(self.entries.len());
            self.metrics.max_estimated_bytes =
                self.metrics.max_estimated_bytes.max(estimated_bytes);
            if self.entries.len() >= self.config.max_records_in_ram.max(1)
                || estimated_bytes > budget
            {
                self.spill_current_run()?;
                if self
                    .arena
                    .capacity()
                    .saturating_add(self.entries.capacity().saturating_mul(entry_size))
                    > budget
                {
                    self.arena = Vec::new();
                    self.entries = Vec::new();
                }
            }
            return Ok(());
        }

        let next_entries_cap = if self.entries.len() == self.entries.capacity() {
            self.entries
                .capacity()
                .saturating_mul(2)
                .max(4)
                .min(self.config.max_records_in_ram.max(1))
                .min(budget.saturating_sub(required_arena_len) / entry_size)
                .max(self.entries.len().saturating_add(1))
        } else {
            self.entries.capacity()
        };
        let next_arena_cap = if required_arena_len > self.arena.capacity() {
            self.arena
                .capacity()
                .saturating_mul(2)
                .max(64)
                .min(budget.saturating_sub(next_entries_cap.saturating_mul(entry_size)))
                .max(required_arena_len)
        } else {
            self.arena.capacity()
        };
        let projected_bytes =
            next_arena_cap.saturating_add(next_entries_cap.saturating_mul(entry_size));
        if !self.entries.is_empty() && projected_bytes > budget {
            self.spill_current_run()?;
        }

        let entries_bytes = self.entries.capacity().saturating_mul(entry_size);
        let arena_bytes = self.arena.capacity();
        if self.entries.is_empty()
            && (arena_bytes.saturating_add(entries_bytes) > budget
                || item_data_bytes.saturating_add(entry_size) > budget)
        {
            self.arena = Vec::new();
            self.entries = Vec::new();
        }

        let required_arena_len = self.arena.len().saturating_add(item_data_bytes);
        let target_entries_cap = if self.entries.len() == self.entries.capacity() {
            let remaining_for_entries = budget.saturating_sub(required_arena_len);
            self.entries
                .capacity()
                .saturating_mul(2)
                .max(4)
                .min(self.config.max_records_in_ram.max(1))
                .min(remaining_for_entries / entry_size)
                .max(self.entries.len().saturating_add(1))
        } else {
            self.entries.capacity()
        };
        if target_entries_cap > self.entries.capacity() {
            self.entries
                .try_reserve_exact(target_entries_cap - self.entries.len())?;
        }
        let entries_cap_bytes = self.entries.capacity().saturating_mul(entry_size);
        if required_arena_len > self.arena.capacity() {
            let target_arena_cap = self
                .arena
                .capacity()
                .saturating_mul(2)
                .max(64)
                .min(budget.saturating_sub(entries_cap_bytes))
                .max(required_arena_len);
            self.arena
                .try_reserve_exact(target_arena_cap - self.arena.len())?;
        }

        if self.already_sorted
            && let Some(last) = self.entries.last()
            && last.key(&self.arena) > key
        {
            self.already_sorted = false;
        }

        let key_offset = self.arena.len();
        self.arena.extend_from_slice(key);
        self.arena.extend_from_slice(payload);
        let ordinal = self.next_ordinal;
        self.next_ordinal = self.next_ordinal.wrapping_add(1);
        self.entries.push(ArenaEntry {
            key_offset,
            key_len,
            payload_len,
            ordinal,
        });

        let estimated_bytes = self
            .arena
            .capacity()
            .saturating_add(self.entries.capacity().saturating_mul(entry_size));
        self.metrics.max_resident_records =
            self.metrics.max_resident_records.max(self.entries.len());
        self.metrics.max_estimated_bytes = self.metrics.max_estimated_bytes.max(estimated_bytes);
        if self.entries.len() >= self.config.max_records_in_ram.max(1) || estimated_bytes > budget {
            self.spill_current_run()?;
            if self
                .arena
                .capacity()
                .saturating_add(self.entries.capacity().saturating_mul(entry_size))
                > budget
            {
                self.arena = Vec::new();
                self.entries = Vec::new();
            }
        }
        Ok(())
    }

    pub fn finish_slices(
        mut self,
        mut emit: impl FnMut(&[u8], &[u8]) -> Result<(), SortError>,
    ) -> Result<ExternalSortMetrics, SortError> {
        if self.runs.is_empty() {
            if !self.already_sorted {
                sort_entries(&mut self.entries, &self.arena, self.config.threads);
            }
            self.metrics.run_count = usize::from(!self.entries.is_empty());
            for entry in &self.entries {
                emit(entry.key(&self.arena), entry.payload(&self.arena))?;
            }
            return Ok(self.metrics);
        }

        self.spill_current_run()?;
        self.arena = Vec::new();
        self.entries = Vec::new();
        let mut runs = std::mem::take(&mut self.runs);
        let compress_runs = self.config.compress_runs;
        while runs.len() > self.config.merge_fan_in.max(2) {
            runs = self.merge_pass(&runs)?;
        }
        let merge_result =
            merge_runs_parts(&runs, compress_runs, |item| emit(&item.key, &item.payload));
        for run in runs {
            let _ = self.owned_runs.remove(&run);
        }
        merge_result?;
        Ok(self.metrics)
    }

    pub fn finish_into(
        mut self,
        mut emit: impl FnMut(SortItem) -> Result<(), SortError>,
    ) -> Result<ExternalSortMetrics, SortError> {
        if self.runs.is_empty() {
            if !self.already_sorted {
                sort_entries(&mut self.entries, &self.arena, self.config.threads);
            }
            self.metrics.run_count = usize::from(!self.entries.is_empty());
            for entry in &self.entries {
                emit(SortItem::new(
                    entry.key(&self.arena).to_vec(),
                    entry.ordinal,
                    entry.payload(&self.arena).to_vec(),
                ))?;
            }
            return Ok(self.metrics);
        }

        self.spill_current_run()?;
        self.arena = Vec::new();
        self.entries = Vec::new();
        let mut runs = std::mem::take(&mut self.runs);
        let compress_runs = self.config.compress_runs;
        while runs.len() > self.config.merge_fan_in.max(2) {
            runs = self.merge_pass(&runs)?;
        }
        let merge_result = merge_runs_parts(&runs, compress_runs, |item| {
            emit(SortItem::new(
                item.key.clone(),
                item.ordinal,
                item.payload.clone(),
            ))
        });
        for run in runs {
            let _ = self.owned_runs.remove(&run);
        }
        merge_result?;
        Ok(self.metrics)
    }

    pub fn metrics(&self) -> ExternalSortMetrics {
        self.metrics
    }

    fn spill_current_run(&mut self) -> Result<(), SortError> {
        if self.entries.is_empty() {
            return Ok(());
        }
        if !self.already_sorted {
            sort_entries(&mut self.entries, &self.arena, self.config.threads);
        }
        let path = self.create_run_path()?;
        let bytes = if self.config.compress_runs {
            write_compressed_run(
                &path,
                &self.entries,
                &self.arena,
                self.config.threads,
                !self.config.stable_order,
            )?
        } else {
            write_run(&path, &self.entries, &self.arena)?
        };
        self.metrics.bytes_written = self.metrics.bytes_written.saturating_add(bytes);
        self.metrics.spills += 1;
        self.metrics.run_count += 1;
        self.runs.push(path);
        self.entries.clear();
        self.arena.clear();
        self.already_sorted = true;
        Ok(())
    }

    fn merge_pass(&mut self, runs: &[PathBuf]) -> Result<Vec<PathBuf>, SortError> {
        let fan_in = self.config.merge_fan_in.max(2);
        let compress_runs = self.config.compress_runs;
        let omit_ordinal = !self.config.stable_order;
        let mut merged = Vec::new();
        for chunk in runs.chunks(fan_in) {
            if chunk.len() == 1 {
                merged.push(chunk[0].clone());
                continue;
            }
            let output = self.create_run_path()?;
            let bytes = merge_runs_to_file(chunk, &output, compress_runs, omit_ordinal)?;
            self.metrics.bytes_written = self.metrics.bytes_written.saturating_add(bytes);
            self.metrics.run_count += 1;
            merged.push(output);
            for run in chunk {
                self.owned_runs.remove(run)?;
            }
        }
        Ok(merged)
    }

    fn create_run_path(&mut self) -> Result<PathBuf, SortError> {
        loop {
            let path = self.config.tmp_dir.join(format!(
                "{}-{}-{}-{}.run",
                self.config.prefix,
                process::id(),
                self.instance_id,
                self.next_run_index
            ));
            self.next_run_index += 1;
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => {
                    self.owned_runs.register(&path);
                    return Ok(path);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

pub(crate) fn reserve_run_slot<T>(
    items: &mut Vec<T>,
    buffer_bytes: usize,
    max_bytes: usize,
    max_records: usize,
) -> Result<(), SortError> {
    let item_size = size_of::<T>().max(1);
    let budget = max_bytes.max(1);
    if items.is_empty()
        && buffer_bytes.saturating_add(items.capacity().saturating_mul(item_size)) > budget
    {
        *items = Vec::new();
    }
    if items.len() == items.capacity() {
        let required = items.len().saturating_add(1);
        let capacity = items
            .capacity()
            .saturating_mul(2)
            .max(4)
            .min(max_records.max(1))
            .min(budget.saturating_sub(buffer_bytes) / item_size)
            .max(required);
        items.try_reserve_exact(capacity - items.len())?;
    }
    Ok(())
}

fn compare_entries(left: &ArenaEntry, right: &ArenaEntry, arena: &[u8]) -> Ordering {
    left.key(arena)
        .cmp(right.key(arena))
        .then_with(|| left.ordinal.cmp(&right.ordinal))
}

fn sort_entries(entries: &mut Vec<ArenaEntry>, arena: &[u8], threads: usize) {
    let worker_count = if threads > 1 && entries.len() >= PARALLEL_SORT_THRESHOLD {
        threads
            .min(entries.len() / (PARALLEL_SORT_THRESHOLD / 2))
            .max(1)
    } else {
        1
    };
    if worker_count <= 1 {
        entries.sort_unstable_by(|left, right| compare_entries(left, right, arena));
        return;
    }

    let chunk_len = entries.len().div_ceil(worker_count);
    std::thread::scope(|scope| {
        for chunk in entries.chunks_mut(chunk_len) {
            scope.spawn(move || {
                chunk.sort_unstable_by(|left, right| compare_entries(left, right, arena));
            });
        }
    });

    let slices: Vec<&[ArenaEntry]> = entries.chunks(chunk_len).collect();
    let mut offsets = vec![0_usize; slices.len()];
    let mut heads: Vec<Option<ArenaEntry>> = slices.iter().map(|s| s.first().copied()).collect();
    let mut tree = MergeTree::new(&heads, |left, right| compare_entries(left, right, arena));
    let mut merged = Vec::with_capacity(entries.len());
    while let Some(chunk_index) = tree.winner() {
        if let Some(entry) = heads[chunk_index].take() {
            merged.push(entry);
        }
        offsets[chunk_index] += 1;
        heads[chunk_index] = slices[chunk_index].get(offsets[chunk_index]).copied();
        tree.update(chunk_index, &heads, |left, right| {
            compare_entries(left, right, arena)
        });
    }
    drop(slices);
    *entries = merged;
}

fn compare_items(left: &SortItem, right: &SortItem) -> Ordering {
    left.key
        .cmp(&right.key)
        .then_with(|| left.ordinal.cmp(&right.ordinal))
}

fn write_run(path: &Path, entries: &[ArenaEntry], arena: &[u8]) -> Result<u64, SortError> {
    let mut writer = BufWriter::with_capacity(SORT_IO_BUFFER_BYTES, File::create(path)?);
    let mut bytes = 0_u64;
    for entry in entries {
        bytes += write_item_parts(
            &mut writer,
            entry.key(arena),
            entry.ordinal,
            entry.payload(arena),
        )?;
    }
    writer.flush()?;
    Ok(bytes)
}

fn write_item_parts(
    writer: &mut impl Write,
    key: &[u8],
    ordinal: u64,
    payload: &[u8],
) -> io::Result<u64> {
    let key_len = u32::try_from(key.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "sort key too large"))?;
    let payload_len = u64::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "sort payload too large"))?;
    let mut header = [0_u8; 20];
    header[..4].copy_from_slice(&key_len.to_le_bytes());
    header[4..12].copy_from_slice(&payload_len.to_le_bytes());
    header[12..20].copy_from_slice(&ordinal.to_le_bytes());
    writer.write_all(&header)?;
    writer.write_all(key)?;
    writer.write_all(payload)?;
    Ok(20 + u64::from(key_len) + payload_len)
}

#[cfg(test)]
fn write_item(writer: &mut impl Write, item: &SortItem) -> io::Result<u64> {
    write_item_parts(writer, &item.key, item.ordinal, &item.payload)
}

fn read_item_into(reader: &mut impl Read, item: &mut SortItem) -> Result<bool, SortError> {
    let mut header = [0_u8; 20];
    match reader.read_exact(&mut header[..1]) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
        Err(error) => return Err(error.into()),
    }
    reader.read_exact(&mut header[1..])?;
    let key_len = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
    let payload_len = usize::try_from(u64::from_le_bytes([
        header[4], header[5], header[6], header[7], header[8], header[9], header[10], header[11],
    ]))
    .map_err(|_| SortError::PayloadTooLarge)?;
    item.ordinal = u64::from_le_bytes([
        header[12], header[13], header[14], header[15], header[16], header[17], header[18],
        header[19],
    ]);
    item.key.resize(key_len, 0);
    item.payload.resize(payload_len, 0);
    reader.read_exact(&mut item.key)?;
    reader.read_exact(&mut item.payload)?;
    Ok(true)
}

#[cfg(test)]
fn read_item(reader: &mut impl Read) -> Result<Option<SortItem>, SortError> {
    let mut item = SortItem::new(Vec::new(), 0, Vec::new());
    if read_item_into(reader, &mut item)? {
        Ok(Some(item))
    } else {
        Ok(None)
    }
}

struct CompressedRunReader {
    reader: BufReader<File>,
    omit_ordinal: bool,
    raw_block: Vec<u8>,
    offset: usize,
    prev_key: Vec<u8>,
    compressed_buf: Vec<u8>,
}

impl CompressedRunReader {
    fn open(path: &Path) -> Result<Self, SortError> {
        let mut reader = BufReader::with_capacity(SORT_IO_BUFFER_BYTES, File::open(path)?);
        let mut header = [0_u8; 5];
        reader.read_exact(&mut header)?;
        if header[..4] != COMPRESSED_RUN_MAGIC || (header[4] & !COMPRESSED_FLAG_OMIT_ORDINAL) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid compressed sort run header",
            )
            .into());
        }
        Ok(Self {
            reader,
            omit_ordinal: header[4] & COMPRESSED_FLAG_OMIT_ORDINAL != 0,
            raw_block: Vec::new(),
            offset: 0,
            prev_key: Vec::new(),
            compressed_buf: Vec::new(),
        })
    }

    fn read_next_block(&mut self) -> Result<bool, SortError> {
        let mut raw_len_bytes = [0_u8; 4];
        self.reader.read_exact(&mut raw_len_bytes)?;
        let raw_len = u32::from_le_bytes(raw_len_bytes) as usize;
        if raw_len == 0 {
            let mut trailing = [0_u8; 1];
            if self.reader.read(&mut trailing)? != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "trailing bytes after compressed sort run end marker",
                )
                .into());
            }
            return Ok(false);
        }
        if raw_len > MAX_COMPRESSED_BLOCK_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid compressed sort block length",
            )
            .into());
        }
        let mut frame_tail = [0_u8; 5];
        self.reader.read_exact(&mut frame_tail)?;
        let stored_len =
            u32::from_le_bytes([frame_tail[0], frame_tail[1], frame_tail[2], frame_tail[3]])
                as usize;
        let codec = frame_tail[4];
        match codec {
            CODEC_RAW => {
                if stored_len != raw_len {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "raw block length mismatch",
                    )
                    .into());
                }
                self.raw_block.resize(raw_len, 0);
                self.reader.read_exact(&mut self.raw_block)?;
            }
            CODEC_LZ4 => {
                if stored_len == 0 || stored_len > raw_len {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "compressed block length invalid",
                    )
                    .into());
                }
                self.compressed_buf.resize(stored_len, 0);
                self.reader.read_exact(&mut self.compressed_buf)?;
                spill_codec::decompress_block(&self.compressed_buf, raw_len, &mut self.raw_block)?;
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unknown compressed block codec",
                )
                .into());
            }
        }
        self.offset = 0;
        self.prev_key.clear();
        Ok(true)
    }

    fn read_item_into(&mut self, item: &mut SortItem) -> Result<bool, SortError> {
        while self.offset == self.raw_block.len() {
            if !self.read_next_block()? {
                return Ok(false);
            }
        }
        let shared = usize::try_from(spill_codec::read_varint_u64(
            &self.raw_block,
            &mut self.offset,
        )?)
        .map_err(|_| SortError::PayloadTooLarge)?;
        let suffix_len = usize::try_from(spill_codec::read_varint_u64(
            &self.raw_block,
            &mut self.offset,
        )?)
        .map_err(|_| SortError::PayloadTooLarge)?;
        let payload_len = usize::try_from(spill_codec::read_varint_u64(
            &self.raw_block,
            &mut self.offset,
        )?)
        .map_err(|_| SortError::PayloadTooLarge)?;
        item.ordinal = if self.omit_ordinal {
            0
        } else {
            spill_codec::read_varint_u64(&self.raw_block, &mut self.offset)?
        };
        if shared > self.prev_key.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid prefix key compression offset",
            )
            .into());
        }
        let suffix_end = self
            .offset
            .checked_add(suffix_len)
            .ok_or(SortError::PayloadTooLarge)?;
        let payload_end = suffix_end
            .checked_add(payload_len)
            .ok_or(SortError::PayloadTooLarge)?;
        if payload_end > self.raw_block.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated compressed sort item",
            )
            .into());
        }

        let key_len = shared
            .checked_add(suffix_len)
            .ok_or(SortError::PayloadTooLarge)?;
        item.key.resize(key_len, 0);
        item.key[..shared].copy_from_slice(&self.prev_key[..shared]);
        item.key[shared..key_len].copy_from_slice(&self.raw_block[self.offset..suffix_end]);

        item.payload.resize(payload_len, 0);
        item.payload
            .copy_from_slice(&self.raw_block[suffix_end..payload_end]);

        self.prev_key.clear();
        self.prev_key.extend_from_slice(&item.key);
        self.offset = payload_end;
        Ok(true)
    }
}

struct CompressedBlockFrame {
    raw_len: u32,
    codec: u8,
    bytes: Vec<u8>,
}

struct CompressedRunWriter {
    writer: BufWriter<File>,
    omit_ordinal: bool,
    raw_block: Vec<u8>,
    compressed_buf: Vec<u8>,
    prev_key: Vec<u8>,
    bytes_written: u64,
}

impl CompressedRunWriter {
    fn create(path: &Path, omit_ordinal: bool) -> Result<Self, SortError> {
        let mut writer = BufWriter::with_capacity(SORT_IO_BUFFER_BYTES, File::create(path)?);
        let header = [
            COMPRESSED_RUN_MAGIC[0],
            COMPRESSED_RUN_MAGIC[1],
            COMPRESSED_RUN_MAGIC[2],
            COMPRESSED_RUN_MAGIC[3],
            u8::from(omit_ordinal),
        ];
        writer.write_all(&header)?;
        Ok(Self {
            writer,
            omit_ordinal,
            raw_block: Vec::with_capacity(COMPRESSED_BLOCK_RAW_BYTES),
            compressed_buf: Vec::with_capacity(COMPRESSED_BLOCK_RAW_BYTES),
            prev_key: Vec::new(),
            bytes_written: header.len() as u64,
        })
    }

    fn write_item(&mut self, key: &[u8], ordinal: u64, payload: &[u8]) -> Result<(), SortError> {
        let approx_item_len = 8_usize
            .saturating_add(key.len())
            .saturating_add(payload.len());
        if !self.raw_block.is_empty()
            && self.raw_block.len().saturating_add(approx_item_len) > COMPRESSED_BLOCK_RAW_BYTES
        {
            self.flush_block()?;
        }
        encode_compressed_item(
            &mut self.raw_block,
            &mut self.prev_key,
            key,
            payload,
            ordinal,
            self.omit_ordinal,
        );
        if self.raw_block.len() >= COMPRESSED_BLOCK_RAW_BYTES {
            self.flush_block()?;
        }
        Ok(())
    }

    fn flush_block(&mut self) -> Result<(), SortError> {
        if self.raw_block.is_empty() {
            return Ok(());
        }
        let raw_len =
            u32::try_from(self.raw_block.len()).map_err(|_| SortError::PayloadTooLarge)?;
        spill_codec::compress_block(&self.raw_block, &mut self.compressed_buf);
        let (codec, stored) = if !self.compressed_buf.is_empty()
            && self.compressed_buf.len() < self.raw_block.len()
        {
            (CODEC_LZ4, self.compressed_buf.as_slice())
        } else {
            (CODEC_RAW, self.raw_block.as_slice())
        };
        let written = write_compressed_frame(&mut self.writer, raw_len, codec, stored)?;
        self.bytes_written = self.bytes_written.saturating_add(written);
        self.raw_block.clear();
        self.prev_key.clear();
        Ok(())
    }

    fn finish(mut self) -> Result<u64, SortError> {
        self.flush_block()?;
        self.writer.write_all(&0_u32.to_le_bytes())?;
        self.bytes_written = self.bytes_written.saturating_add(4);
        self.writer.flush()?;
        Ok(self.bytes_written)
    }
}

fn encode_compressed_item(
    raw: &mut Vec<u8>,
    prev_key: &mut Vec<u8>,
    key: &[u8],
    payload: &[u8],
    ordinal: u64,
    omit_ordinal: bool,
) {
    let shared = spill_codec::common_prefix_len(prev_key, key);
    spill_codec::write_varint_u64(raw, shared as u64);
    spill_codec::write_varint_u64(raw, (key.len() - shared) as u64);
    spill_codec::write_varint_u64(raw, payload.len() as u64);
    if !omit_ordinal {
        spill_codec::write_varint_u64(raw, ordinal);
    }
    raw.extend_from_slice(&key[shared..]);
    raw.extend_from_slice(payload);
    prev_key.clear();
    prev_key.extend_from_slice(key);
}

fn write_compressed_frame(
    writer: &mut impl Write,
    raw_len: u32,
    codec: u8,
    stored: &[u8],
) -> Result<u64, SortError> {
    let stored_len = u32::try_from(stored.len()).map_err(|_| SortError::PayloadTooLarge)?;
    let mut frame_header = [0_u8; 9];
    frame_header[..4].copy_from_slice(&raw_len.to_le_bytes());
    frame_header[4..8].copy_from_slice(&stored_len.to_le_bytes());
    frame_header[8] = codec;
    writer.write_all(&frame_header)?;
    writer.write_all(stored)?;
    Ok(9_u64 + u64::from(stored_len))
}

fn build_compressed_block_frame(
    entries: &[ArenaEntry],
    arena: &[u8],
    omit_ordinal: bool,
    raw: &mut Vec<u8>,
    compressed: &mut Vec<u8>,
    prev_key: &mut Vec<u8>,
) -> Result<(u32, u8), SortError> {
    raw.clear();
    prev_key.clear();
    for entry in entries {
        encode_compressed_item(
            raw,
            prev_key,
            entry.key(arena),
            entry.payload(arena),
            entry.ordinal,
            omit_ordinal,
        );
    }
    let raw_len = u32::try_from(raw.len()).map_err(|_| SortError::PayloadTooLarge)?;
    spill_codec::compress_block(raw, compressed);
    let codec = if !compressed.is_empty() && compressed.len() < raw.len() {
        CODEC_LZ4
    } else {
        CODEC_RAW
    };
    Ok((raw_len, codec))
}

fn write_compressed_run(
    path: &Path,
    entries: &[ArenaEntry],
    arena: &[u8],
    threads: usize,
    omit_ordinal: bool,
) -> Result<u64, SortError> {
    let mut writer = BufWriter::with_capacity(SORT_IO_BUFFER_BYTES, File::create(path)?);
    let header = [
        COMPRESSED_RUN_MAGIC[0],
        COMPRESSED_RUN_MAGIC[1],
        COMPRESSED_RUN_MAGIC[2],
        COMPRESSED_RUN_MAGIC[3],
        u8::from(omit_ordinal),
    ];
    writer.write_all(&header)?;
    let mut bytes_written = header.len() as u64;

    let mut ranges = Vec::new();
    let mut start = 0_usize;
    let mut approx_bytes = 0_usize;
    for (index, entry) in entries.iter().enumerate() {
        let est = 8_usize
            .saturating_add(entry.key_len as usize)
            .saturating_add(entry.payload_len as usize);
        if index > start && approx_bytes.saturating_add(est) > COMPRESSED_BLOCK_RAW_BYTES {
            ranges.push(start..index);
            start = index;
            approx_bytes = 0;
        }
        approx_bytes = approx_bytes.saturating_add(est);
    }
    if start < entries.len() {
        ranges.push(start..entries.len());
    }

    let worker_threads = threads.max(1);
    if worker_threads <= 1 || ranges.len() < 2 {
        let mut raw = Vec::with_capacity(COMPRESSED_BLOCK_RAW_BYTES);
        let mut compressed = Vec::with_capacity(COMPRESSED_BLOCK_RAW_BYTES);
        let mut prev_key = Vec::new();
        for range in ranges {
            let (raw_len, codec) = build_compressed_block_frame(
                &entries[range],
                arena,
                omit_ordinal,
                &mut raw,
                &mut compressed,
                &mut prev_key,
            )?;
            let stored = if codec == CODEC_LZ4 {
                compressed.as_slice()
            } else {
                raw.as_slice()
            };
            bytes_written = bytes_written.saturating_add(write_compressed_frame(
                &mut writer,
                raw_len,
                codec,
                stored,
            )?);
        }
    } else {
        let batch_size = worker_threads.saturating_mul(16).max(2);
        for batch in ranges.chunks(batch_size) {
            let active_workers = worker_threads.min(batch.len());
            let per_worker = batch.len().div_ceil(active_workers);
            let results: Vec<Result<Vec<CompressedBlockFrame>, SortError>> =
                std::thread::scope(|scope| {
                    let handles: Vec<_> = batch
                        .chunks(per_worker)
                        .map(|worker_ranges| {
                            scope.spawn(move || {
                                let mut raw = Vec::with_capacity(COMPRESSED_BLOCK_RAW_BYTES);
                                let mut compressed = Vec::with_capacity(COMPRESSED_BLOCK_RAW_BYTES);
                                let mut prev_key = Vec::new();
                                let mut frames = Vec::with_capacity(worker_ranges.len());
                                for range in worker_ranges {
                                    let (raw_len, codec) = build_compressed_block_frame(
                                        &entries[range.clone()],
                                        arena,
                                        omit_ordinal,
                                        &mut raw,
                                        &mut compressed,
                                        &mut prev_key,
                                    )?;
                                    let bytes = if codec == CODEC_LZ4 {
                                        compressed.clone()
                                    } else {
                                        raw.clone()
                                    };
                                    frames.push(CompressedBlockFrame {
                                        raw_len,
                                        codec,
                                        bytes,
                                    });
                                }
                                Ok(frames)
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|handle| {
                            handle.join().unwrap_or_else(|_| {
                                Err(SortError::Sink(
                                    "block compression worker failed".to_string(),
                                ))
                            })
                        })
                        .collect()
                });
            for frames_result in results {
                for frame in frames_result? {
                    bytes_written = bytes_written.saturating_add(write_compressed_frame(
                        &mut writer,
                        frame.raw_len,
                        frame.codec,
                        &frame.bytes,
                    )?);
                }
            }
        }
    }

    writer.write_all(&0_u32.to_le_bytes())?;
    bytes_written = bytes_written.saturating_add(4);
    writer.flush()?;
    Ok(bytes_written)
}

enum RunReader {
    Raw(BufReader<File>),
    Compressed(Box<CompressedRunReader>),
}

impl RunReader {
    fn open(path: &Path, compressed: bool) -> Result<Self, SortError> {
        if compressed {
            Ok(Self::Compressed(Box::new(CompressedRunReader::open(path)?)))
        } else {
            Ok(Self::Raw(BufReader::with_capacity(
                SORT_IO_BUFFER_BYTES,
                File::open(path)?,
            )))
        }
    }

    fn read_item_into(&mut self, item: &mut SortItem) -> Result<bool, SortError> {
        match self {
            Self::Raw(reader) => read_item_into(reader, item),
            Self::Compressed(reader) => reader.read_item_into(item),
        }
    }
}

fn merge_runs_to_file(
    runs: &[PathBuf],
    output: &Path,
    compressed: bool,
    omit_ordinal: bool,
) -> Result<u64, SortError> {
    if compressed {
        let mut writer = CompressedRunWriter::create(output, omit_ordinal)?;
        merge_runs_parts(runs, true, |item| {
            writer.write_item(&item.key, item.ordinal, &item.payload)
        })?;
        writer.finish()
    } else {
        let mut writer = BufWriter::with_capacity(SORT_IO_BUFFER_BYTES, File::create(output)?);
        let mut bytes = 0_u64;
        merge_runs_parts(runs, false, |item| {
            bytes += write_item_parts(&mut writer, &item.key, item.ordinal, &item.payload)?;
            Ok(())
        })?;
        writer.flush()?;
        Ok(bytes)
    }
}

fn merge_runs_parts(
    runs: &[PathBuf],
    compressed: bool,
    mut emit: impl FnMut(&SortItem) -> Result<(), SortError>,
) -> Result<(), SortError> {
    let mut readers = Vec::with_capacity(runs.len());
    let mut heads = Vec::with_capacity(runs.len());
    for path in runs {
        let mut reader = RunReader::open(path, compressed)?;
        let mut head = SortItem::new(Vec::new(), 0, Vec::new());
        if reader.read_item_into(&mut head)? {
            heads.push(Some(head));
        } else {
            heads.push(None);
        }
        readers.push(reader);
    }
    let mut tree = MergeTree::new(&heads, compare_items);
    while let Some(reader_index) = tree.winner() {
        let mut keep = true;
        if let Some(item) = heads[reader_index].as_mut() {
            emit(item)?;
            keep = readers[reader_index].read_item_into(item)?;
        }
        if !keep {
            heads[reader_index] = None;
        }
        tree.update(reader_index, &heads, compare_items);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("turbo-picard-{name}-{}", process::id()))
    }

    #[test]
    fn run_budget_counts_vector_capacity_at_growth_boundaries() {
        let dir = test_dir("sort-vector-budget");
        let budget = 5 * (size_of::<ArenaEntry>() + 2);
        let mut config = ExternalSortConfig::new(&dir);
        config.max_bytes_in_ram = budget;
        let mut sorter = ExternalSorter::new(config).unwrap();
        for index in 0..40_u8 {
            sorter.push(vec![1], vec![index]).unwrap();
            let allocated =
                sorter.arena.capacity() + sorter.entries.capacity() * size_of::<ArenaEntry>();
            assert!(
                allocated <= budget,
                "allocated {allocated} with budget {budget}"
            );
            assert!(sorter.metrics().max_estimated_bytes <= budget);
        }
        let mut payloads = Vec::new();
        sorter
            .finish_into(|item| {
                payloads.push(item.payload[0]);
                Ok(())
            })
            .unwrap();
        assert_eq!(payloads, (0..40_u8).collect::<Vec<_>>());
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn oversized_items_are_isolated_and_release_retained_metadata() {
        let dir = test_dir("sort-oversized-isolation");
        let mut config = ExternalSortConfig::new(&dir);
        config.max_bytes_in_ram = 1024;
        let mut sorter = ExternalSorter::new(config).unwrap();
        for index in 0..4_u8 {
            sorter.push(vec![1], vec![index]).unwrap();
        }
        sorter.push(vec![0], vec![0_u8; 4096]).unwrap();
        assert_eq!(sorter.metrics().max_resident_records, 4);
        assert_eq!(
            sorter.metrics().max_estimated_bytes,
            4097 + size_of::<ArenaEntry>()
        );
        assert_eq!(sorter.metrics().spills, 2);
        assert_eq!(sorter.entries, [] as [ArenaEntry; 0]);
        assert_eq!(sorter.arena.capacity(), 0);
        let mut ordinals = Vec::new();
        sorter
            .finish_into(|item| {
                ordinals.push(item.ordinal);
                Ok(())
            })
            .unwrap();
        assert_eq!(ordinals, [4, 0, 1, 2, 3]);
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn streams_stable_order_after_multiple_spills() {
        let dir = test_dir("external-sort");
        let _ = fs::remove_dir_all(&dir);
        let mut config = ExternalSortConfig::new(&dir);
        config.max_records_in_ram = 2;
        config.max_bytes_in_ram = usize::MAX;
        let mut sorter = ExternalSorter::new(config).unwrap();
        for (key, payload) in [
            (b"b".as_slice(), b"zero".as_slice()),
            (b"a", b"one"),
            (b"b", b"two"),
            (b"a", b"three"),
        ] {
            sorter.push(key.to_vec(), payload.to_vec()).unwrap();
        }
        let mut output = Vec::new();
        let metrics = sorter
            .finish_into(|item| {
                output.push(String::from_utf8(item.payload).unwrap());
                Ok(())
            })
            .unwrap();
        assert_eq!(output, ["one", "three", "zero", "two"]);
        assert!(metrics.spills >= 2);
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn truncated_run_is_an_error_at_every_byte_boundary() {
        let item = SortItem::new(b"key".to_vec(), 7, b"payload".to_vec());
        let mut bytes = Vec::new();
        write_item(&mut bytes, &item).unwrap();
        assert!(read_item(&mut &b""[..]).unwrap().is_none());
        for end in 1..bytes.len() {
            assert!(
                read_item(&mut &bytes[..end]).is_err(),
                "accepted truncation at {end}"
            );
        }
        assert_eq!(read_item(&mut bytes.as_slice()).unwrap(), Some(item));
    }

    #[test]
    fn intermediate_merge_failure_cleans_all_owned_runs() {
        let dir = test_dir("sort-failed-merge");
        let mut config = ExternalSortConfig::new(&dir);
        config.max_records_in_ram = 1;
        config.merge_fan_in = 2;
        let mut sorter = ExternalSorter::new(config).unwrap();
        for i in 0..5_u8 {
            sorter.push(vec![i], vec![i]).unwrap();
        }
        fs::write(&sorter.runs[0], b"\0\0").unwrap();
        assert!(sorter.finish_into(|_| Ok(())).is_err());
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn memory_estimate_counts_reserved_buffers_and_metadata() {
        let item = SortItem::new(Vec::with_capacity(1024), 0, Vec::with_capacity(2048));
        assert_eq!(item.estimated_bytes(), size_of::<SortItem>() + 3072);
    }

    #[test]
    fn singleton_runs_are_not_rewritten_during_merge_passes() {
        let dir = test_dir("sort-singleton-carry");
        let mut config = ExternalSortConfig::new(&dir);
        config.max_records_in_ram = 1;
        config.merge_fan_in = 2;
        let mut sorter = ExternalSorter::new(config).unwrap();
        for value in (0..5_u8).rev() {
            sorter.push(vec![value], vec![value]).unwrap();
        }
        let mut observed = Vec::new();
        let metrics = sorter
            .finish_into(|item| {
                observed.push(item.payload[0]);
                Ok(())
            })
            .unwrap();
        assert_eq!(observed, [0, 1, 2, 3, 4]);
        assert_eq!(metrics.spills, 5);
        assert_eq!(metrics.run_count, 8);
        assert_eq!(metrics.bytes_written, 13 * 22);
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn equal_keys_remain_stable_with_and_without_spilling() {
        for limit in [1, 2, 7, 100] {
            let dir = test_dir(&format!("sort-equal-keys-{limit}"));
            let mut config = ExternalSortConfig::new(&dir);
            config.max_records_in_ram = limit;
            config.merge_fan_in = 3;
            let mut sorter = ExternalSorter::new(config).unwrap();
            for value in 0..40_u8 {
                sorter.push(vec![1], vec![value]).unwrap();
            }
            let mut observed = Vec::new();
            sorter
                .finish_into(|item| {
                    observed.push(item.payload[0]);
                    Ok(())
                })
                .unwrap();
            assert_eq!(observed, (0..40_u8).collect::<Vec<_>>());
            assert!(fs::read_dir(&dir).unwrap().next().is_none());
            fs::remove_dir(&dir).unwrap();
        }
    }

    #[test]
    fn sink_failure_cleans_merged_and_carried_runs() {
        let dir = test_dir("sort-sink-failure");
        let mut config = ExternalSortConfig::new(&dir);
        config.max_records_in_ram = 1;
        config.merge_fan_in = 2;
        let mut sorter = ExternalSorter::new(config).unwrap();
        for value in 0..5_u8 {
            sorter.push(vec![value], vec![value]).unwrap();
        }
        let error = sorter
            .finish_into(|_| Err(SortError::Sink("sink failed".to_string())))
            .unwrap_err();
        assert_eq!(error.to_string(), "sink failed");
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn parallel_arena_sort_and_finish_slices_match_single_threaded_order() {
        for threads in [1, 4] {
            let dir = test_dir(&format!("sort-parallel-slices-{threads}"));
            let _ = fs::remove_dir_all(&dir);
            let mut config = ExternalSortConfig::new(&dir);
            config.threads = threads;
            let mut sorter = ExternalSorter::new(config).unwrap();
            let mut state = 1_u64;
            let mut expected = Vec::with_capacity(20_000);
            for ordinal in 0..20_000_u64 {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                let key = (state % 500).to_be_bytes();
                let payload = ordinal.to_le_bytes();
                sorter.push_slice(&key, &payload).unwrap();
                expected.push((key, ordinal, payload));
            }
            expected.sort_unstable();
            let mut observed = Vec::with_capacity(20_000);
            sorter
                .finish_slices(|key, payload| {
                    observed.push((key.to_vec(), payload.to_vec()));
                    Ok(())
                })
                .unwrap();
            assert_eq!(observed.len(), expected.len());
            for ((obs_k, obs_p), (exp_k, _, exp_p)) in observed.iter().zip(&expected) {
                assert_eq!(obs_k.as_slice(), exp_k);
                assert_eq!(obs_p.as_slice(), exp_p);
            }
            fs::remove_dir(&dir).unwrap();
        }
    }

    #[test]
    fn compressed_runs_round_trip_with_multi_pass_merge_and_threads() {
        for threads in [1_usize, 4] {
            for stable_order in [true, false] {
                let dir = test_dir(&format!("sort-compressed-{threads}-{stable_order}"));
                let _ = fs::remove_dir_all(&dir);
                let mut config = ExternalSortConfig::new(&dir);
                config.threads = threads;
                config.compress_runs = true;
                config.stable_order = stable_order;
                config.max_records_in_ram = 900;
                config.merge_fan_in = 3;
                let mut sorter = ExternalSorter::new(config).unwrap();

                let mut state = 1_u64;
                let mut expected = Vec::with_capacity(8000);
                for ordinal in 0..8000_u64 {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    let bucket = state % 600;
                    let mut key = Vec::with_capacity(28);
                    key.extend_from_slice(&0_u32.to_be_bytes());
                    key.extend_from_slice(&bucket.to_be_bytes());
                    key.extend_from_slice(&(ordinal / 4).to_be_bytes());
                    let payload = format!(
                        "LH001:22:FLOW:1:1101:{}:{}",
                        1000 + (ordinal % 97),
                        2000 + (ordinal % 113)
                    )
                    .into_bytes();
                    sorter.push_slice(&key, &payload).unwrap();
                    expected.push((key, ordinal, payload));
                }
                expected.sort();

                let mut observed = Vec::with_capacity(expected.len());
                let metrics = sorter
                    .finish_into(|item| {
                        observed.push((item.key, item.ordinal, item.payload));
                        Ok(())
                    })
                    .unwrap();
                assert!(metrics.spills >= 8);
                assert_eq!(observed.len(), expected.len());
                for ((obs_k, obs_ord, obs_p), (exp_k, exp_ord, exp_p)) in
                    observed.iter().zip(&expected)
                {
                    assert_eq!(obs_k, exp_k);
                    assert_eq!(obs_p, exp_p);
                    if stable_order {
                        assert_eq!(obs_ord, exp_ord);
                    } else {
                        assert_eq!(*obs_ord, 0);
                    }
                }
                assert!(fs::read_dir(&dir).unwrap().next().is_none());
                fs::remove_dir(&dir).unwrap();
            }
        }
    }

    #[test]
    fn compressed_runs_reduce_spill_bytes_at_least_3x_on_illumina_pairs() {
        let mut raw_written = 0_u64;
        let mut compressed_written = 0_u64;
        for compress in [false, true] {
            let dir = test_dir(&format!("sort-compress-ratio-{compress}"));
            let _ = fs::remove_dir_all(&dir);
            let mut config = ExternalSortConfig::new(&dir);
            config.max_records_in_ram = 2500;
            config.merge_fan_in = 8;
            config.compress_runs = compress;
            config.stable_order = false;
            config.threads = 2;
            let mut sorter = ExternalSorter::new(config).unwrap();
            for index in 0..10_000_u64 {
                let mut key = Vec::with_capacity(30);
                key.extend_from_slice(&0_u32.to_be_bytes());
                key.extend_from_slice(&(1_000_000_u64 + (index / 2) * 3).to_be_bytes());
                key.extend_from_slice(&(1_000_350_u64 + (index / 2) * 3).to_be_bytes());
                key.extend_from_slice(&[0_u8, 0, 0, 0, 0]);
                let mut payload = Vec::with_capacity(42);
                payload.extend_from_slice(&(index * 2).to_le_bytes());
                payload.extend_from_slice(&(index * 2 + 1).to_le_bytes());
                payload.extend_from_slice(&[0_u8; 26]);
                sorter.push_slice(&key, &payload).unwrap();
            }
            let metrics = sorter.finish_slices(|_, _| Ok(())).unwrap();
            if compress {
                compressed_written = metrics.bytes_written;
            } else {
                raw_written = metrics.bytes_written;
            }
            fs::remove_dir(&dir).unwrap();
        }
        assert!(
            compressed_written * 3 < raw_written,
            "expected >3x smaller compressed runs: compressed={compressed_written}, raw={raw_written}"
        );
    }

    #[test]
    fn compressed_run_rejects_truncation_at_every_byte_boundary() {
        let dir = test_dir("sort-compressed-truncate");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.run");
        let mut writer = CompressedRunWriter::create(&path, false).unwrap();
        for idx in 0..150_u64 {
            let key = format!("chr1:{:06}", idx / 2).into_bytes();
            let payload = format!("payload-{idx:04}-repeated-data").into_bytes();
            writer.write_item(&key, idx, &payload).unwrap();
        }
        writer.finish().unwrap();

        let full = fs::read(&path).unwrap();
        for cut in 0..full.len() {
            let trunc_path = dir.join("trunc.run");
            fs::write(&trunc_path, &full[..cut]).unwrap();
            let read_res = (|| -> Result<usize, SortError> {
                let mut reader = CompressedRunReader::open(&trunc_path)?;
                let mut item = SortItem::new(Vec::new(), 0, Vec::new());
                let mut count = 0_usize;
                while reader.read_item_into(&mut item)? {
                    count += 1;
                }
                Ok(count)
            })();
            assert!(
                read_res.is_err(),
                "accepted truncation at byte {cut} of {}",
                full.len()
            );
        }
        let mut reader = CompressedRunReader::open(&path).unwrap();
        let mut item = SortItem::new(Vec::new(), 0, Vec::new());
        let mut count = 0_usize;
        while reader.read_item_into(&mut item).unwrap() {
            count += 1;
        }
        assert_eq!(count, 150);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn budget_capacity_match_does_not_degrade_into_single_item_spills() {
        let dir = test_dir("sort-no-single-item-spill-cliff");
        let _ = fs::remove_dir_all(&dir);
        let mut config = ExternalSortConfig::new(&dir);
        config.max_records_in_ram = 500_000;
        config.max_bytes_in_ram = 512 * 1024;
        config.merge_fan_in = 64;
        config.compress_runs = true;
        config.stable_order = false;
        let mut sorter = ExternalSorter::new(config).unwrap();
        let key = [0_u8; 33];
        let payload = [7_u8; 27];
        for _ in 0..20_000 {
            sorter.push_slice(&key, &payload).unwrap();
        }
        let metrics = sorter.finish_slices(|_, _| Ok(())).unwrap();
        assert!(
            metrics.spills <= 8,
            "expected batched spills without single-item spill cliff, got {} spills",
            metrics.spills
        );
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        fs::remove_dir(&dir).unwrap();
    }
}
