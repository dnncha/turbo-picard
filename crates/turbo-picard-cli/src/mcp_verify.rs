use crate::agent_contract;
use crate::command_error::CommandError;
use crate::mcp::{
    OUTPUT_TAIL_BYTES, REPORT_SUBCOMMANDS, args_field, required_command, string_field, tail,
};
use rust_htslib::bam::{self, Read as BamRead};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::{Read as IoRead, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use turbo_picard_core::hts_io;
use turbo_picard_core::picard_args::{ParsedPicardArg, parse_picard_args_for_command};

pub(crate) fn verify_tool(arguments: &Map<String, Value>) -> Result<(Value, bool), CommandError> {
    let command = required_command(arguments)?;
    let args = args_field(arguments)?;
    let cwd = match string_field(arguments, "cwd")? {
        Some(cwd) => PathBuf::from(cwd),
        None => {
            env::current_dir().map_err(|error| format!("cannot read working directory: {error}"))?
        }
    };
    let expected = string_field(arguments, "expected_picard_version")?;
    run_verify_report(&command, &args, &cwd, expected.as_deref())
}

fn native_command() -> Result<Command, String> {
    let mut native = Command::new(env::current_exe().map_err(|error| error.to_string())?);
    native
        .env("TURBO_PICARD_REQUIRE_NATIVE", "1")
        .env_remove("TURBO_PICARD_FALLBACK_COMMAND");
    Ok(native)
}

pub(crate) fn run_demo() -> Result<Value, CommandError> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = tmp.path();
    for (name, data) in [
        (
            "input.bam",
            &include_bytes!("../../../fixtures/markduplicates/basic/input.bam")[..],
        ),
        (
            "picard.bam",
            &include_bytes!("../../../fixtures/markduplicates/basic/picard.bam")[..],
        ),
        (
            "picard.metrics.txt",
            &include_bytes!("../../../fixtures/markduplicates/basic/picard.metrics.txt")[..],
        ),
    ] {
        fs::write(root.join(name), data).map_err(|e| e.to_string())?;
    }
    let args = [
        "MarkDuplicates",
        "I=input.bam",
        "O=native.bam",
        "M=native.metrics.txt",
        "ASSUME_SORTED=true",
        "VALIDATION_STRINGENCY=SILENT",
        "QUIET=true",
        "TMP_DIR=.",
    ]
    .map(String::from);
    let native = run_captured(native_command()?, &args, root, "turbo-picard", false)?;
    let mut report = json!({
        "schema_version": 1, "command": "MarkDuplicates", "mode": "demo",
        "turbo_picard_version": env!("CARGO_PKG_VERSION"), "require_native": true,
        "reference": "Bundled Picard 3.4.0 outputs from fixtures/markduplicates/basic",
        "turbo": native.summary(), "outputs": [],
    });
    if native.exit_code != 0 {
        report["verdict"] = json!("turbo_failed");
        return Ok(report);
    }
    let mut comparisons = Vec::new();
    for (a, b) in [
        ("native.bam", "picard.bam"),
        ("native.metrics.txt", "picard.metrics.txt"),
    ] {
        comparisons.push(compare_output_file(&root.join(a), &root.join(b), a, None)?);
    }
    Ok(complete_report(report, comparisons))
}

pub(crate) fn release_number(s: &str) -> bool {
    s.split('.').count() == 3
        && s.split('.')
            .all(|part| (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
}

fn reported_version(stdout: &str, stderr: &str) -> Option<String> {
    let mut versions = stdout
        .lines()
        .chain(stderr.lines())
        .filter_map(|line| line.trim().strip_prefix("Version:").map(str::trim))
        .filter(|value| release_number(value));
    let version = versions.next()?;
    versions.all(|v| v == version).then(|| version.to_owned())
}

fn reference_command(parts: &[String]) -> Result<Command, String> {
    let (binary, args) = parts
        .split_first()
        .ok_or("missing upstream Picard command")?;
    let mut java = Command::new(binary);
    java.args(args)
        .env_remove("TURBO_PICARD_FALLBACK_COMMAND")
        .env(
            "JDK_JAVA_OPTIONS",
            crate::jvm_options_with_logs_on_stderr(env::var("JDK_JAVA_OPTIONS").ok().as_deref()),
        );
    Ok(java)
}

fn check_version(parts: &[String], command: &str, cwd: &Path) -> Result<Option<String>, String> {
    let result = run_captured(
        reference_command(parts)?,
        &[command.to_string(), "--version".to_string()],
        cwd,
        "Picard version check",
        true,
    )?;
    if !matches!(result.exit_code, 0 | 1) {
        return Ok(None);
    }
    let mut stdout = Vec::new();
    if let Some(file) = result.stdout {
        file.take(OUTPUT_TAIL_BYTES as u64)
            .read_to_end(&mut stdout)
            .map_err(|e| e.to_string())?;
    }
    Ok(reported_version(
        &String::from_utf8_lossy(&stdout),
        &result.stderr_tail,
    ))
}

pub(crate) fn run_verify_report(
    command: &str,
    args: &[String],
    cwd: &Path,
    expected_picard: Option<&str>,
) -> Result<(Value, bool), CommandError> {
    if expected_picard.is_some_and(|v| !release_number(v)) {
        return Err("expected Picard version must have the form X.Y.Z".into());
    }
    if REPORT_SUBCOMMANDS.contains(&command) {
        return Err(format!("{command} is a report; call its own tool instead of verify").into());
    }
    if crate::command_catalog::find_native(command).is_none() {
        if crate::is_picard_reference_command(command) {
            return Err(format!(
                "{command} requires upstream Picard. There is no native implementation to compare."
            )
            .into());
        }
        return Err(CommandError::unsupported_command(command));
    }
    let parsed = parse_picard_args_for_command(command, args)
        .map_err(|error| CommandError::Failed(error.to_string()))?;
    if !cwd.is_dir() {
        return Err(format!("cwd is not a directory: {}", cwd.display()).into());
    }
    let mut report = json!({
        "schema_version": 1,
        "mode": "run",
        "turbo_picard_version": env!("CARGO_PKG_VERSION"),
        "command": command,
        "require_native": true,
        "outputs": [],
    });
    let Some(upstream) = crate::resolve_upstream_picard_for_verification()
        .filter(|cmd| crate::fallback_program_available(cmd))
    else {
        report["verdict"] = json!("unavailable");
        report["fallback_ready"] = json!(false);
        report["fallback_install_hint"] = json!(crate::fallback_install_hint());
        return Ok((report, true));
    };

    let parts = crate::split_fallback_command(&upstream)?;
    if let (Ok(current), Some(reference)) =
        (env::current_exe(), crate::fallback_executable(&upstream))
        && hts_io::same_path(&current, &reference)
    {
        report["verdict"] = json!("incomplete");
        report["reason"] = json!("self_reference");
        report["error"] = json!(
            "The comparison program is this Turbo Picard executable. Configure a separate upstream Picard installation."
        );
        return Ok((report, true));
    }
    let tempdir = tempfile::tempdir()
        .map_err(|error| format!("failed to create verification directory: {error}"))?;
    let root = tempdir
        .path()
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let turbo_dir = root.join("turbo");
    let picard_dir = root.join("picard");
    let (turbo_args, picard_args) =
        build_isolated_invocations(command, &parsed, &turbo_dir, &picard_dir)?;
    let stdout_only = !turbo_args.iter().any(|arg| {
        arg.split_once('=')
            .is_some_and(|(key, _)| agent_contract::is_output_argument(command, key))
    });

    if let Some(expected) = expected_picard {
        report["expected_picard_version"] = json!(expected);
        let observed = check_version(&parts, command, cwd)?;
        report["picard_version"] = json!(observed);
        if observed.as_deref() != Some(expected) {
            report["verdict"] = json!("incomplete");
            report["reason"] = json!("version_mismatch");
            report["error"] = json!(format!(
                "Expected Picard {expected}. The reference reported {}. Neither workload ran.",
                observed.as_deref().unwrap_or("no recognizable version")
            ));
            return Ok((report, true));
        }
    }

    let allow_validation_exit = command == "ValidateSamFile";
    let native = native_command()?;
    let turbo = run_captured(native, &turbo_args, cwd, "turbo-picard", stdout_only)?;
    report["turbo"] = turbo.summary();
    let turbo_ok =
        turbo.exit_code == 0 || (allow_validation_exit && (1..=3).contains(&turbo.exit_code));
    if !turbo_ok {
        report["verdict"] = json!("turbo_failed");
        report["picard"] = json!({"skipped": true});
        return Ok((report, true));
    }

    let java = reference_command(&parts)?;
    let picard = run_captured(java, &picard_args, cwd, "upstream Picard", stdout_only)?;
    report["picard"] = picard.summary();
    let picard_ok =
        picard.exit_code == 0 || (allow_validation_exit && (1..=3).contains(&picard.exit_code));
    if !picard_ok {
        report["verdict"] = json!("picard_failed");
        return Ok((report, true));
    }
    if allow_validation_exit && turbo.exit_code != picard.exit_code {
        report["verdict"] = json!("mismatch");
        report["reason"] = json!("exit_code_mismatch");
        report["error"] = json!(format!(
            "ValidateSamFile exit code differed: turbo-picard={}, Picard={}",
            turbo.exit_code, picard.exit_code
        ));
        return Ok((report, true));
    }

    let reference = resolved_reference(&parsed, cwd);
    let outputs = if let (Some(left), Some(right)) = (turbo.stdout, picard.stdout) {
        let (matched, detail) = crate::verify_stream::compare_bytes(left, right)?;
        vec![OutputComparison {
            path: "stdout".to_string(),
            kind: "stdout",
            matched,
            detail,
            records_compared: None,
        }]
    } else {
        compare_output_directories(
            &turbo_dir,
            &picard_dir,
            reference.as_deref(),
            &turbo_args,
            cwd,
        )?
    };
    if outputs.iter().all(|output| output.matched)
        && !outputs.is_empty()
        && !turbo.elapsed.is_zero()
    {
        let ratio = picard.elapsed.as_secs_f64() / turbo.elapsed.as_secs_f64();
        report["speedup"] = json!((ratio * 100.0).round() / 100.0);
    }
    Ok((complete_report(report, outputs), false))
}

fn complete_report(mut report: Value, outputs: Vec<OutputComparison>) -> Value {
    let count = outputs.len();
    let matching = outputs.iter().filter(|output| output.matched).count();
    report["verdict"] = if count > 0 && matching == count {
        json!("pass")
    } else {
        json!("mismatch")
    };
    report["summary"] = json!({"total":count, "matched":matching, "mismatched":count-matching});
    report["outputs"] = Value::Array(
        outputs
            .into_iter()
            .map(OutputComparison::into_json)
            .collect(),
    );
    report
}

struct Execution {
    exit_code: i32,
    elapsed: Duration,
    stderr_tail: String,
    stdout: Option<fs::File>,
}

impl Execution {
    fn summary(&self) -> Value {
        json!({
            "exit_code": self.exit_code,
            "wall_ms": u64::try_from(self.elapsed.as_millis()).unwrap_or(u64::MAX),
            "stderr_tail": self.stderr_tail,
        })
    }
}

fn run_captured(
    mut command: Command,
    args: &[String],
    cwd: &Path,
    label: &str,
    capture_stdout: bool,
) -> Result<Execution, String> {
    let mut stderr = tempfile::tempfile().map_err(|error| error.to_string())?;
    let mut stdout = capture_stdout
        .then(tempfile::tempfile)
        .transpose()
        .map_err(|error| error.to_string())?;
    let out = match &stdout {
        Some(file) => Stdio::from(file.try_clone().map_err(|error| error.to_string())?),
        None => Stdio::null(),
    };
    let start = Instant::now();
    let status = command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(stderr.try_clone().map_err(|error| error.to_string())?)
        .status()
        .map_err(|error| format!("failed to start {label}: {error}"))?;
    let elapsed = start.elapsed();
    if let Some(file) = &mut stdout {
        file.rewind().map_err(|error| error.to_string())?;
    }
    let size = stderr.metadata().map_err(|error| error.to_string())?.len();
    let start = size.saturating_sub(OUTPUT_TAIL_BYTES as u64);
    stderr
        .seek(SeekFrom::Start(start))
        .map_err(|error| error.to_string())?;
    let mut buf = Vec::new();
    stderr
        .take(OUTPUT_TAIL_BYTES as u64)
        .read_to_end(&mut buf)
        .map_err(|error| error.to_string())?;
    Ok(Execution {
        exit_code: status.code().unwrap_or(-1),
        elapsed,
        stdout,
        stderr_tail: tail(&String::from_utf8_lossy(&buf)),
    })
}

fn build_isolated_invocations(
    command: &str,
    parsed: &[ParsedPicardArg],
    turbo_dir: &Path,
    picard_dir: &Path,
) -> Result<(Vec<String>, Vec<String>), String> {
    agent_contract::check_output_options(command, parsed)?;
    let mut parsed = parsed.to_vec();
    agent_contract::with_implicit_output(command, &mut parsed);
    let mut outputs = BTreeSet::new();
    for dir in [turbo_dir, picard_dir] {
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let mut turbo_args = vec![command.to_string()];
    let mut picard_args = vec![command.to_string()];
    let mut output_index = 0usize;

    for arg in &parsed {
        if matches!(
            arg.canonical_key.as_str(),
            "INPUT" | "FASTQ" | "FASTQ2" | "REFERENCE_SEQUENCE"
        ) && matches!(arg.value.as_str(), "-" | "/dev/stdin")
        {
            return Err("verify needs a reusable input file for both runs".to_string());
        }
        if agent_contract::is_output_argument(command, &arg.canonical_key) {
            if arg.value == "-" || arg.value == "/dev/stdout" {
                return Err("verify requires file outputs, not stdout".to_string());
            }
            let rel = safe_output_relpath(&arg.value, output_index)?;
            output_index += 1;
            if !outputs.insert(rel.clone()) {
                return Err("verify needs distinct paths for each output".to_string());
            }
            let turbo_path = turbo_dir.join(&rel);
            let picard_path = picard_dir.join(&rel);
            for path in [&turbo_path, &picard_path] {
                let dir = if arg.canonical_key == "OUTPUT_DIR" {
                    path.as_path()
                } else {
                    path.parent().ok_or("missing output parent")?
                };
                fs::create_dir_all(dir)
                    .map_err(|error| format!("failed to prepare output directory: {error}"))?;
            }
            turbo_args.push(format!("{}={}", arg.canonical_key, turbo_path.display()));
            picard_args.push(format!("{}={}", arg.canonical_key, picard_path.display()));
        } else {
            let formatted = format!("{}={}", arg.canonical_key, arg.value);
            turbo_args.push(formatted.clone());
            picard_args.push(formatted);
        }
    }

    if outputs.is_empty() && !matches!(command, "ViewSam" | "ValidateSamFile") {
        return Err(format!("verify needs an explicit output for {command}"));
    }
    Ok((turbo_args, picard_args))
}

fn safe_output_relpath(raw: &str, index: usize) -> Result<PathBuf, String> {
    let path = Path::new(raw);
    let mut clean = PathBuf::new();
    let mut simple_relative = true;
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                simple_relative = false;
                break;
            }
        }
    }
    if simple_relative && !clean.as_os_str().is_empty() {
        return Ok(clean);
    }
    let file_name = path
        .file_name()
        .ok_or_else(|| format!("output path has no filename: {raw}"))?;
    Ok(PathBuf::from(format!("output_{index}")).join(file_name))
}

fn resolved_reference(parsed: &[ParsedPicardArg], cwd: &Path) -> Option<String> {
    parsed
        .iter()
        .find(|arg| arg.canonical_key == "REFERENCE_SEQUENCE")
        .map(|arg| {
            let path = Path::new(&arg.value);
            if path.is_absolute() {
                arg.value.clone()
            } else {
                cwd.join(path).display().to_string()
            }
        })
}

pub(crate) struct OutputComparison {
    pub(crate) path: String,
    pub(crate) kind: &'static str,
    pub(crate) matched: bool,
    pub(crate) detail: String,
    pub(crate) records_compared: Option<u64>,
}

impl OutputComparison {
    fn into_json(self) -> Value {
        let mut object = Map::new();
        object.insert("path".to_string(), json!(self.path));
        object.insert("kind".to_string(), json!(self.kind));
        object.insert(
            "scope".to_string(),
            json!(crate::verify_report::scope(self.kind).1),
        );
        object.insert("matched".to_string(), json!(self.matched));
        object.insert("detail".to_string(), json!(self.detail));
        if let Some(records) = self.records_compared {
            object.insert("records_compared".to_string(), json!(records));
        }
        Value::Object(object)
    }
}

fn compare_output_directories(
    turbo_dir: &Path,
    picard_dir: &Path,
    reference: Option<&str>,
    turbo_args: &[String],
    cwd: &Path,
) -> Result<Vec<OutputComparison>, String> {
    let mut turbo_files = BTreeSet::new();
    let mut picard_files = BTreeSet::new();
    collect_files(turbo_dir, turbo_dir, &mut turbo_files)?;
    collect_files(picard_dir, picard_dir, &mut picard_files)?;

    let mut all_files: BTreeSet<PathBuf> = turbo_files.union(&picard_files).cloned().collect();
    let command = &turbo_args[0];
    let index_input = (command == "BuildBamIndex")
        .then(|| {
            turbo_args
                .iter()
                .find_map(|arg| arg.strip_prefix("INPUT="))
                .map(|path| cwd.join(path))
        })
        .flatten();
    for arg in &turbo_args[1..] {
        let Some((key, raw)) = arg.split_once('=') else {
            continue;
        };
        if !agent_contract::is_output_argument(command, key)
            || key == "OUTPUT_DIR"
            || (key == "OUTPUT"
                && matches!(
                    command.as_str(),
                    "CollectMultipleMetrics" | "CollectSamErrorMetrics"
                ))
        {
            continue;
        }
        let rel = Path::new(raw)
            .strip_prefix(turbo_dir)
            .map_err(|error| error.to_string())?;
        all_files.insert(rel.to_path_buf());
    }
    if all_files.is_empty() {
        return Ok(vec![OutputComparison {
            path: "outputs".to_string(),
            kind: "missing",
            matched: false,
            detail: "neither run produced the expected output files".to_string(),
            records_compared: None,
        }]);
    }
    let mut results = Vec::with_capacity(all_files.len());
    for rel in all_files {
        let rel_display = rel.display().to_string();
        let turbo_path = turbo_dir.join(&rel);
        let picard_path = picard_dir.join(&rel);
        if !turbo_files.contains(&rel) {
            results.push(OutputComparison {
                path: rel_display,
                kind: "missing",
                matched: false,
                detail: if picard_files.contains(&rel) {
                    "produced by Picard but missing in turbo-picard"
                } else {
                    "declared output missing from both runs"
                }
                .to_string(),
                records_compared: None,
            });
            continue;
        }
        if !picard_files.contains(&rel) {
            results.push(OutputComparison {
                path: rel_display,
                kind: "missing",
                matched: false,
                detail: "produced by turbo-picard but missing in Picard".to_string(),
                records_compared: None,
            });
            continue;
        }
        if let Some(bam) = &index_input
            && rel_display.to_ascii_lowercase().ends_with(".bai")
        {
            results.push(compare_index_queries(
                &turbo_path,
                &picard_path,
                bam,
                bam,
                &rel_display,
            )?);
            continue;
        }
        results.push(compare_output_file(
            &turbo_path,
            &picard_path,
            &rel_display,
            reference,
        )?);
    }
    Ok(results)
}

fn collect_files(root: &Path, current: &Path, out: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(current).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_symlink() || !(kind.is_dir() || kind.is_file()) {
            return Err("verify accepts regular output files only".to_string());
        }
        if kind.is_dir() {
            collect_files(root, &path, out)?;
        } else {
            let rel = path
                .strip_prefix(root)
                .map_err(|error| error.to_string())?
                .to_path_buf();
            out.insert(rel);
        }
    }
    Ok(())
}

pub(crate) fn compare_existing(
    pairs: &[(String, String)],
    reference: Option<&str>,
    bytewise: bool,
) -> Result<Value, CommandError> {
    let mut outputs = Vec::with_capacity(pairs.len());
    for (index, (left, right)) in pairs.iter().enumerate() {
        let a = Path::new(left);
        let b = Path::new(right);
        let pair = index + 1;
        if !a.is_file() || !b.is_file() {
            let missing = if a.is_file() { right } else { left };
            return Err(
                format!("pair {pair} needs two regular files. Cannot read {missing}").into(),
            );
        }
        if hts_io::same_path(a, b) {
            return Err(format!(
                "pair {pair} refers to the same file twice. Supply two independent outputs."
            )
            .into());
        }
        let result = if bytewise {
            let (matched, detail) = crate::verify_stream::compare_file_bytes(a, b)?;
            OutputComparison {
                path: left.clone(),
                kind: "bytes",
                matched,
                detail,
                records_compared: None,
            }
        } else {
            if file_family(left) != file_family(right) {
                return Err(format!(
                    "pair {pair} has different file types. Use matching formats or --bytewise."
                )
                .into());
            }
            compare_output_file(a, b, left, reference)
                .map_err(|error| format!("pair {pair} could not be compared: {error}"))?
        };
        outputs.push(result);
    }
    let mut report = complete_report(
        json!({
            "schema_version": 1, "command": "files", "mode": "files",
            "turbo_picard_version": env!("CARGO_PKG_VERSION"), "bytewise": bytewise,
        }),
        outputs,
    );
    for (index, (_, right)) in pairs.iter().enumerate() {
        report["outputs"][index]["compared_with"] = json!(right);
    }
    Ok(report)
}

fn file_family(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if [".vcf.gz", ".vcf.bgz", ".vcf.bgzf"]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
    {
        return "vcf";
    }
    match hts_io::path_extension_lower(path).as_deref() {
        Some("sam" | "bam" | "cram") => "alignment",
        Some("pdf") => "pdf",
        Some("bai") => "bai",
        Some("gz" | "bgz" | "bgzf") => "gzip",
        Some("vcf") => "vcf",
        _ => "plain",
    }
}

fn compare_output_file(
    turbo_path: &Path,
    picard_path: &Path,
    rel_display: &str,
    reference: Option<&str>,
) -> Result<OutputComparison, String> {
    match file_family(rel_display) {
        "alignment" => compare_alignment(turbo_path, picard_path, rel_display, reference),
        "pdf" => compare_pdf(turbo_path, picard_path, rel_display),
        "bai" => compare_bai(turbo_path, picard_path, rel_display),
        family => crate::verify_stream::compare_text_or_bytes(
            turbo_path,
            picard_path,
            rel_display,
            family == "vcf",
        ),
    }
}

fn compare_alignment(
    turbo_path: &Path,
    picard_path: &Path,
    rel_display: &str,
    reference: Option<&str>,
) -> Result<OutputComparison, String> {
    let mut turbo_reader =
        hts_io::open_reader(turbo_path, reference).map_err(|error| error.to_string())?;
    let mut picard_reader =
        hts_io::open_reader(picard_path, reference).map_err(|error| error.to_string())?;

    if let Some(header_diff) = compare_sam_headers(turbo_reader.header(), picard_reader.header()) {
        return Ok(OutputComparison {
            path: rel_display.to_string(),
            kind: "alignment",
            matched: false,
            detail: header_diff,
            records_compared: Some(0),
        });
    }

    let mut compared = 0;
    let diff = compare_record_streams(&mut turbo_reader, &mut picard_reader, &mut compared)?;
    Ok(OutputComparison {
        path: rel_display.to_string(),
        kind: "alignment",
        matched: diff.is_none(),
        detail: diff.unwrap_or_else(|| "sort order, contig names and lengths, read groups, ordered records, flags and tags match".to_string()),
        records_compared: Some(compared),
    })
}

fn compare_record_streams(
    left: &mut impl BamRead,
    right: &mut impl BamRead,
    compared: &mut u64,
) -> Result<Option<String>, String> {
    let mut a = bam::Record::new();
    let mut b = bam::Record::new();
    loop {
        match (left.read(&mut a), right.read(&mut b)) {
            (None, None) => return Ok(None),
            (Some(Ok(())), Some(Ok(()))) => {
                if let Some(diff) = compare_bam_records(&a, &b) {
                    return Ok(Some(format!("record {}: {diff}", *compared + 1)));
                }
                *compared += 1;
            }
            (Some(Err(error)), _) => return Err(format!("failed reading left alignment: {error}")),
            (_, Some(Err(error))) => {
                return Err(format!("failed reading right alignment: {error}"));
            }
            (Some(Ok(())), None) => {
                return Ok(Some(format!(
                    "left file has extra records after {compared}"
                )));
            }
            (None, Some(Ok(()))) => {
                return Ok(Some(format!(
                    "right file has extra records after {compared}"
                )));
            }
        }
    }
}

fn compare_sam_headers(turbo: &bam::HeaderView, picard: &bam::HeaderView) -> Option<String> {
    let turbo_text = String::from_utf8_lossy(turbo.as_bytes());
    let picard_text = String::from_utf8_lossy(picard.as_bytes());
    let turbo_so = header_so(&turbo_text);
    let picard_so = header_so(&picard_text);
    if turbo_so != picard_so {
        return Some(format!(
            "header sort order differs: left={turbo_so:?}, right={picard_so:?}"
        ));
    }
    let turbo_sq = header_sq(&turbo_text);
    let picard_sq = header_sq(&picard_text);
    if turbo_sq != picard_sq {
        return Some("header @SQ contigs differ".to_string());
    }
    let turbo_rg = header_rg(&turbo_text);
    let picard_rg = header_rg(&picard_text);
    if turbo_rg != picard_rg {
        return Some("header @RG lines differ".to_string());
    }
    None
}

fn header_so(header: &str) -> Option<String> {
    header
        .lines()
        .find(|line| line.starts_with("@HD\t"))
        .and_then(|line| {
            line.split('\t')
                .find_map(|field| field.strip_prefix("SO:").map(str::to_string))
        })
}

fn header_sq(header: &str) -> Vec<(String, String)> {
    header
        .lines()
        .filter(|line| line.starts_with("@SQ\t"))
        .map(|line| {
            let mut sn = String::new();
            let mut ln = String::new();
            for field in line.split('\t').skip(1) {
                if let Some(value) = field.strip_prefix("SN:") {
                    sn = value.to_string();
                } else if let Some(value) = field.strip_prefix("LN:") {
                    ln = value.to_string();
                }
            }
            (sn, ln)
        })
        .collect()
}

fn header_rg(header: &str) -> Vec<String> {
    let mut groups = header
        .lines()
        .filter(|line| line.starts_with("@RG\t"))
        .map(|line| {
            let mut fields = line.split('\t').skip(1).collect::<Vec<_>>();
            fields.sort_unstable();
            fields.join("\t")
        })
        .collect::<Vec<_>>();
    groups.sort_unstable();
    groups
}

fn compare_bam_records(left: &bam::Record, right: &bam::Record) -> Option<String> {
    if left.qname() != right.qname() {
        return Some("read name or record order differs".to_string());
    }
    if left.flags() != right.flags() {
        return Some(format!(
            "flags differ (left={}, right={})",
            left.flags(),
            right.flags()
        ));
    }
    if left.tid() != right.tid() {
        return Some("reference ID differs".to_string());
    }
    if left.pos() != right.pos() {
        return Some("position differs".to_string());
    }
    if left.mapq() != right.mapq() {
        return Some("mapping quality differs".to_string());
    }
    if left.raw_cigar() != right.raw_cigar() {
        return Some("CIGAR differs".to_string());
    }
    if left.mtid() != right.mtid() || left.mpos() != right.mpos() {
        return Some("mate reference or position differs".to_string());
    }
    if left.insert_size() != right.insert_size() {
        return Some("template length differs".to_string());
    }
    if left.seq_len() != right.seq_len()
        || (left.seq().encoded != right.seq().encoded
            && left.seq().as_bytes() != right.seq().as_bytes())
    {
        return Some("sequence differs".to_string());
    }
    if left.qual() != right.qual() {
        return Some("base qualities differ".to_string());
    }
    let mut a = left.aux_iter();
    let mut b = right.aux_iter();
    loop {
        match (a.next(), b.next()) {
            (None, None) => return None,
            (Some(Ok(x)), Some(Ok(y))) if x == y => {}
            (Some(Err(_)), _) | (_, Some(Err(_))) => {
                return Some("invalid auxiliary tag".to_string());
            }
            _ => break,
        }
    }
    let (Ok(a), Ok(b)) = (canonical_aux(left), canonical_aux(right)) else {
        return Some("invalid or duplicate auxiliary tag".to_string());
    };
    if a == b {
        return None;
    }
    let tag = a
        .iter()
        .find(|(key, value)| !b.iter().any(|(other, v)| other == key && v == value))
        .or_else(|| {
            b.iter()
                .find(|(key, _)| !a.iter().any(|(other, _)| key == other))
        });
    Some(tag.map_or_else(
        || "auxiliary tags differ".to_string(),
        |(key, _)| {
            format!(
                "auxiliary tag {} differs or is absent",
                String::from_utf8_lossy(key)
            )
        },
    ))
}

type Tags<'a> = Vec<(&'a [u8], bam::record::Aux<'a>)>;

fn canonical_aux(record: &bam::Record) -> Result<Tags<'_>, ()> {
    let mut tags = record
        .aux_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ())?;
    tags.sort_unstable_by_key(|(key, _)| *key);
    if tags.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(());
    }
    Ok(tags)
}

fn compare_pdf(
    turbo_path: &Path,
    picard_path: &Path,
    rel_display: &str,
) -> Result<OutputComparison, String> {
    let both_pdf = crate::verify_stream::pdf_markers(turbo_path)?
        && crate::verify_stream::pdf_markers(picard_path)?;
    Ok(OutputComparison {
        path: rel_display.to_string(),
        kind: "pdf_chart_summary",
        matched: both_pdf,
        detail: if both_pdf {
            "both PDF envelopes have header and end markers. Chart content was not compared"
                .to_string()
        } else {
            "missing PDF header or end marker".to_string()
        },
        records_compared: None,
    })
}

fn compare_bai(
    turbo_path: &Path,
    picard_path: &Path,
    rel_display: &str,
) -> Result<OutputComparison, String> {
    if let (Some(a), Some(b)) = (sibling_bam(turbo_path), sibling_bam(picard_path)) {
        return compare_index_queries(turbo_path, picard_path, &a, &b, rel_display);
    }
    let (identical, detail) = crate::verify_stream::compare_file_bytes(turbo_path, picard_path)?;
    Ok(OutputComparison {
        path: rel_display.to_string(),
        kind: "bai_index",
        matched: identical,
        detail: format!("{detail}. Both sibling BAMs are required for indexed queries"),
        records_compared: None,
    })
}

fn compare_index_queries(
    left_index: &Path,
    right_index: &Path,
    left_bam: &Path,
    right_bam: &Path,
    name: &str,
) -> Result<OutputComparison, String> {
    let open = |bam: &Path, index: &Path| {
        bam::IndexedReader::from_path_and_index(bam, index)
            .map_err(|error| format!("failed opening indexed BAM {}: {error}", bam.display()))
    };
    let mut a = open(left_bam, left_index)?;
    let mut b = open(right_bam, right_index)?;
    let mut compared = 0;
    let mut diff = compare_sam_headers(a.header(), b.header());
    if diff.is_none() {
        for tid in 0..a.header().target_count() {
            for reader in [&mut a, &mut b] {
                reader
                    .fetch(tid)
                    .map_err(|e| format!("index query failed for contig {}: {e}", tid + 1))?;
            }
            if let Some(issue) = compare_record_streams(&mut a, &mut b, &mut compared)? {
                diff = Some(format!("query for contig {}: {issue}", tid + 1));
                break;
            }
        }
    }
    Ok(OutputComparison {
        path: name.to_string(),
        kind: "bai_queries",
        matched: diff.is_none(),
        detail: diff.unwrap_or_else(|| {
            "ordered records returned by whole-contig index queries match".to_string()
        }),
        records_compared: Some(compared),
    })
}

fn sibling_bam(bai_path: &Path) -> Option<PathBuf> {
    let file_name = bai_path.file_name()?.to_str()?;
    let parent = bai_path.parent()?;
    let candidate = if let Some(stripped) = file_name.strip_suffix(".bam.bai") {
        parent.join(format!("{stripped}.bam"))
    } else {
        bai_path.with_extension("bam")
    };
    candidate.is_file().then_some(candidate)
}

pub(crate) fn format_verify_human(report: &Value) -> String {
    let command = report["command"].as_str().unwrap_or("unknown");
    let verdict = report["verdict"].as_str().unwrap_or("unknown");
    let public = crate::verify_report::PublicReport::from_private(report);
    let mut lines = vec![
        public.headline(),
        format!("command={command}"),
        format!("verdict={verdict}"),
    ];

    if report["mode"] == "demo" {
        lines.push(
            "Built-in example · Native MarkDuplicates vs bundled Picard 3.4.0 results".to_string(),
        );
    }
    if report["mode"] == "run" && report["expected_picard_version"].is_string() {
        lines.push(format!(
            "picard_version={}",
            report["picard_version"].as_str().unwrap_or("unconfirmed")
        ));
    } else if report["picard"]["exit_code"].is_i64() {
        lines.push(
            "Reference version was not checked. Use --expect-picard X.Y.Z to require it."
                .to_string(),
        );
    }
    if let Some(reason) = report["error"].as_str() {
        lines.push(reason.to_string());
    }
    if verdict == "unavailable" {
        lines.push(format!(
            "fallback_ready={}",
            report["fallback_ready"].as_bool().unwrap_or(false)
        ));
        if let Some(hint) = report["fallback_install_hint"].as_str() {
            lines.push(format!("fallback_install_hint={hint}"));
        }
        lines.push(public.guidance().to_string());
        return lines.join("\n");
    }

    if let Some(require_native) = report["require_native"].as_bool() {
        lines.push(format!("require_native={require_native}"));
    }
    if let Some(code) = report["turbo"]["exit_code"].as_i64() {
        lines.push(format!("turbo_exit_code={code}"));
    }
    if let Some(wall) = report["turbo"]["wall_ms"].as_u64() {
        lines.push(format!("turbo_wall_ms={wall}"));
    }
    if let Some(code) = report["picard"]["exit_code"].as_i64() {
        lines.push(format!("picard_exit_code={code}"));
    }
    if let Some(wall) = report["picard"]["wall_ms"].as_u64() {
        lines.push(format!("picard_wall_ms={wall}"));
    }
    if let Some(speedup) = report["speedup"].as_f64() {
        lines.push(format!("speedup={speedup:.2}x"));
    }

    if let Some(outputs) = report["outputs"].as_array() {
        for output in outputs {
            let path = output["path"].as_str().unwrap_or("unknown");
            let kind = output["kind"].as_str().unwrap_or("unknown");
            let peer = output["compared_with"]
                .as_str()
                .map_or_else(String::new, |p| format!(" compared_with={p}"));
            let matched = output["matched"].as_bool().unwrap_or(false);
            let detail = output["detail"].as_str().unwrap_or("");
            let records = output["records_compared"]
                .as_u64()
                .map_or_else(String::new, |count| format!(" records_compared={count}"));
            lines.push(format!(
                "output={path}{peer} kind={kind} matched={matched}{records} detail={detail}"
            ));
        }
    }

    if verdict != "pass" && verdict != "mismatch" {
        if let Some(tail_text) = report["turbo"]["stderr_tail"].as_str()
            && !tail_text.trim().is_empty()
        {
            lines.push(format!("turbo_stderr_tail={}", tail_text.trim()));
        }
        if let Some(tail_text) = report["picard"]["stderr_tail"].as_str()
            && !tail_text.trim().is_empty()
        {
            lines.push(format!("picard_stderr_tail={}", tail_text.trim()));
        }
    }

    lines.push(public.guidance().to_string());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_missing_and_unpaired_outputs_cannot_pass() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        for dir in [&a, &b] {
            fs::create_dir(dir).unwrap();
        }
        let args = [
            "MarkDuplicates".to_string(),
            format!("OUTPUT={}", a.join("a.dat").display()),
            format!("METRICS_FILE={}", a.join("b.txt").display()),
        ];
        let check = || compare_output_directories(&a, &b, None, &args, tmp.path()).unwrap();
        assert_eq!(check().iter().filter(|o| !o.matched).count(), 2);
        for dir in [&a, &b] {
            fs::write(dir.join("a.dat"), "identical").unwrap();
            assert!(check().iter().any(|o| !o.matched));
        }
        fs::write(a.join("b.txt"), "identical").unwrap();
        assert_eq!(check().iter().filter(|o| !o.matched).count(), 1);
        fs::write(b.join("b.txt"), "identical").unwrap();
        assert!(check().iter().all(|o| o.matched));
        fs::write(b.join("extra"), "extra").unwrap();
        assert!(check().iter().any(|o| !o.matched));
    }

    #[test]
    fn picard_metrics_comparison_ignores_header_comments_and_catches_value_diffs() {
        let left = "# Picard\n# Started on: Mon\n## METRICS CLASS\tpicard.sam.DuplicationMetrics\nLIBRARY\tREAD_PAIRS\nlib1\t100\n\n## HISTOGRAM\tjava.lang.Double\nBIN\tVALUE\n1\t1.0\n";
        let right = "# Turbo Picard\n## METRICS CLASS\tpicard.sam.DuplicationMetrics\nLIBRARY\tREAD_PAIRS\nlib1\t100\n\n## HISTOGRAM\tjava.lang.Double\nBIN\tVALUE\n1\t1.0\n";
        let same = crate::verify_stream::compare_lines(
            left.as_bytes(),
            right.as_bytes(),
            "metrics.txt",
            false,
        )
        .unwrap();
        assert!(same.matched, "{}", same.detail);

        let altered = right.replace("lib1\t100", "lib1\t101");
        let diff = crate::verify_stream::compare_lines(
            left.as_bytes(),
            altered.as_bytes(),
            "metrics.txt",
            false,
        )
        .unwrap();
        assert!(!diff.matched);
        assert!(diff.detail.contains("100"), "{}", diff.detail);
    }

    #[test]
    fn safe_output_relpath_confines_absolute_and_parent_traversal_paths() {
        assert_eq!(
            safe_output_relpath("out/marked.bam", 0).unwrap(),
            PathBuf::from("out/marked.bam")
        );
        assert_eq!(
            safe_output_relpath("/tmp/marked.bam", 1).unwrap(),
            PathBuf::from("output_1/marked.bam")
        );
        assert_eq!(
            safe_output_relpath("../escape/marked.bam", 2).unwrap(),
            PathBuf::from("output_2/marked.bam")
        );
    }

    #[test]
    fn shareable_reports_never_echo_workspace_or_record_values() {
        for kind in ["alignment", "picard_metrics", "missing", "future_kind"] {
            for field in ["path", "detail", "stderr_tail"] {
                let mut report = json!({
                    "command": "SortSam", "verdict": "mismatch",
                    "turbo": {}, "picard": {},
                    "outputs": [{"kind": kind, "matched": false}]
                });
                let canary = "PRIVATE_7e12|read-name <script>";
                report["outputs"][0][field] = json!(canary);
                report["turbo"]["stderr_tail"] = json!(canary);
                let result = crate::verify_report::PublicReport::from_private(&report).markdown();
                assert!(!result.contains("PRIVATE_7e12"), "leaked {kind} {field}");
                assert!(result.contains("mismatch"));
            }
        }
    }

    #[test]
    fn implicit_file_outputs_are_confined_before_spawning() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = [temp.path().join("turbo"), temp.path().join("picard")];
        for (command, key) in [
            ("BuildBamIndex", "I=original.bam"),
            ("CreateSequenceDictionary", "R=original.fa"),
        ] {
            let args = parse_picard_args_for_command(command, &[key.to_string()]).unwrap();
            let (left, right) =
                build_isolated_invocations(command, &args, &dirs[0], &dirs[1]).unwrap();
            for (argv, dir) in [left, right].iter().zip(&dirs) {
                assert!(
                    argv.iter().any(|arg| arg
                        .strip_prefix("OUTPUT=")
                        .is_some_and(|p| Path::new(p).starts_with(dir))),
                    "{command} did not redirect the implicit output"
                );
            }
        }
    }

    #[test]
    fn rejects_unconfined_and_nested_output_forms() {
        let dir = tempfile::tempdir().unwrap();
        for (command, args) in [
            ("FixMateInformation", vec!["I=in.bam"]),
            ("RevertSam", vec!["I=in.bam", "OM=map.txt"]),
            ("SamToFastq", vec!["I=in.bam", "OPRG=true"]),
            (
                "SortSam",
                vec!["I=in.bam", "O=out.bam", "ARGUMENTS_FILE=more.args"],
            ),
            (
                "CollectMultipleMetrics",
                vec!["O=stats", "EXT=/../../escape"],
            ),
            ("MarkDuplicates", vec!["O=out.sam", "M=./out.sam"]),
        ] {
            let args = args.into_iter().map(str::to_string).collect::<Vec<_>>();
            let parsed = parse_picard_args_for_command(command, &args).unwrap();
            assert!(
                build_isolated_invocations(
                    command,
                    &parsed,
                    &dir.path().join("turbo"),
                    &dir.path().join("picard")
                )
                .is_err(),
                "{command} accepted unconfined arguments {args:?}"
            );
        }
    }
}
