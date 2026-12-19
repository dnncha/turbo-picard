use crate::mcp_verify::OutputComparison;
use flate2::read::MultiGzDecoder;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const BUFFER: usize = 128 * 1024;

fn open(path: &Path) -> Result<File, String> {
    File::open(path).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

pub(crate) fn compare_bytes(left: impl Read, right: impl Read) -> Result<(bool, String), String> {
    let mut left = BufReader::with_capacity(BUFFER, left);
    let mut right = BufReader::with_capacity(BUFFER, right);
    let mut offset = 0u64;
    loop {
        let a = left
            .fill_buf()
            .map_err(|error| format!("left stream: {error}"))?;
        let b = right
            .fill_buf()
            .map_err(|error| format!("right stream: {error}"))?;
        let size = a.len().min(b.len());
        if size == 0 {
            return if a.is_empty() && b.is_empty() {
                Ok((true, format!("exact byte match ({offset} bytes)")))
            } else {
                let shorter = if a.is_empty() { "left" } else { "right" };
                Ok((false, format!("{shorter} stream ends after {offset} bytes")))
            };
        }
        if a[..size] != b[..size] {
            let at = a[..size]
                .iter()
                .zip(b)
                .position(|(x, y)| x != y)
                .unwrap_or_default();
            return Ok((
                false,
                format!("first byte difference at offset {}", offset + at as u64),
            ));
        }
        left.consume(size);
        right.consume(size);
        offset += size as u64;
    }
}

pub(crate) fn compare_file_bytes(left: &Path, right: &Path) -> Result<(bool, String), String> {
    compare_bytes(open(left)?, open(right)?)
}

fn stream(path: &Path, gzip: bool) -> Result<BufReader<Box<dyn Read>>, String> {
    let file = open(path)?;
    let source: Box<dyn Read> = if gzip {
        Box::new(MultiGzDecoder::new(file))
    } else {
        Box::new(file)
    };
    Ok(BufReader::with_capacity(BUFFER, source))
}

fn metrics_header(reader: &mut impl BufRead) -> io::Result<bool> {
    let mut line = Vec::with_capacity(32);
    loop {
        line.clear();
        let size = reader.by_ref().take(32).read_until(b'\n', &mut line)?;
        if size == 0 {
            return Ok(false);
        }
        if line.starts_with(b"## METRICS CLASS") || line.starts_with(b"## HISTOGRAM") {
            return Ok(true);
        }
        if !line.starts_with(b"#") && !line.trim_ascii().is_empty() {
            return Ok(false);
        }
        if !line.ends_with(b"\n") {
            reader.skip_until(b'\n')?;
        }
    }
}

fn probe_metrics(
    path: &Path,
    gzip: bool,
    input: &mut BufReader<Box<dyn Read>>,
) -> Result<bool, String> {
    let first = input.fill_buf().map_err(|error| error.to_string())?;
    if !first
        .first()
        .is_some_and(|&b| b == b'#' || b.is_ascii_whitespace())
    {
        return Ok(false);
    }
    let metrics = metrics_header(input).map_err(|error| error.to_string())?;
    *input = stream(path, gzip)?;
    Ok(metrics)
}

fn compressed(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["gz", "bgz", "bgzf"]
                .iter()
                .any(|suffix| ext.eq_ignore_ascii_case(suffix))
        })
}

pub(crate) fn compare_text_or_bytes(
    left: &Path,
    right: &Path,
    name: &str,
    vcf: bool,
) -> Result<OutputComparison, String> {
    let gzip = compressed(left);
    let mut a = stream(left, gzip)?;
    let mut b = stream(right, compressed(right))?;
    if vcf || probe_metrics(left, gzip, &mut a)? || probe_metrics(right, compressed(right), &mut b)?
    {
        return compare_lines(a, b, name, vcf);
    }
    let (matched, detail) = compare_bytes(a, b)?;
    Ok(OutputComparison {
        path: name.to_string(),
        kind: if gzip { "gzip" } else { "bytes" },
        matched,
        detail: if gzip {
            format!("decompressed stream: {detail}")
        } else {
            detail
        },
        records_compared: None,
    })
}

fn next_line(reader: &mut impl BufRead, buf: &mut String, vcf: bool) -> Result<bool, String> {
    loop {
        buf.clear();
        if reader.read_line(buf).map_err(|error| error.to_string())? == 0 {
            return Ok(false);
        }
        if buf.ends_with('\n') {
            buf.pop();
        }
        while buf.ends_with('\r') {
            buf.pop();
        }
        if vcf {
            if !buf.starts_with("##fileDate=")
                && !buf.starts_with("##commandline=")
                && !buf.starts_with("##Picard")
            {
                return Ok(true);
            }
        } else if buf.starts_with("## METRICS CLASS")
            || buf.starts_with("## HISTOGRAM")
            || (!buf.starts_with('#') && !buf.trim().is_empty())
        {
            return Ok(true);
        }
    }
}

fn excerpt(value: Option<&str>) -> String {
    value.map_or_else(
        || "<absent>".to_string(),
        |v| {
            let text: String = v.chars().take(80).collect();
            if text.len() < v.len() {
                format!("{text:?}…")
            } else {
                format!("{text:?}")
            }
        },
    )
}

fn mismatch_detail(a: &str, b: &str, heading: &str, line: u64) -> String {
    let mut left = a.split('\t');
    let mut right = b.split('\t');
    let mut column = 0;
    loop {
        let first = left.next();
        let second = right.next();
        if first != second {
            let label = heading.split('\t').nth(column).filter(|s| !s.is_empty());
            let name = label.map_or_else(String::new, |s| format!(" ({})", excerpt(Some(s))));
            return format!(
                "line {line}, column {}{name} differs: left={}, right={}",
                column + 1,
                excerpt(first),
                excerpt(second)
            );
        }
        if first.is_none() {
            return format!("line {line} differs");
        }
        column += 1;
    }
}

pub(crate) fn compare_lines(
    mut left: impl BufRead,
    mut right: impl BufRead,
    name: &str,
    vcf: bool,
) -> Result<OutputComparison, String> {
    let mut a = String::new();
    let mut b = String::new();
    let mut heading = String::new();
    let mut header_due = false;
    let mut compared = 0u64;
    let (matched, detail) = loop {
        let has_left =
            next_line(&mut left, &mut a, vcf).map_err(|e| format!("reading left text: {e}"))?;
        let has_right =
            next_line(&mut right, &mut b, vcf).map_err(|e| format!("reading right text: {e}"))?;
        if !has_left || !has_right {
            if has_left != has_right {
                let short = if has_left { "right" } else { "left" };
                break (
                    false,
                    format!("{short} file ends after {compared} compared lines"),
                );
            }
            if compared == 0 || header_due || heading.is_empty() {
                break (false, "expected table header was missing".to_string());
            }
            break (
                true,
                if vcf {
                    "VCF data and retained header lines match"
                } else {
                    "metrics and histograms match at printed precision"
                }
                .to_string(),
            );
        }
        if a != b {
            break (false, mismatch_detail(&a, &b, &heading, compared + 1));
        }
        if !vcf && (a.starts_with("## METRICS CLASS") || a.starts_with("## HISTOGRAM")) {
            header_due = true;
            heading.clear();
        } else if header_due || (vcf && a.starts_with("#CHROM\t")) {
            heading.clone_from(&a);
            header_due = false;
        }
        compared += 1;
    };
    Ok(OutputComparison {
        path: name.to_string(),
        kind: if vcf { "vcf" } else { "picard_metrics" },
        matched,
        detail,
        records_compared: Some(compared),
    })
}

pub(crate) fn pdf_markers(path: &Path) -> Result<bool, String> {
    fn check(mut file: File) -> io::Result<bool> {
        let mut start = [0; 5];
        let size = file.metadata()?.len();
        if size < 10 {
            return Ok(false);
        }
        file.read_exact(&mut start)?;
        file.seek(SeekFrom::Start(size.saturating_sub(1024)))?;
        let mut tail = [0; 1024];
        let size = file.read(&mut tail)?;
        Ok(&start == b"%PDF-" && tail[..size].trim_ascii_end().ends_with(b"%%EOF"))
    }
    check(open(path)?).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    struct Fragments<'a>(&'a [u8], usize);

    impl Read for Fragments<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(self.1);
            self.0.read(&mut buf[..n])
        }
    }

    #[test]
    fn exact_match_ignores_read_chunk_sizes_and_finds_the_first_difference() {
        let bytes = vec![b'x'; 2 * BUFFER + 3];
        let result = compare_bytes(Fragments(&bytes, 31), Fragments(&bytes, 131)).unwrap();
        assert!(result.0);
        for at in [0, 1, BUFFER - 1, BUFFER, 2 * BUFFER + 2] {
            let mut altered = bytes.clone();
            altered[at] = b'y';
            let (matched, detail) = compare_bytes(&*bytes, &*altered).unwrap();
            assert!(!matched && detail.ends_with(&at.to_string()), "{detail}");
            assert!(!compare_bytes(&*bytes, &bytes[..at]).unwrap().0);
        }
    }

    #[test]
    fn gzip_checks_all_members_and_detects_a_broken_trailer() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("a.gz");
        let right = dir.path().join("b.gz");
        let member = |s: &[u8]| {
            let mut out = GzEncoder::new(Vec::new(), Compression::fast());
            out.write_all(s).unwrap();
            out.finish().unwrap()
        };
        let mut joined = member(b"first");
        joined.extend(member(b"second"));
        std::fs::write(&left, &joined).unwrap();
        std::fs::write(&right, member(b"firstsecond")).unwrap();
        let compare = || compare_text_or_bytes(&left, &right, "pair", false);
        assert!(compare().unwrap().matched);
        std::fs::write(&right, member(b"firstseconX")).unwrap();
        assert!(!compare().unwrap().matched);
        std::fs::write(&right, &joined[..joined.len() - 3]).unwrap();
        assert!(compare().is_err());
    }

    #[test]
    fn metrics_detection_spans_partial_reads_and_long_preambles() {
        let data = format!(
            "# {}\n## METRICS CLASS\tExample\nA\tB\n",
            "x".repeat(2 * BUFFER)
        );
        for n in [1, 13, BUFFER] {
            let mut reader = BufReader::new(Fragments(data.as_bytes(), n));
            assert!(metrics_header(&mut reader).unwrap());
        }
        assert!(!metrics_header(&mut &b"# note\nnot metrics\n## METRICS CLASS"[..]).unwrap());
    }

    #[test]
    fn vcf_normalizes_only_volatile_metadata_and_reports_the_first_changed_column() {
        let left = "##fileDate=1\r\n#CHROM\tPOS\tID\r\nchr1\t2\t.\r\n";
        let right = "##PicardVersion=2\n#CHROM\tPOS\tID\nchr1\t2\t.";
        let compare =
            |s: &str| compare_lines(left.as_bytes(), s.as_bytes(), "a.vcf", true).unwrap();
        assert!(compare(right).matched);
        let diff = compare(&right.replace("\t2\t", "\t3\t"));
        assert!(!diff.matched && diff.detail.contains("POS"));
        assert!(!compare(&format!("##source=test\n{right}")).matched);
        assert!(
            !compare_lines(&b""[..], &b""[..], "blank.vcf", true)
                .unwrap()
                .matched
        );
    }
}
