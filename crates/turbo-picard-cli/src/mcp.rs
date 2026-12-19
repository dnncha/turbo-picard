use crate::command_error::CommandError;
use serde_json::{Map, Value, json};
use std::env;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
pub(crate) const OUTPUT_TAIL_BYTES: usize = 16 * 1024;
pub(crate) const REPORT_SUBCOMMANDS: [&str; 7] = [
    "capabilities",
    "doctor",
    "explain",
    "trial",
    "verify",
    "mcp",
    "AccelerationStatus",
];

const INSTRUCTIONS: &str = "turbo-picard runs selected Picard commands natively (including MarkDuplicates, SortSam, MergeSamFiles, CollectWgsMetrics, CollectHsMetrics, CollectRnaSeqMetrics, CollectMultipleMetrics, FixMateInformation, SamToFastq, FastqToSam, ValidateSamFile, and LiftoverVcf) and delegates the rest to upstream Picard when fallback_ready is true. Use it for any Picard or GATK-wrapped Picard task (picard, picard.jar, gatk MarkDuplicates, gatk CollectWgsMetrics, and similar). Call explain with the exact command and arguments (KEY=VALUE, --kebab-case, bare boolean flags, or -I style) first. Call verify before switching a workflow step to prove native output parity against upstream Picard in isolated temporary directories. Use run when status is native, or partial-native with options inside native_scope, or when fallback_ready is true. Otherwise install upstream Picard (doctor gives the hint) or call Picard directly. run refuses input collisions. Set overwrite=true only to replace an existing output.";

pub(crate) fn serve() -> i32 {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            return 1;
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = handle_message(&line)
            && (writeln!(stdout, "{response}").is_err() || stdout.flush().is_err())
        {
            return 1;
        }
    }
    0
}

fn handle_message(line: &str) -> Option<Value> {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Some(error_response(&Value::Null, -32700, "parse error"));
    };
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let id = id?;
    let result = match method {
        "initialize" => Ok(initialize_result(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => Ok(call_tool(&params)),
        _ => Err((-32601, format!("method not found: {method}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error_response(&id, code, &message),
    })
}

fn error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn initialize_result(params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(SUPPORTED_PROTOCOL_VERSIONS[0]);
    let protocol = SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .find(|version| **version == requested)
        .copied()
        .unwrap_or(SUPPORTED_PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": protocol,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "turbo-picard", "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    })
}

fn command_args_schema(description: &str) -> Value {
    json!({
        "type": "object",
        "properties": {
            "command": { "type": "string", "description": "Picard command name, for example MarkDuplicates." },
            "args": {
                "type": "array",
                "items": { "type": "string" },
                "description": description,
            },
        },
        "required": ["command"],
        "additionalProperties": false,
    })
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "capabilities",
            "title": "List turbo-picard command coverage",
            "description": "Returns the capabilities --json contract: every Picard command with native, partial-native or fallback-only status, native and fallback scope, and saved benchmark evidence. Pass command to get one entry without the benchmark table.",
            "inputSchema": {
                "type": "object",
                "properties": { "command": { "type": "string" } },
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        },
        {
            "name": "explain",
            "title": "Explain the execution path for one Picard call",
            "description": "Call first for any Picard or GATK-wrapped Picard task (such as MarkDuplicates, SortSam, CollectWgsMetrics, CollectHsMetrics, CollectRnaSeqMetrics, or MergeSamFiles). Returns explain --json for the exact command and arguments: status, native_scope, fallback_scope, execution_path, fallback_ready and declared outputs. Read-only; it does not open inputs or check option support.",
            "inputSchema": command_args_schema("Picard or GATK4-style arguments, one token per item (for example I=in.bam or -I, in.bam, --create-index, true)."),
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        },
        {
            "name": "trial",
            "title": "Print a side-by-side Picard trial contract",
            "description": "Returns trial --json: picard_argv and turbo_argv arrays, declared outputs and what to compare when evaluating turbo-picard beside upstream Picard. Read-only.",
            "inputSchema": command_args_schema("Picard or GATK4-style arguments, one token per item."),
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        },
        {
            "name": "doctor",
            "title": "Report the local turbo-picard install",
            "description": "Returns version, thread policy and fallback state as JSON, including fallback_ready and an install hint when upstream Picard is missing.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        },
        {
            "name": "run",
            "title": "Run a Picard command with turbo-picard",
            "description": "Runs turbo-picard <command> <args> without a shell. Accepts Picard KEY=VALUE and GATK4-style -I / --kebab-case flags (including bare boolean flags). Native work runs natively; anything outside native scope delegates to upstream Picard when fallback_ready is true. Refuses when an output argument names an input or an existing file unless overwrite is true. Set require_native to fail instead of delegating.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Picard command name, for example MarkDuplicates, SortSam, or CollectWgsMetrics." },
                    "args": { "type": "array", "items": { "type": "string" }, "description": "Picard or GATK4-style arguments, one token per item." },
                    "cwd": { "type": "string", "description": "Working directory for relative paths. Defaults to the server's working directory." },
                    "require_native": { "type": "boolean", "description": "Fail instead of delegating to upstream Picard." },
                    "overwrite": { "type": "boolean", "description": "Allow outputs that already exist." },
                },
                "required": ["command", "args"],
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false },
        },
        {
            "name": "verify",
            "title": "Compare native turbo-picard against upstream Picard",
            "description": "Runs turbo-picard (with TURBO_PICARD_REQUIRE_NATIVE=1) and upstream Picard side by side in isolated temporary directories without touching workspace outputs, compares alignments, metrics, indexes, and text outputs, and returns a structured pass/mismatch verdict with wall times.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Picard command name, for example MarkDuplicates or SortSam." },
                    "args": { "type": "array", "items": { "type": "string" }, "description": "Picard or GATK4-style arguments, one token per item. Declared output arguments are redirected into temporary directories." },
                    "expected_picard_version": { "type": "string", "description": "Require an exact upstream release such as 3.4.0 before running either workload." },
                    "cwd": { "type": "string", "description": "Working directory for relative input paths. Defaults to the server's working directory." },
                },
                "required": ["command", "args"],
                "additionalProperties": false,
            },
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
        },
    ])
}

fn call_tool(params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let arguments = params
        .get("arguments")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let outcome = match name {
        "capabilities" => capabilities_tool(&arguments),
        "explain" => report_tool("explain", &arguments),
        "trial" => report_tool("trial", &arguments),
        "doctor" => doctor_tool(),
        "run" => run_tool(&arguments).map_err(|error| error.to_string()),
        "verify" => crate::mcp_verify::verify_tool(&arguments).map_err(|error| error.to_string()),
        _ => Err(format!("unknown tool: {name}")),
    };
    match outcome {
        Ok((structured, is_error)) => json!({
            "content": [{ "type": "text", "text": structured.to_string() }],
            "structuredContent": structured,
            "isError": is_error,
        }),
        Err(message) => json!({
            "content": [{ "type": "text", "text": message }],
            "isError": true,
        }),
    }
}

pub(crate) fn string_field(
    arguments: &Map<String, Value>,
    key: &str,
) -> Result<Option<String>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn bool_field(arguments: &Map<String, Value>, key: &str) -> Result<bool, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format!("{key} must be a boolean")),
    }
}

pub(crate) fn args_field(arguments: &Map<String, Value>) -> Result<Vec<String>, String> {
    match arguments.get("args") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| "args must be an array of strings".to_string())
            })
            .collect(),
        Some(_) => Err("args must be an array of strings".to_string()),
    }
}

pub(crate) fn required_command(arguments: &Map<String, Value>) -> Result<String, String> {
    let command = string_field(arguments, "command")?
        .filter(|command| !command.trim().is_empty())
        .ok_or_else(|| "command is required".to_string())?;
    if command.starts_with('-') {
        return Err(format!("command must be a Picard command name: {command}"));
    }
    Ok(command)
}

pub(crate) struct Captured {
    pub(crate) exit_code: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

pub(crate) fn run_self(
    args: &[String],
    cwd: Option<&Path>,
    require_native: bool,
) -> Result<Captured, String> {
    let exe = env::current_exe().map_err(|error| format!("cannot locate turbo-picard: {error}"))?;
    let mut command = Command::new(exe);
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    if require_native {
        command.env("TURBO_PICARD_REQUIRE_NATIVE", "1");
    }
    let output = command
        .output()
        .map_err(|error| format!("failed to start turbo-picard: {error}"))?;
    Ok(Captured {
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn parse_json_report(captured: &Captured) -> Result<(Value, bool), String> {
    if captured.exit_code != 0 {
        return Err(captured.stderr.trim().to_string());
    }
    serde_json::from_str(&captured.stdout)
        .map(|value| (value, false))
        .map_err(|error| format!("turbo-picard returned invalid JSON: {error}"))
}

fn capabilities_tool(arguments: &Map<String, Value>) -> Result<(Value, bool), String> {
    let mut args = vec!["capabilities".to_string(), "--json".to_string()];
    if let Some(command) = string_field(arguments, "command")? {
        args.push("--command".to_string());
        args.push(command);
    }
    parse_json_report(&run_self(&args, None, false)?)
}

fn report_tool(report: &str, arguments: &Map<String, Value>) -> Result<(Value, bool), String> {
    let mut args = vec![
        report.to_string(),
        "--json".to_string(),
        required_command(arguments)?,
    ];
    args.extend(args_field(arguments)?);
    parse_json_report(&run_self(&args, None, false)?)
}

fn doctor_tool() -> Result<(Value, bool), String> {
    let captured = run_self(&["doctor".to_string()], None, false)?;
    if captured.exit_code != 0 {
        return Err(captured.stderr.trim().to_string());
    }
    Ok((doctor_json(&captured.stdout), false))
}

fn doctor_json(text: &str) -> Value {
    let mut report = Map::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = match value {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            other => Value::String(other.to_string()),
        };
        report.insert(key.to_string(), value);
    }
    Value::Object(report)
}

fn run_tool(arguments: &Map<String, Value>) -> Result<(Value, bool), CommandError> {
    let command = required_command(arguments)?;
    if REPORT_SUBCOMMANDS.contains(&command.as_str()) {
        return Err(format!("{command} is a report; call its own tool instead of run").into());
    }
    if super::command_matrix_entry(&command).is_none()
        && !super::is_picard_reference_command(&command)
    {
        return Err(CommandError::unsupported_command(&command));
    }
    let args = args_field(arguments)?;
    let cwd = match string_field(arguments, "cwd")? {
        Some(cwd) => PathBuf::from(cwd),
        None => {
            env::current_dir().map_err(|error| format!("cannot read working directory: {error}"))?
        }
    };
    if !cwd.is_dir() {
        return Err(format!("cwd is not a directory: {}", cwd.display()).into());
    }
    let overwrite = bool_field(arguments, "overwrite")?;
    let require_native = bool_field(arguments, "require_native")?;
    let declared = guard_outputs(&command, &args, &cwd, overwrite)?;
    let mut invocation = vec![command.clone()];
    invocation.extend(args);
    let captured = run_self(&invocation, Some(&cwd), require_native)?;
    let readiness = super::fallback_readiness();
    let status = super::command_matrix_entry(&command)
        .map_or_else(|| "fallback-only".to_string(), |entry| entry.status);
    let report = json!({
        "command": command,
        "argv": std::iter::once("turbo-picard".to_string()).chain(invocation.iter().skip(1).cloned()).collect::<Vec<_>>(),
        "cwd": cwd.display().to_string(),
        "status": status,
        "require_native": require_native,
        "fallback_ready": readiness.ready && !require_native,
        "exit_code": captured.exit_code,
        "declared_outputs": declared,
        "stdout_tail": tail(&captured.stdout),
        "stderr_tail": tail(&captured.stderr),
    });
    Ok((report, captured.exit_code != 0))
}

fn guard_outputs(
    command: &str,
    args: &[String],
    cwd: &Path,
    overwrite: bool,
) -> Result<Vec<String>, String> {
    crate::agent_contract::check_paths(command, args, cwd, Some(overwrite))
}

pub(crate) fn tail(text: &str) -> String {
    if text.len() <= OUTPUT_TAIL_BYTES {
        return text.to_string();
    }
    let mut start = text.len() - OUTPUT_TAIL_BYTES;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn notifications_get_no_response_and_unknown_methods_error() {
        assert!(
            handle_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none()
        );
        let response =
            handle_message(r#"{"jsonrpc":"2.0","id":3,"method":"resources/list"}"#).unwrap();
        assert_eq!(response["error"]["code"], -32601);
        let response = handle_message("not json").unwrap();
        assert_eq!(response["error"]["code"], -32700);
    }

    #[test]
    fn initialize_negotiates_a_supported_protocol() {
        let response = handle_message(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
        )
        .unwrap();
        assert_eq!(response["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(response["result"]["serverInfo"]["name"], "turbo-picard");
        let response = handle_message(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
        )
        .unwrap();
        assert_eq!(
            response["result"]["protocolVersion"],
            SUPPORTED_PROTOCOL_VERSIONS[0]
        );
    }

    #[test]
    fn tools_list_names_every_tool() {
        let names = tool_definitions()
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "capabilities",
                "explain",
                "trial",
                "doctor",
                "run",
                "verify"
            ]
        );
    }

    #[test]
    fn doctor_text_becomes_typed_json() {
        let report = doctor_json("fallback_ready=false\nfallback_command=not-found\nnoise\n");
        assert_eq!(report["fallback_ready"], false);
        assert_eq!(report["fallback_command"], "not-found");
    }

    #[test]
    fn run_guard_rejects_outputs_that_overwrite_inputs_or_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("in.bam"), b"x").unwrap();
        let error = guard_outputs(
            "SortSam",
            &strings(&["I=in.bam", "O=in.bam"]),
            dir.path(),
            true,
        )
        .unwrap_err();
        assert!(error.contains("also an input"), "{error}");
        std::fs::write(dir.path().join("exists.bam"), b"x").unwrap();
        let error = guard_outputs(
            "SortSam",
            &strings(&["I=in.bam", "O=exists.bam"]),
            dir.path(),
            false,
        )
        .unwrap_err();
        assert!(error.contains("overwrite"), "{error}");
        assert_eq!(
            guard_outputs(
                "SortSam",
                &strings(&["--INPUT", "in.bam", "O=exists.bam"]),
                dir.path(),
                true
            )
            .unwrap(),
            ["exists.bam"]
        );
        assert_eq!(
            guard_outputs(
                "SortSam",
                &strings(&["I=in.bam", "O=new.bam"]),
                dir.path(),
                false
            )
            .unwrap(),
            ["new.bam"]
        );
    }

    #[test]
    fn run_guards_every_selected_metrics_output_and_vcf_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let input = cwd.join("in.bam");
        std::fs::write(&input, b"preserve").unwrap();
        for (command, extra, output) in [
            (
                "CollectMultipleMetrics",
                "PROGRAM=CollectWgsMetrics",
                "new.wgs_metrics.txt",
            ),
            (
                "CollectMultipleMetrics",
                "PROGRAM=CollectInsertSizeMetrics",
                "new.insert_size_histogram.pdf",
            ),
            (
                "CollectSamErrorMetrics",
                "ERROR_METRICS=null",
                "new.error_by_all.txt",
            ),
            ("SortVcf", "CREATE_INDEX=true", "new.idx"),
        ] {
            let path = cwd.join(output);
            std::fs::write(&path, b"existing").unwrap();
            let mut args = strings(&["I=in.bam", "O=new", extra]);
            if command != "SortVcf" {
                args.push("EXT=.txt".to_string());
            }
            if command == "CollectSamErrorMetrics" {
                args.push("ERROR_METRICS=ERROR".to_string());
            }
            assert!(
                guard_outputs(command, &args, cwd, false)
                    .unwrap_err()
                    .contains("overwrite"),
                "{output}"
            );
            assert!(guard_outputs(command, &args, cwd, true).is_ok(), "{output}");
            std::fs::remove_file(&path).unwrap();
            std::fs::hard_link(&input, &path).unwrap();
            assert!(
                guard_outputs(command, &args, cwd, true)
                    .unwrap_err()
                    .contains("also an input"),
                "{output}"
            );
            std::fs::remove_file(&path).unwrap();
        }
        let args = strings(&["I=in.bam", "O=result", "PROGRAM=CollectQualityYieldMetrics"]);
        std::fs::write(cwd.join("result.wgs_metrics"), b"unrelated").unwrap();
        assert!(guard_outputs("CollectMultipleMetrics", &args, cwd, false).is_ok());
    }

    #[test]
    fn new_paths_with_equivalent_parent_directories_cannot_collide() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        std::fs::create_dir(cwd.join("nested")).unwrap();
        let args = strings(&["I=in.bam", "O=new.bam", "M=nested/../new.bam"]);
        assert!(
            guard_outputs("MarkDuplicates", &args, cwd, true)
                .unwrap_err()
                .contains("duplicate output")
        );
    }

    #[test]
    fn run_rejects_reports_and_unknown_commands() {
        let mut arguments = Map::new();
        arguments.insert("command".to_string(), json!("explain"));
        arguments.insert("args".to_string(), json!([]));
        assert!(matches!(
            run_tool(&arguments),
            Err(CommandError::Failed(message)) if message.contains("report")
        ));
        arguments.insert("command".to_string(), json!("NotAPicardTool"));
        assert!(matches!(
            run_tool(&arguments),
            Err(CommandError::Unsupported(_))
        ));
    }

    #[test]
    fn run_guard_blocks_case_insensitive_kebab_and_fastq_input_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("in.bam"), b"x").unwrap();
        for args in [
            vec!["-i", "in.bam", "-o", "in.bam"],
            vec!["--input", "in.bam", "--output", "in.bam"],
            vec!["i=in.bam", "--metrics-file=in.bam"],
        ] {
            let error =
                guard_outputs("MarkDuplicates", &strings(&args), dir.path(), true).unwrap_err();
            assert!(error.contains("also an input"), "{args:?}: {error}");
        }
        std::fs::write(dir.path().join("r1.fq"), b"@r1\nACGT\n+\nIIII\n").unwrap();
        let error = guard_outputs(
            "FastqToSam",
            &strings(&["--fastq", "r1.fq", "--output", "r1.fq"]),
            dir.path(),
            true,
        )
        .unwrap_err();
        assert!(error.contains("also an input"), "{error}");
        assert_eq!(
            guard_outputs(
                "MarkDuplicates",
                &strings(&[
                    "-I",
                    "in.bam",
                    "--output",
                    "marked.bam",
                    "--metrics-file",
                    "metrics.txt",
                    "--create-index",
                    "true",
                ]),
                dir.path(),
                false,
            )
            .unwrap(),
            ["marked.bam", "metrics.txt"]
        );
    }

    #[test]
    fn run_checks_implicit_outputs_sidecars_and_hard_linked_inputs() {
        let dir = tempfile::tempdir().unwrap();
        for path in ["sample.bai", "ref.dict", "result.bam.md5", "input.bam"] {
            std::fs::write(dir.path().join(path), b"protected").unwrap();
        }
        for (command, args) in [
            ("BuildBamIndex", vec!["I=sample.bam"]),
            ("CreateSequenceDictionary", vec!["R=ref.fa"]),
            (
                "SortSam",
                vec!["I=input.bam", "O=sample.bam", "--create-index"],
            ),
            (
                "SortSam",
                vec!["I=input.bam", "O=result.bam", "CREATE_MD5_FILE=true"],
            ),
        ] {
            let error = guard_outputs(command, &strings(&args), dir.path(), false).unwrap_err();
            assert!(error.contains("overwrite"), "{error}");
        }
        std::fs::hard_link(dir.path().join("input.bam"), dir.path().join("alias.bam")).unwrap();
        let error = guard_outputs(
            "SortSam",
            &strings(&["I=input.bam", "O=alias.bam"]),
            dir.path(),
            true,
        )
        .unwrap_err();
        assert!(error.contains("also an input"), "{error}");
    }

    #[test]
    fn tail_keeps_the_end_on_a_char_boundary() {
        let text = format!("{}é{}", "a".repeat(10), "b".repeat(OUTPUT_TAIL_BYTES - 1));
        let kept = tail(&text);
        assert!(kept.len() <= OUTPUT_TAIL_BYTES);
        assert!(kept.ends_with('b'));
    }
}
