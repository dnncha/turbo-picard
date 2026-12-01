use std::io;

const MINMATCH: usize = 4;
const LASTLITERALS: usize = 5;
const MFLIMIT: usize = 12;
const MIN_COMPRESSIBLE_LEN: usize = MFLIMIT + 1;
const MAX_DISTANCE: usize = 65_535;
const HASH_LOG: usize = 12;
const HASH_SIZE: usize = 1 << HASH_LOG;
const ACCELERATION_SHIFT: usize = 6;
const HASH_PRIME: u32 = 2_654_435_761;

/// Writes an unsigned LEB128 varint into `output`.
pub fn write_varint_u64(output: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        output.push(value.to_le_bytes()[0] | 0x80);
        value >>= 7;
    }
    output.push(value.to_le_bytes()[0]);
}

/// Reads an unsigned LEB128 varint from `input`, advancing `offset`.
pub fn read_varint_u64(input: &[u8], offset: &mut usize) -> io::Result<u64> {
    let mut result = 0_u64;
    let mut shift = 0_u32;
    loop {
        let Some(&byte) = input.get(*offset) else {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated varint",
            ));
        };
        *offset += 1;
        if shift == 63 && byte > 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "varint overflow",
            ));
        }
        result |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
    }
}

/// Encodes a signed 64-bit integer into an unsigned integer sorted by magnitude.
pub const fn zigzag_encode_i64(value: i64) -> u64 {
    (value.cast_unsigned() << 1) ^ (value >> 63).cast_unsigned()
}

/// Decodes a zigzag-encoded signed 64-bit integer.
pub const fn zigzag_decode_i64(value: u64) -> i64 {
    ((value >> 1) ^ (value & 1).wrapping_neg()).cast_signed()
}

/// Returns the byte length of the longest common prefix of `left` and `right`.
pub fn common_prefix_len(left: &[u8], right: &[u8]) -> usize {
    let mut offset = 0_usize;
    let (chunks_left, _) = left.as_chunks::<8>();
    let (chunks_right, _) = right.as_chunks::<8>();
    for (&bytes_left, &bytes_right) in chunks_left.iter().zip(chunks_right.iter()) {
        let diff = u64::from_le_bytes(bytes_left) ^ u64::from_le_bytes(bytes_right);
        if diff != 0 {
            return offset + (diff.trailing_zeros() as usize) / 8;
        }
        offset += 8;
    }
    for (&lhs, &rhs) in left[offset..].iter().zip(right[offset..].iter()) {
        if lhs != rhs {
            break;
        }
        offset += 1;
    }
    offset
}

/// Compresses `input` using standard LZ4 block framing, replacing `output`.
pub fn compress_block(input: &[u8], output: &mut Vec<u8>) {
    output.clear();
    if input.is_empty() {
        return;
    }
    if input.len() < MIN_COMPRESSIBLE_LEN {
        emit_final_literals(input, output);
        return;
    }

    let mut hash_table = [0_u32; HASH_SIZE];
    let mut anchor = 0_usize;
    let mut pos = 1_usize;
    let search_limit = input.len() - MFLIMIT;
    let match_limit = input.len() - LASTLITERALS;

    hash_table[hash4_at(input, 0)] = 1;

    while pos <= search_limit {
        let mut step = 1_usize;
        let mut find_match_attempts = 1_usize << ACCELERATION_SHIFT;
        let mut match_candidate = None;

        while pos <= search_limit {
            let h = hash4_at(input, pos);
            let entry = hash_table[h];
            if let Ok(stored_pos) = u32::try_from(pos + 1) {
                hash_table[h] = stored_pos;
            }
            if entry > 0 {
                let candidate = (entry - 1) as usize;
                let distance = pos - candidate;
                if distance > 0
                    && distance <= MAX_DISTANCE
                    && input[candidate..candidate + MINMATCH] == input[pos..pos + MINMATCH]
                {
                    match_candidate = Some(candidate);
                    break;
                }
            }
            pos += step;
            step = find_match_attempts >> ACCELERATION_SHIFT;
            find_match_attempts = find_match_attempts.saturating_add(1);
        }

        let Some(mut candidate) = match_candidate else {
            break;
        };

        while pos > anchor && candidate > 0 && input[pos - 1] == input[candidate - 1] {
            pos -= 1;
            candidate -= 1;
        }

        let distance = pos - candidate;
        let lit_len = pos - anchor;
        let extra = common_prefix_len(
            &input[pos + MINMATCH..match_limit],
            &input[candidate + MINMATCH..match_limit],
        );
        let match_len = MINMATCH + extra;

        let token_idx = output.len();
        output.push(0);
        let lit_nibble = write_len_nibble(lit_len, output);
        output.extend_from_slice(&input[anchor..pos]);

        let dist_bytes = distance.to_le_bytes();
        output.extend_from_slice(&dist_bytes[..2]);

        let ml_base = match_len - MINMATCH;
        let ml_nibble = write_len_nibble(ml_base, output);
        output[token_idx] = (lit_nibble << 4) | ml_nibble;

        pos += match_len;
        anchor = pos;
        if pos <= search_limit
            && let Ok(stored) = u32::try_from(pos - 1)
        {
            hash_table[hash4_at(input, pos - 2)] = stored;
        }
    }

    emit_final_literals(&input[anchor..], output);
}

/// Decompresses an LZ4 block of exact uncompressed length `expected_len` into `output`.
pub fn decompress_block(input: &[u8], expected_len: usize, output: &mut Vec<u8>) -> io::Result<()> {
    output.clear();
    if expected_len == 0 {
        if input.is_empty() {
            return Ok(());
        }
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "non-empty LZ4 block for empty payload",
        ));
    }
    output
        .try_reserve(expected_len.saturating_sub(output.capacity()))
        .map_err(|_| io::Error::new(io::ErrorKind::OutOfMemory, "LZ4 decompression OOM"))?;

    let mut in_pos = 0_usize;
    while in_pos < input.len() {
        let token = input[in_pos];
        in_pos += 1;

        let mut lit_len = usize::from(token >> 4);
        if lit_len == 15 {
            lit_len = read_extended_len(input, &mut in_pos, lit_len)?;
        }
        let lit_end = in_pos
            .checked_add(lit_len)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "literal length overflow"))?;
        let Some(literals) = input.get(in_pos..lit_end) else {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated LZ4 literals",
            ));
        };
        if output
            .len()
            .checked_add(lit_len)
            .is_none_or(|next| next > expected_len)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "LZ4 literals exceed expected length",
            ));
        }
        output.extend_from_slice(literals);
        in_pos = lit_end;

        if in_pos == input.len() {
            if token & 0x0f != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated LZ4 match after final literals",
                ));
            }
            break;
        }

        let Some(offset_bytes) = input.get(in_pos..in_pos + 2) else {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated LZ4 match offset",
            ));
        };
        in_pos += 2;
        let offset = usize::from(u16::from_le_bytes([offset_bytes[0], offset_bytes[1]]));
        if offset == 0 || offset > output.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid LZ4 match offset",
            ));
        }

        let mut match_len = usize::from(token & 0x0f);
        if match_len == 15 {
            match_len = read_extended_len(input, &mut in_pos, match_len)?;
        }
        match_len = match_len
            .checked_add(MINMATCH)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "match length overflow"))?;
        if output
            .len()
            .checked_add(match_len)
            .is_none_or(|next| next > expected_len)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "LZ4 match exceeds expected length",
            ));
        }

        copy_match(output, offset, match_len);
    }

    if output.len() != expected_len || in_pos != input.len() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "LZ4 block size mismatch",
        ));
    }
    Ok(())
}

fn copy_match(output: &mut Vec<u8>, offset: usize, match_len: usize) {
    let start = output.len() - offset;
    if offset >= match_len {
        output.extend_from_within(start..start + match_len);
        return;
    }
    if offset == 1 {
        let byte = output[start];
        output.resize(output.len() + match_len, byte);
        return;
    }
    let mut remaining = match_len;
    while remaining > 0 {
        let available = output.len() - start;
        let take = remaining.min(available);
        output.extend_from_within(start..start + take);
        remaining -= take;
    }
}

fn read_extended_len(input: &[u8], in_pos: &mut usize, mut len: usize) -> io::Result<usize> {
    loop {
        let Some(&byte) = input.get(*in_pos) else {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated LZ4 extended length",
            ));
        };
        *in_pos += 1;
        len = len
            .checked_add(usize::from(byte))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "LZ4 length overflow"))?;
        if byte != 255 {
            return Ok(len);
        }
    }
}

fn hash4_at(bytes: &[u8], pos: usize) -> usize {
    let seq = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
    ((seq.wrapping_mul(HASH_PRIME)) >> (32 - HASH_LOG)) as usize
}

fn write_len_nibble(len: usize, output: &mut Vec<u8>) -> u8 {
    if len < 15 {
        return len.to_le_bytes()[0];
    }
    let mut rem = len - 15;
    while rem >= 255 {
        output.push(255);
        rem -= 255;
    }
    output.push(rem.to_le_bytes()[0]);
    15
}

fn emit_final_literals(literals: &[u8], output: &mut Vec<u8>) {
    let token_idx = output.len();
    output.push(0);
    let lit_nibble = write_len_nibble(literals.len(), output);
    output[token_idx] = lit_nibble << 4;
    output.extend_from_slice(literals);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_and_zigzag_round_trip() {
        let values = [
            0_u64,
            1,
            127,
            128,
            16_383,
            16_384,
            u64::from(u32::MAX),
            u64::MAX - 1,
            u64::MAX,
        ];
        let mut buf = Vec::new();
        for &value in &values {
            write_varint_u64(&mut buf, value);
        }
        let mut offset = 0;
        for &expected in &values {
            assert_eq!(read_varint_u64(&buf, &mut offset).unwrap(), expected);
        }
        assert_eq!(offset, buf.len());

        let mut truncated = buf.clone();
        truncated.pop();
        let last_start = buf.len() - 10;
        let mut bad_offset = last_start;
        assert!(read_varint_u64(&truncated, &mut bad_offset).is_err());

        for &signed in &[0_i64, 1, -1, 42, -42, i64::MIN, i64::MAX] {
            let encoded = zigzag_encode_i64(signed);
            assert_eq!(zigzag_decode_i64(encoded), signed);
        }
    }

    #[test]
    fn lz4_round_trips_small_repetitive_rle_and_random_blocks() {
        let mut compressed = Vec::new();
        let mut decompressed = Vec::new();

        compress_block(b"", &mut compressed);
        assert_eq!(compressed, [] as [u8; 0]);
        decompress_block(&compressed, 0, &mut decompressed).unwrap();
        assert_eq!(decompressed, [] as [u8; 0]);

        for len in 1..=64 {
            let sample: Vec<u8> = (0..len).map(|i| u8::try_from(i % 7).unwrap()).collect();
            compress_block(&sample, &mut compressed);
            decompress_block(&compressed, sample.len(), &mut decompressed).unwrap();
            assert_eq!(decompressed, sample, "len={len}");
        }

        // Overlapping RLE matches with offsets 1, 2, 3 and extended lengths > 300.
        for period in [1_usize, 2, 3, 5, 11] {
            let pattern: Vec<u8> = (0..1200)
                .map(|i| b'A' + u8::try_from(i % period).unwrap())
                .collect();
            compress_block(&pattern, &mut compressed);
            assert!(compressed.len() < pattern.len() / 5);
            decompress_block(&compressed, pattern.len(), &mut decompressed).unwrap();
            assert_eq!(decompressed, pattern);
        }

        // Long incompressible span (> 300 literals) mixed with long repeated spans.
        let mut mixed = Vec::new();
        let mut state = 0x1234_5678_9abc_def0_u64;
        for _ in 0..400 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            mixed.push(state.to_le_bytes()[3]);
        }
        mixed.extend_from_slice(&[b'Z'; 512]);
        for i in 0..400_usize {
            mixed.push(mixed[i]);
        }
        compress_block(&mixed, &mut compressed);
        decompress_block(&compressed, mixed.len(), &mut decompressed).unwrap();
        assert_eq!(decompressed, mixed);
    }

    #[test]
    fn lz4_compresses_realistic_sorted_illumina_records_strongly() {
        let mut raw = Vec::new();
        for idx in 0..1500_u32 {
            raw.extend_from_slice(&0_u32.to_be_bytes());
            raw.extend_from_slice(&(100_000 + i64::from(idx / 3)).to_be_bytes());
            raw.extend_from_slice(
                format!("LH00123:45:223344556:1:1101:{}:{}", 1000 + idx, 2000 + idx).as_bytes(),
            );
            raw.extend_from_slice(&(idx * 2).to_le_bytes());
            raw.extend_from_slice(&99_u16.to_le_bytes());
        }
        let mut compressed = Vec::new();
        let mut decompressed = Vec::new();
        compress_block(&raw, &mut compressed);
        assert!(
            compressed.len() * 3 < raw.len(),
            "expected >3x compression on realistic records, got {} vs {}",
            compressed.len(),
            raw.len()
        );
        decompress_block(&compressed, raw.len(), &mut decompressed).unwrap();
        assert_eq!(decompressed, raw);
    }

    #[test]
    fn lz4_rejects_truncation_and_corrupt_offsets() {
        let mut input = Vec::new();
        for i in 0..400_usize {
            input.extend_from_slice(format!("read-{:04}:tile:100:{i}", i / 4).as_bytes());
        }
        let mut compressed = Vec::new();
        let mut decompressed = Vec::new();
        compress_block(&input, &mut compressed);

        for cut in 0..compressed.len() {
            assert!(
                decompress_block(&compressed[..cut], input.len(), &mut decompressed).is_err(),
                "accepted truncation at {cut}"
            );
        }
        assert!(decompress_block(&compressed, input.len() + 1, &mut decompressed).is_err());
        assert!(decompress_block(&compressed, input.len() - 1, &mut decompressed).is_err());

        // Offset = 0 must fail closed.
        let bad_offset = [0x40_u8, 1, 2, 3, 4, 0, 0, 0x00];
        assert!(decompress_block(&bad_offset, 12, &mut decompressed).is_err());

        // Back-reference past start of output must fail closed.
        let oob_offset = [0x40_u8, 1, 2, 3, 4, 99, 0, 0x00];
        assert!(decompress_block(&oob_offset, 12, &mut decompressed).is_err());
    }
}
