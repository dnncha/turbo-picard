use serde_json::Value;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const PRIVACY: &str = "Filenames, paths, arguments, diagnostic text and record values are omitted. Review counts, platform and timings before sharing.";

struct Row {
    name: &'static str,
    scope: &'static str,
    matched: bool,
    count: Option<u64>,
}

struct Run {
    label: String,
    exit: i64,
    ms: u64,
}

pub(crate) struct PublicReport {
    command: &'static str,
    verdict: &'static str,
    guidance: &'static str,
    rows: Vec<Row>,
    runs: Vec<Run>,
}

pub(crate) fn scope(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "alignment" => (
            "Alignment",
            "Sort order, ordered contig names and lengths, read groups, ordered records, flags and tags. Other header metadata is excluded.",
        ),
        "picard_metrics" => (
            "Metrics",
            "Metrics classes, columns, values and histograms at printed precision. Comments and blank lines are excluded.",
        ),
        "vcf" => (
            "VCF",
            "Ordered header and data lines except fileDate, commandline and Picard metadata.",
        ),
        "gzip" => (
            "Gzip",
            "Every decompressed byte, including concatenated gzip members.",
        ),
        "bai_index" => ("BAI index", "Index bytes only. No queries were run."),
        "bai_queries" => (
            "Index queries",
            "Every ordered record returned by a full query of each contig. This excludes unplaced reads and does not test every subregion.",
        ),
        "pdf_chart_summary" => (
            "PDF markers",
            "Header and end markers only. Review the chart separately.",
        ),
        "missing" => ("Missing output", "At least one expected file was absent."),
        "stdout" => ("Standard output", "Every byte written to standard output."),
        "bytes" => (
            "File bytes",
            "Every byte in both files, including any compression or metadata.",
        ),
        _ => (
            "Other output",
            "Check the private report for the comparison rule.",
        ),
    }
}

impl PublicReport {
    pub(crate) fn from_private(report: &Value) -> Self {
        let files = report["mode"] == "files";
        let demo = report["mode"] == "demo";
        let command = if demo {
            "MarkDuplicates example"
        } else if files {
            "Existing files"
        } else {
            report["command"]
                .as_str()
                .and_then(crate::command_catalog::find_native)
                .map_or("Verification", |spec| spec.name)
        };
        let rows = report["outputs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|output| {
                let (name, scope) = scope(output["kind"].as_str().unwrap_or(""));
                Row {
                    name,
                    scope,
                    matched: output["matched"] == true,
                    count: output["records_compared"].as_u64(),
                }
            })
            .collect::<Vec<_>>();
        let (verdict, guidance) = match report["verdict"].as_str() {
            Some("pass") if !rows.is_empty() && rows.iter().all(|row| row.matched) => (
                "pass",
                "The listed checks passed for these outputs. Review the scope of each check before changing a workflow.",
            ),
            Some("mismatch") => (
                "mismatch",
                "Keep the previous workflow in place. Use the private text or JSON result to locate the first difference in each affected output.",
            ),
            Some("unavailable") => (
                "unavailable",
                "Install upstream Picard or set PICARD_JAR and run doctor. You can also compare two existing outputs with verify --files.",
            ),
            Some("turbo_failed") => (
                "turbo_failed",
                "Native execution failed. Picard was skipped. Check the command options and private diagnostics.",
            ),
            Some("picard_failed") => (
                "picard_failed",
                "Upstream Picard failed. Check Java, Picard and the private diagnostics.",
            ),
            _ => (
                "incomplete",
                "No complete comparison is available. Review the private diagnostics.",
            ),
        };
        let guidance = match (demo, verdict) {
            (true, "pass") => {
                "Native MarkDuplicates matched the bundled Picard 3.4.0 alignment and metrics on three synthetic reads. Next, run verify on representative data."
            }
            (true, "mismatch") => {
                "The built-in check differs from saved Picard 3.4.0 results. Check the installation before using this tool."
            }
            (true, _) => {
                "The built-in check failed. Run turbo-picard doctor and review the private diagnostics."
            }
            (false, "incomplete") if report["reason"] == "version_mismatch" => {
                "The reference version could not be confirmed. Neither workload ran."
            }
            (false, "incomplete") if report["reason"] == "self_reference" => {
                "Choose an independent Picard installation. Neither workload ran."
            }
            _ => guidance,
        };
        let reference = report["picard_version"]
            .as_str()
            .filter(|v| {
                crate::mcp_verify::release_number(v)
                    && report["expected_picard_version"].as_str() == Some(*v)
            })
            .map_or_else(
                || "Reference (version unchecked)".to_owned(),
                |v| format!("Picard {v} (reported)"),
            );
        let runs = [("turbo", "Turbo Picard".to_owned()), ("picard", reference)]
            .into_iter()
            .filter_map(|(key, label)| {
                Some(Run {
                    label,
                    exit: report[key]["exit_code"].as_i64()?,
                    ms: report[key]["wall_ms"].as_u64()?,
                })
            })
            .collect();
        Self {
            command,
            verdict,
            guidance,
            rows,
            runs,
        }
    }

    fn platform() -> String {
        format!("{} / {}", std::env::consts::OS, std::env::consts::ARCH)
    }

    pub(crate) fn guidance(&self) -> &str {
        self.guidance
    }

    pub(crate) fn headline(&self) -> String {
        let passed = self.rows.iter().filter(|row| row.matched).count();
        match self.verdict {
            "pass" | "mismatch" => format!("{passed} of {} checks passed", self.rows.len()),
            "unavailable" => "Picard unavailable".to_string(),
            "turbo_failed" => "Native run failed".to_string(),
            "picard_failed" => "Picard run failed".to_string(),
            _ => "Comparison incomplete".to_string(),
        }
    }

    pub(crate) fn markdown(&self) -> String {
        let mut out = format!(
            "# turbo-picard verify report\n\n- **turbo-picard** \x60{VERSION}\x60 ({})\n- **command** \x60{}\x60\n- **verdict** \x60{}\x60\n\n**{}**\n\n{}\n",
            Self::platform(),
            self.command,
            self.verdict,
            self.headline(),
            self.guidance
        );
        for run in &self.runs {
            let _ = writeln!(
                out,
                "\n{} ran in {} ms with exit code {}.",
                run.label, run.ms, run.exit
            );
        }
        if !self.rows.is_empty() {
            out.push_str("\n| Output | Check | Result | Matched records or lines | Scope |\n| ---: | --- | --- | ---: | --- |\n");
            for (i, row) in self.rows.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} |",
                    i + 1,
                    row.name,
                    row.status(),
                    row.count_text(),
                    row.scope
                );
            }
        }
        let _ = write!(out, "\n{PRIVACY}");
        out
    }

    pub(crate) fn junit(&self) -> String {
        let errors = usize::from(self.rows.is_empty());
        let failures = self.rows.iter().filter(|row| !row.matched).count();
        let tests = self.rows.len() + errors;
        let mut xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuite name=\"Turbo Picard / {}\" tests=\"{tests}\" failures=\"{failures}\" errors=\"{errors}\">\n",
            self.command
        );
        if errors > 0 {
            let _ = writeln!(
                xml,
                "  <testcase classname=\"turbo_picard.verify\" name=\"Execution\"><error message=\"{}\">{}</error></testcase>",
                self.verdict, self.guidance
            );
        }
        for (i, row) in self.rows.iter().enumerate() {
            let _ = write!(
                xml,
                "  <testcase classname=\"turbo_picard.verify\" name=\"Output {} / {}\">",
                i + 1,
                row.name
            );
            if !row.matched {
                let _ = write!(
                    xml,
                    "<failure message=\"{} check failed\">{}</failure>",
                    row.name, row.scope
                );
            }
            xml.push_str("</testcase>\n");
        }
        xml.push_str("</testsuite>");
        xml
    }

    pub(crate) fn html(&self) -> String {
        let mut rows = String::new();
        for (i, row) in self.rows.iter().enumerate() {
            let _ = write!(
                rows,
                "<li><span class=\"index\">{:02}</span><div><h3>{}</h3><p>{}</p>{}</div><strong class=\"{}\">{}</strong></li>",
                i + 1,
                row.name,
                row.scope,
                row.count.map_or_else(String::new, |n| format!(
                    "<small>{n} matching {}{}</small>",
                    if matches!(row.name, "Alignment" | "Index queries") {
                        "records"
                    } else {
                        "lines"
                    },
                    if row.matched {
                        ""
                    } else {
                        " before the difference"
                    }
                )),
                if row.matched { "ok" } else { "bad" },
                row.status()
            );
        }
        if !rows.is_empty() {
            rows = format!("<section><h2>Output checks</h2><ol>{rows}</ol></section>");
        }
        let mut runs = String::new();
        for run in &self.runs {
            let _ = write!(
                runs,
                "<div><span>{}</span><b>{} ms</b><small>Exit code {}</small></div>",
                run.label, run.ms, run.exit
            );
        }
        if !runs.is_empty() {
            runs = format!(
                "<section><h2>Execution</h2><div class=\"runs\">{runs}</div><p>Times cover command execution only. Comparison time is excluded.</p></section>"
            );
        }
        include_str!("verify_report.html")
            .replace("{{VERSION}}", VERSION)
            .replace("{{PLATFORM}}", &Self::platform())
            .replace("{{COMMAND}}", self.command)
            .replace("{{HEADLINE}}", &self.headline())
            .replace("{{STATUS}}", self.verdict)
            .replace("{{GUIDANCE}}", self.guidance)
            .replace("{{ROWS}}", &rows)
            .replace("{{RUNS}}", &runs)
            .replace("{{PRIVACY}}", PRIVACY)
    }

    pub(crate) fn write_bundle(&self, dir: &Path, report: &Value) -> Result<(), String> {
        let private = serde_json::to_string_pretty(report).map_err(|error| error.to_string())?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir).map_err(|e|format!("cannot create report directory {}. Use a new directory with an existing parent ({e})",dir.display()))?;
        for (name, content) in [
            ("private.json", private),
            ("report.html", self.html()),
            ("summary.md", self.markdown()),
            ("junit.xml", self.junit()),
        ] {
            let path = dir.join(name);
            let mut file = fs::File::create_new(&path)
                .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
            std::io::Write::write_all(&mut file, content.as_bytes())
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        Ok(())
    }
}

impl Row {
    fn status(&self) -> &'static str {
        if self.matched { "Pass" } else { "Mismatch" }
    }

    fn count_text(&self) -> String {
        self.count
            .map_or_else(|| "—".to_string(), |n| n.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn public_formats_never_render_untrusted_strings() {
        let canary = "SENSITIVE_NAME<&>731";
        let report = json!({
            "picard":{"exit_code":0, "wall_ms":1}, "picard_version":canary, "expected_picard_version":canary,
            "verdict":canary,"command":canary,"turbo":{"stderr_tail":canary,"wall_ms":canary},
            "outputs":[{"path":canary,"kind":canary,"detail":canary,"records_compared":canary,"matched":false}]
        });
        let public = PublicReport::from_private(&report);
        for content in [public.markdown(), public.junit(), public.html()] {
            assert!(!content.contains("SENSITIVE_NAME"));
            assert!(!content.contains("{{"));
        }
        assert!(public.junit().contains("failures=\"1\""));
    }
}
