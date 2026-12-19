use std::path::{Path, PathBuf};
use turbo_picard_core::hts_io::same_path;
use turbo_picard_core::picard_args::{
    ParsedPicardArg, normalize_picard_args_for_command, parse_picard_args_for_command,
};

pub(crate) fn declared_outputs(command: &str, args: &[String]) -> Result<Vec<String>, String> {
    let parsed = parse_picard_args_for_command(command, args).map_err(|error| error.to_string())?;
    Ok(parsed
        .into_iter()
        .filter(|arg| !arg.value.is_empty() && is_output_argument(command, &arg.canonical_key))
        .map(|arg| format!("{}={}", arg.raw_key, arg.value))
        .collect())
}

#[cfg(test)]
fn declared_inputs(command: &str, args: &[String]) -> Result<Vec<String>, String> {
    let parsed = parse_picard_args_for_command(command, args).map_err(|error| error.to_string())?;
    Ok(input_paths(command, &parsed))
}

fn input_paths(command: &str, parsed: &[ParsedPicardArg]) -> Vec<String> {
    parsed
        .iter()
        .filter(|arg| !arg.value.is_empty() && is_input_argument(command, &arg.canonical_key))
        .map(|arg| arg.value.clone())
        .collect()
}

fn is_input_argument(command: &str, key: &str) -> bool {
    matches!(
        key,
        "INPUT" | "REFERENCE_SEQUENCE" | "SEQUENCE_DICTIONARY" | "INTERVALS"
    ) || matches!(
        (command, key),
        ("FastqToSam", "FASTQ" | "FASTQ2")
            | ("IntervalListTools", "SECOND_INPUT")
            | ("ReplaceSamHeader", "HEADER")
            | ("CollectHsMetrics", "BAIT_INTERVALS" | "TARGET_INTERVALS")
            | ("CollectRnaSeqMetrics", "REF_FLAT" | "RIBOSOMAL_INTERVALS")
            | ("LiftoverVcf", "CHAIN")
            | ("CollectSamErrorMetrics", "VCF")
    )
}

pub(crate) fn is_output_argument(command: &str, key: &str) -> bool {
    key == "OUTPUT"
        || matches!(
            (command, key),
            ("MarkDuplicates", "METRICS_FILE")
                | (
                    "SamToFastq",
                    "FASTQ" | "SECOND_END_FASTQ" | "UNPAIRED_FASTQ" | "OUTPUT_DIR"
                )
                | ("CollectInsertSizeMetrics", "HISTOGRAM_FILE")
                | ("CollectGcBiasMetrics", "SUMMARY_OUTPUT")
                | (
                    "CollectHsMetrics",
                    "PER_TARGET_COVERAGE" | "PER_BASE_COVERAGE"
                )
                | ("LiftoverVcf", "REJECT")
                | (
                    "CollectBaseDistributionByCycle"
                        | "CollectGcBiasMetrics"
                        | "CollectRnaSeqMetrics"
                        | "MeanQualityByCycle"
                        | "QualityScoreDistribution",
                    "CHART_OUTPUT"
                )
        )
}

pub(crate) fn check_output_options(
    command: &str,
    parsed: &[ParsedPicardArg],
) -> Result<(), String> {
    let has = |key| {
        parsed
            .iter()
            .any(|arg| arg.canonical_key == key && !arg.value.trim().is_empty())
    };
    for arg in parsed {
        let key = arg.canonical_key.as_str();
        if matches!(key, "ARGUMENTS_FILE" | "OPTIONS_FILE" | "OUTPUT_MAP")
            || (key == "FILE_EXTENSION" && arg.value.contains(['/', '\\']))
        {
            return Err(format!(
                "{command} cannot safely redirect {key}. Specify individual output files instead."
            ));
        }
        if is_output_argument(command, key)
            && (arg.value.trim().is_empty() || arg.value.eq_ignore_ascii_case("null"))
        {
            return Err(format!("{command} needs a nonempty file path for {key}"));
        }
        if command == "SamToFastq"
            && matches!(key, "OUTPUT_PER_RG" | "COMPRESS_OUTPUTS_PER_RG")
            && !arg.value.eq_ignore_ascii_case("false")
            && !has("OUTPUT_DIR")
        {
            return Err("SamToFastq per-group output requires an explicit OUTPUT_DIR".to_string());
        }
    }
    if command == "FixMateInformation" && !has("OUTPUT") {
        return Err("FixMateInformation requires OUTPUT to prevent in-place changes".to_string());
    }
    Ok(())
}

pub(crate) fn with_implicit_output(command: &str, parsed: &mut Vec<ParsedPicardArg>) {
    if parsed.iter().any(|arg| arg.canonical_key == "OUTPUT") {
        return;
    }
    let (key, derive): (&str, fn(&str) -> String) = match command {
        "BuildBamIndex" => ("INPUT", crate::picard_bai_path),
        "CreateSequenceDictionary" => ("REFERENCE_SEQUENCE", crate::derived_dict_path),
        _ => return,
    };
    if let Some(input) = parsed.iter().find(|arg| arg.canonical_key == key) {
        parsed.push(ParsedPicardArg {
            raw_key: "OUTPUT".to_string(),
            canonical_key: "OUTPUT".to_string(),
            value: derive(&input.value),
        });
    }
}

fn metrics_outputs(command: &str, args: &[String], prefix: &str) -> Result<Vec<String>, String> {
    let args =
        normalize_picard_args_for_command(command, args).map_err(|error| error.to_string())?;
    let extension = crate::optional_scalar(&args, "FILE_EXTENSION")
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
    if command == "CollectSamErrorMetrics" {
        return crate::sam_error_metrics::metric_paths(&args, prefix, &extension)
            .map_err(|error| error.to_string());
    }
    let programs =
        crate::collectmultiplemetrics_programs(&args).map_err(|error| error.to_string())?;
    let mut paths = Vec::new();
    for program in programs {
        let suffixes: &[&str] = match program.as_str() {
            "CollectAlignmentSummaryMetrics" => {
                &[".alignment_summary_metrics", ".read_length_histogram.pdf"]
            }
            "CollectBaseDistributionByCycle" => &[
                ".base_distribution_by_cycle_metrics",
                ".base_distribution_by_cycle.pdf",
            ],
            "CollectGcBiasMetrics" => &[
                ".gc_bias.detail_metrics",
                ".gc_bias.summary_metrics",
                ".gc_bias.pdf",
            ],
            "CollectInsertSizeMetrics" => &[".insert_size_metrics", ".insert_size_histogram.pdf"],
            "CollectQualityYieldMetrics" => &[".quality_yield_metrics"],
            "CollectWgsMetrics" => &[".wgs_metrics"],
            "MeanQualityByCycle" => &[".quality_by_cycle_metrics", ".quality_by_cycle.pdf"],
            "QualityScoreDistribution" => {
                &[".quality_distribution_metrics", ".quality_distribution.pdf"]
            }
            _ => return Err(format!("unknown metrics outputs for {program}")),
        };
        for suffix in suffixes {
            let ext = if Path::new(suffix)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            {
                ""
            } else {
                &extension
            };
            paths.push(crate::collectmultiplemetrics_metric_path(
                prefix, suffix, ext,
            ));
        }
    }
    Ok(paths)
}

pub(crate) fn check_paths(
    command: &str,
    args: &[String],
    cwd: &Path,
    agent_overwrite: Option<bool>,
) -> Result<Vec<String>, String> {
    let mut parsed = match parse_picard_args_for_command(command, args) {
        Ok(parsed) => parsed,
        Err(_) if agent_overwrite.is_none() => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };
    if agent_overwrite.is_some() {
        check_output_options(command, &parsed)?;
    }
    with_implicit_output(command, &mut parsed);
    let mut inputs = input_paths(command, &parsed);
    if let Some(reference) = std::env::var_os("TURBO_PICARD_REFERENCE") {
        inputs.push(reference.to_string_lossy().into_owned());
    }
    let enabled = |key| {
        parsed
            .iter()
            .any(|arg| arg.canonical_key == key && arg.value.eq_ignore_ascii_case("true"))
    };
    let mut outputs = Vec::new();
    let mut checked: Vec<PathBuf> = Vec::new();
    for arg in &parsed {
        let value = &arg.value;
        let key = arg.canonical_key.as_str();
        if !is_output_argument(command, key) || matches!(value.as_str(), "/dev/stdout" | "-") {
            continue;
        }
        let mut candidates = vec![value.clone()];
        if key == "OUTPUT" && matches!(command, "CollectMultipleMetrics" | "CollectSamErrorMetrics")
        {
            match metrics_outputs(command, args, value) {
                Ok(paths) => candidates.extend(paths),
                Err(message) if agent_overwrite.is_some() => return Err(message),
                Err(_) => {}
            }
        }
        if enabled("CREATE_MD5_FILE")
            && matches!(
                key,
                "OUTPUT" | "FASTQ" | "SECOND_END_FASTQ" | "UNPAIRED_FASTQ"
            )
        {
            candidates.push(format!("{value}.md5"));
        }
        if enabled("CREATE_INDEX") && key == "OUTPUT" {
            if matches!(
                command,
                "SortVcf"
                    | "MergeVcfs"
                    | "GatherVcfs"
                    | "UpdateVcfSequenceDictionary"
                    | "LiftoverVcf"
            ) {
                candidates.push(format!("{value}.idx"));
                if agent_overwrite.is_some() && value.to_ascii_lowercase().ends_with(".gz") {
                    candidates.push(format!("{value}.tbi"));
                }
            } else if value.to_ascii_lowercase().ends_with(".bam") {
                candidates.push(crate::picard_bai_path(value));
                if agent_overwrite.is_some() {
                    candidates.push(format!("{value}.bai"));
                }
            }
        }
        for output in candidates {
            let path = cwd.join(&output);
            if inputs
                .iter()
                .any(|input| same_path(&cwd.join(input), &path))
            {
                return Err(format!("refusing to run: output {output} is also an input"));
            }
            if checked.iter().any(|other| same_path(other, &path))
                && !matches!(value.as_str(), "/dev/null" | "NUL")
            {
                return Err(format!("refusing to run: duplicate output {output}"));
            }
            if agent_overwrite == Some(false) && path.symlink_metadata().is_ok() {
                return Err(format!(
                    "refusing to overwrite existing output {output}; choose a new path or pass overwrite=true"
                ));
            }
            checked.push(path);
        }
        outputs.push(value.clone());
    }
    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspect(command: &str, args: &[&str]) -> Vec<String> {
        declared_outputs(
            command,
            &args.iter().map(ToString::to_string).collect::<Vec<_>>(),
        )
        .unwrap()
    }

    #[test]
    fn input_fastqs_are_never_reported_as_outputs() {
        assert_eq!(
            inspect("FastqToSam", &["FASTQ=a.fq", "F2=b.fq", "O=out.bam"]),
            ["O=out.bam"]
        );
        assert_eq!(
            inspect("SamToFastq", &["F=a.fq", "F2=b.fq", "FU=u.fq"]),
            ["F=a.fq", "F2=b.fq", "FU=u.fq"]
        );
    }

    #[test]
    fn numeric_aliases_are_not_metrics_files() {
        assert_eq!(
            inspect(
                "CollectInsertSizeMetrics",
                &["M=0.05", "O=metrics", "H=plot.pdf"]
            ),
            ["O=metrics", "H=plot.pdf"]
        );
        assert_eq!(
            inspect(
                "IntervalListTools",
                &["M=INTERVAL_COUNT", "O=out.interval_list"]
            ),
            ["O=out.interval_list"]
        );
        assert_eq!(
            inspect("MarkDuplicates", &["M=metrics", "O=out.bam"]),
            ["M=metrics", "O=out.bam"]
        );
    }

    #[test]
    fn all_supported_argument_syntaxes_and_repeated_outputs_are_preserved() {
        assert_eq!(
            inspect(
                "MarkDuplicates",
                &[
                    "--INPUT",
                    "input.bam",
                    "--OUTPUT=one.bam",
                    "-O",
                    "two.bam",
                    "--METRICS_FILE",
                    "metrics with spaces.txt"
                ]
            ),
            [
                "OUTPUT=one.bam",
                "O=two.bam",
                "METRICS_FILE=metrics with spaces.txt"
            ]
        );
        assert_eq!(
            inspect(
                "CollectGcBiasMetrics",
                &["CHART=chart.pdf", "S=summary.txt"]
            ),
            ["CHART=chart.pdf", "S=summary.txt"]
        );
        assert_eq!(
            inspect("LiftoverVcf", &["REJECT=reject.vcf"]),
            ["REJECT=reject.vcf"]
        );
        assert_eq!(
            inspect("ReplaceSamHeader", &["H=header.sam"]),
            [] as [String; 0]
        );
    }

    #[test]
    fn malformed_argument_syntax_fails_without_inspecting_files() {
        for args in [
            vec!["--OUTPUT"],
            vec!["O"],
            vec!["--OUTPUT", "--INPUT"],
            vec!["=file"],
        ] {
            let args = args.iter().map(ToString::to_string).collect::<Vec<_>>();
            assert!(declared_outputs("MarkDuplicates", &args).is_err());
        }
        assert_eq!(
            inspect("MarkDuplicates", &["I=does-not-exist.bam", "O=planned.bam"]),
            ["O=planned.bam"]
        );
    }

    #[test]
    fn gatk_kebab_case_outputs_and_case_insensitive_inputs_are_recognized() {
        assert_eq!(
            inspect(
                "MarkDuplicates",
                &[
                    "-i",
                    "in.bam",
                    "--output",
                    "marked.bam",
                    "--metrics-file=metrics.txt",
                    "--create-index",
                    "true",
                ]
            ),
            ["output=marked.bam", "metrics-file=metrics.txt"]
        );
        assert_eq!(
            inspect(
                "CollectHsMetrics",
                &[
                    "--input",
                    "in.bam",
                    "--output",
                    "hs.txt",
                    "--per-target-coverage",
                    "targets.tsv",
                ]
            ),
            ["output=hs.txt", "per-target-coverage=targets.tsv"]
        );
        let inputs = declared_inputs(
            "MarkDuplicates",
            &[
                "i=a.bam".to_string(),
                "--input".to_string(),
                "b.bam".to_string(),
                "--I=c.bam".to_string(),
                "-i".to_string(),
                "d.bam".to_string(),
                "O=out.bam".to_string(),
            ],
        )
        .unwrap();
        assert_eq!(inputs, ["a.bam", "b.bam", "c.bam", "d.bam"]);
        let fastq_inputs = declared_inputs(
            "FastqToSam",
            &[
                "--fastq".to_string(),
                "r1.fq".to_string(),
                "-F2".to_string(),
                "r2.fq".to_string(),
                "O=u.bam".to_string(),
            ],
        )
        .unwrap();
        assert_eq!(fastq_inputs, ["r1.fq", "r2.fq"]);
    }
}
