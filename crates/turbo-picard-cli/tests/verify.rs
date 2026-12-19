#[cfg(test)]
mod verification {
    use serde_json::Value;
    use std::fs;
    use std::path::Path;
    use std::process::{Command, Output};

    fn cli(cwd: &Path) -> Command {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("turbo-picard"));
        cmd.current_dir(cwd)
            .env("TURBO_PICARD_DISABLE_AUTO_FALLBACK", "1")
            .env_remove("TURBO_PICARD_FALLBACK_COMMAND")
            .env_remove("PICARD_JAR");
        cmd
    }

    fn verify(cwd: &Path, args: &[&str], code: i32) -> Output {
        let output = cli(cwd)
            .arg("verify")
            .args(args)
            .output()
            .expect("verify must start");
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        output
    }

    fn report(output: &Output) -> Value {
        serde_json::from_slice(&output.stdout).expect("verify must return JSON")
    }

    #[test]
    fn files_supports_multiple_pairs_without_java_and_writes_reviewable_reports() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let metrics =
            "# Run PRIVATE_401\n## METRICS CLASS\tExample\nLIBRARY\tCOUNT\nPRIVATE_402\t42\n";
        fs::write(cwd.join("PRIVATE_403.txt"), metrics).unwrap();
        fs::write(cwd.join("PRIVATE_404.txt"), metrics.replace("42\n", "43\n")).unwrap();
        fs::write(cwd.join("first.raw"), [0, 1, 255]).unwrap();
        fs::write(cwd.join("second.raw"), [0, 1, 255]).unwrap();
        let args = [
            "--json",
            "--files",
            "first.raw",
            "second.raw",
            "--files",
            "PRIVATE_403.txt",
            "PRIVATE_404.txt",
            "--report-dir",
            "audit",
        ];
        let json = report(&verify(cwd, &args, 1));
        assert_eq!(json["summary"]["total"], 2);
        assert_eq!(json["summary"]["mismatched"], 1);
        assert_eq!(json["outputs"][0]["matched"], true);
        assert_eq!(json["outputs"][1]["kind"], "picard_metrics");
        assert!(
            json["outputs"][1]["detail"]
                .as_str()
                .unwrap()
                .contains("COUNT")
        );
        assert_eq!(json["outputs"][1]["records_compared"], 2);
        assert_eq!(json["outputs"][1]["compared_with"], "PRIVATE_404.txt");
        assert!(json.get("speedup").is_none() && json.get("turbo").is_none());
        let audit = cwd.join("audit");
        let private: Value =
            serde_json::from_slice(&fs::read(audit.join("private.json")).unwrap()).unwrap();
        assert_eq!(private, json);
        for file in ["summary.md", "report.html", "junit.xml"] {
            let body = fs::read_to_string(audit.join(file)).unwrap();
            assert!(!body.contains("PRIVATE_") && !body.contains("first.raw"));
            assert!(body.contains("Metrics"));
            if file == "report.html" {
                assert!(body.contains("1 of 2 checks passed"));
                assert!(body.contains("default-src 'none'"));
                assert!(!body.contains("<script"));
            } else if file == "junit.xml" {
                assert!(body.contains("failures=\"1\"") && body.contains("tests=\"2\""));
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(audit.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
        fs::write(audit.join("private.json"), "keep").unwrap();
        verify(cwd, &args, 2);
        assert_eq!(
            fs::read_to_string(audit.join("private.json")).unwrap(),
            "keep"
        );
        fs::write(
            cwd.join("PRIVATE_404.txt"),
            metrics.replace("PRIVATE_401", "HOST_2"),
        )
        .unwrap();
        verify(cwd, &args[..7], 0);
        verify(
            cwd,
            &[
                "--bytewise",
                "--files",
                "PRIVATE_403.txt",
                "PRIVATE_404.txt",
            ],
            1,
        );
    }

    #[test]
    fn invalid_inputs_never_yield_success_or_reveal_a_private_report_as_public() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        fs::write(cwd.join("a.txt"), "sensitive").unwrap();
        fs::hard_link(cwd.join("a.txt"), cwd.join("link.txt")).unwrap();
        for args in [
            vec!["--files", "a.txt", "./a.txt"],
            vec!["--files", "a.txt", "link.txt"],
            vec!["--files", "a.txt"],
            vec!["--files", "a.txt", "missing"],
            vec!["--files", "a.txt", ". "],
            vec!["--files", "a.txt", "link.txt", "SortSam"],
            vec!["--reference", "ref.fa", "SortSam"],
            vec!["--bytewise", "SortSam"],
            vec!["--shareable-report", "--json", "SortSam"],
            vec!["--format", "junit", "--format", "json", "SortSam"],
            vec!["--report-dir", "existing", "--report-dir", "new", "SortSam"],
            vec!["EstimateLibraryComplexity", "I=in.bam", "O=out.txt"],
        ] {
            let result = verify(cwd, &args, 2);
            assert!(!String::from_utf8_lossy(&result.stdout).contains("sensitive"));
        }
        let unavailable = verify(
            cwd,
            &["--format=junit", "SortSam", "I=in.bam", "O=out.bam"],
            2,
        );
        assert!(String::from_utf8_lossy(&unavailable.stdout).contains("errors=\"1\""));
    }

    #[test]
    fn alignment_comparison_checks_order_fields_and_tags_and_names_the_first_difference() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let sam = "@HD\tVN:1.6\tSO:coordinate\n@SQ\tSN:chr1\tLN:100\n@RG\tID:test\tSM:pat\nSECRET_READ\t0\tchr1\t5\t60\t3M\t*\t0\t0\tACT\tFFF\tNM:i:0\tRG:Z:test\n";
        fs::write(cwd.join("a.sam"), sam).unwrap();
        let args = ["--json", "--files", "a.sam", "b.sam"];
        fs::write(
            cwd.join("b.sam"),
            sam.replace("NM:i:0\tRG:Z:test", "RG:Z:test\tNM:i:0"),
        )
        .unwrap();
        let same = report(&verify(cwd, &args, 0));
        assert_eq!(same["outputs"][0]["records_compared"], 1);
        for (from, to, field) in [
            ("SM:pat", "SM:other", "@RG"),
            ("LN:100", "LN:101", "@SQ"),
            ("coordinate", "queryname", "sort order"),
            ("SECRET_READ", "OTHER", "read name"),
            ("READ\t0", "READ\t1024", "flags"),
            ("\t5\t", "\t6\t", "position"),
            ("\t60\t", "\t55\t", "mapping quality"),
            ("3M", "2M1S", "CIGAR"),
            ("ACT", "ACG", "sequence"),
            ("FFF", "FF!", "qualities"),
            ("NM:i:0", "NM:i:1", "tag NM"),
        ] {
            fs::write(cwd.join("b.sam"), sam.replace(from, to)).unwrap();
            let diff = report(&verify(cwd, &args, 1));
            let detail = diff["outputs"][0]["detail"].as_str().unwrap();
            assert!(
                detail.contains(field) && !detail.contains("SECRET_READ"),
                "{detail} should mention {field}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn pin_reference_before_either_workload_and_reject_self_comparison() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let binary = assert_cmd::cargo::cargo_bin!("turbo-picard");
        let script = cwd.join("reference");
        fs::write(&script, format!(
            "#!/bin/sh\nif [ \"$2\" = --version ]; then echo 'Version:3.4.0' >&2; exit 1; fi\ntouch launched\nexec \"{}\" \"$@\"\n", binary.display()
        )).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/markduplicates/basic/input.sam"),
            cwd.join("in.sam"),
        )
        .unwrap();
        let run = |program: &Path, version: &str| {
            cli(cwd)
                .env("TURBO_PICARD_FALLBACK_COMMAND", program)
                .args([
                    "verify",
                    "--json",
                    "--expect-picard",
                    version,
                    "--report-dir",
                    version,
                    "SortSam",
                    "I=in.sam",
                    "O=out.sam",
                    "SO=coordinate",
                ])
                .output()
                .unwrap()
        };
        let alias = cwd.join("alias");
        symlink(binary, &alias).unwrap();
        let self_run = run(&alias, "3.3.0");
        assert_eq!(self_run.status.code(), Some(2), "{self_run:?}");
        assert_eq!(report(&self_run)["reason"], "self_reference");
        let mismatch = run(&script, "3.5.0");
        assert_eq!(mismatch.status.code(), Some(2), "{mismatch:?}");
        let json = report(&mismatch);
        assert_eq!(json["picard_version"], "3.4.0");
        assert_eq!(json["reason"], "version_mismatch");
        assert!(json.get("turbo").is_none() && !cwd.join("launched").exists());
        let matched = run(&script, "3.4.0");
        assert!(matched.status.success(), "{matched:?}");
        assert!(
            fs::read_to_string(cwd.join("3.4.0/report.html"))
                .unwrap()
                .contains("Picard 3.4.0 (reported)")
        );
        assert!(!cwd.join("out.sam").exists());
        verify(cwd, &["--expect-picard", "3.4.0", "--demo"], 2);
        verify(cwd, &["--expect-picard", "latest", "SortSam"], 2);
    }

    #[cfg(unix)]
    #[test]
    fn implicit_outputs_never_touch_existing_files_and_failed_native_runs_skip_upstream() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let script = cwd.join("test-upstream");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\ntouch launched\nexec \"{}\" \"$@\"\n",
                assert_cmd::cargo::cargo_bin!("turbo-picard").display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let run = |args: &[&str]| {
            cli(cwd)
                .env("TURBO_PICARD_FALLBACK_COMMAND", &script)
                .args(["verify", "--json"])
                .args(args)
                .output()
                .unwrap()
        };
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/markduplicates/basic/input.sam");
        fs::copy(fixture, cwd.join("data.sam")).unwrap();
        let make = cli(cwd)
            .args(["SortSam", "I=data.sam", "O=data.bam", "SO=coordinate"])
            .output()
            .unwrap();
        assert!(make.status.success(), "{make:?}");
        fs::write(cwd.join("ref.fa"), ">test\nAC\n").unwrap();
        for (args, protected) in [
            (["BuildBamIndex", "I=data.bam"], "data.bai"),
            (["CreateSequenceDictionary", "R=ref.fa"], "ref.dict"),
        ] {
            fs::write(cwd.join(protected), "sentinel").unwrap();
            let result = run(&args);
            assert!(result.status.success(), "{result:?}");
            assert_eq!(fs::read_to_string(cwd.join(protected)).unwrap(), "sentinel");
            assert_ne!(report(&result)["outputs"][0]["kind"], "stdout");
            fs::remove_file(cwd.join("launched")).unwrap();
        }
        let before = fs::read(cwd.join("data.bam")).unwrap();
        for args in [
            vec!["FixMateInformation", "I=data.bam"],
            vec!["RevertSam", "I=data.bam", "OM=map.tsv"],
            vec![
                "CollectMultipleMetrics",
                "I=data.bam",
                "O=out",
                "EXT=/../../x",
            ],
        ] {
            assert_eq!(run(&args).status.code(), Some(2));
            assert!(!cwd.join("launched").exists());
        }
        let failure = run(&["SortSam", "I=missing.bam", "O=result.bam", "SO=coordinate"]);
        assert_eq!(failure.status.code(), Some(1), "{failure:?}");
        assert!(!cwd.join("launched").exists());
        assert_eq!(report(&failure)["picard"]["skipped"], true);
        assert!(report(&failure).get("speedup").is_none());
        assert_eq!(fs::read(cwd.join("data.bam")).unwrap(), before);
    }

    #[test]
    fn native_execution_protects_inputs_from_outputs_and_sidecars() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let original = include_bytes!("../../../fixtures/markduplicates/basic/input.sam");
        for (alias, args) in [
            (
                "other.sam",
                vec!["SortSam", "I=in.sam", "O=other.sam", "SO=coordinate"],
            ),
            ("in.sam", vec!["CleanSam", "I=in.sam", "O=in.sam"]),
            (
                "metric.txt",
                vec!["MarkDuplicates", "I=in.sam", "O=marked.bam", "M=metric.txt"],
            ),
            (
                "out.bam.md5",
                vec![
                    "SortSam",
                    "I=in.sam",
                    "O=out.bam",
                    "SO=coordinate",
                    "CREATE_MD5_FILE=true",
                ],
            ),
            (
                "out.bai",
                vec![
                    "SortSam",
                    "I=in.sam",
                    "O=out.bam",
                    "SO=coordinate",
                    "CREATE_INDEX=true",
                ],
            ),
        ] {
            let input = cwd.join("in.sam");
            fs::write(&input, original).unwrap();
            if alias != "in.sam" {
                fs::hard_link(&input, cwd.join(alias)).unwrap();
            }
            let output = cli(cwd).args(&args).output().unwrap();
            assert_eq!(output.status.code(), Some(2), "{args:?} {output:?}");
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("also an input"),
                "{output:?}"
            );
            assert_eq!(fs::read(&input).unwrap(), original);
            assert!(!cwd.join("out.bam").exists());
        }
    }

    #[test]
    fn read_group_fastqs_cannot_replace_the_input_or_merge_distinct_groups() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let input = cwd.join("source.sam");
        let text = concat!(
            "@HD\tVN:1.6\tSO:queryname\n",
            "@SQ\tSN:chr1\tLN:100\n",
            "@RG\tID:one\tSM:test\tPU:unit 1\n",
            "@RG\tID:two\tSM:test\tPU:unit_1\n",
            "read1\t4\t*\t0\t0\t*\t*\t0\t0\tACGT\tFFFF\tRG:Z:one\n",
            "read2\t4\t*\t0\t0\t*\t*\t0\t0\tTGCA\tFFFF\tRG:Z:two\n",
        );
        let run = || {
            cli(cwd)
                .args([
                    "SamToFastq",
                    "I=source.sam",
                    "OUTPUT_PER_RG=true",
                    "OUTPUT_DIR=.",
                ])
                .output()
                .unwrap()
        };
        fs::write(&input, text).unwrap();
        let result = run();
        assert!(!result.status.success(), "{result:?}");
        assert!(!cwd.join("unit_1_1.fastq").exists());
        let one = text
            .lines()
            .filter(|l| !l.contains(":two"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        fs::write(&input, &one).unwrap();
        fs::hard_link(&input, cwd.join("unit_1_1.fastq")).unwrap();
        assert!(!run().status.success());
        assert_eq!(fs::read_to_string(input).unwrap(), one);
    }

    #[test]
    fn offline_demo_checks_the_installed_binary_against_saved_upstream_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let result = report(&verify(
            cwd,
            &["--json", "--demo", "--report-dir", "example"],
            0,
        ));
        assert_eq!(result["mode"], "demo");
        assert_eq!(result["summary"]["matched"], 2);
        assert_eq!(result["summary"]["total"], 2);
        assert_eq!(result["outputs"][0]["records_compared"], 3);
        assert_eq!(result["outputs"][1]["kind"], "picard_metrics");
        assert!(result.get("speedup").is_none());
        assert!(result.get("picard").is_none());
        assert_eq!(fs::read_dir(cwd).unwrap().count(), 1);
        let html = fs::read_to_string(cwd.join("example/report.html")).unwrap();
        assert!(html.contains("three synthetic reads") && html.contains("Picard 3.4.0"));
        for args in [
            vec!["--demo", "--demo"],
            vec!["--demo", "SortSam"],
            vec!["--demo", "--files", "a", "b"],
        ] {
            verify(cwd, &args, 2);
        }
    }

    #[test]
    fn failed_file_checks_produce_a_redacted_ci_error() {
        let dir = tempfile::tempdir().unwrap();
        let result = verify(
            dir.path(),
            &[
                "--format=junit",
                "--files",
                "private-name.sam",
                "missing.sam",
                "--report-dir",
                "check",
            ],
            2,
        );
        let xml = String::from_utf8(result.stdout).unwrap();
        assert!(xml.contains("errors=\"1\"") && !xml.contains("private-name"));
        let private = fs::read_to_string(dir.path().join("check/private.json")).unwrap();
        assert!(private.contains("pair 1") && private.contains("private-name"));
    }

    #[test]
    fn index_queries_compare_records_even_when_per_contig_totals_match() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let make = |name: &str, flag: u16, padding: usize| {
            let header = format!(
                "@HD\tVN:1.6\tSO:coordinate\n@SQ\tSN:example\tLN:1000\n@CO\t{}\n",
                "x".repeat(padding)
            );
            let input = format!("{name}.sam");
            let output = format!("{name}.bam");
            fs::write(
                cwd.join(&input),
                format!("{header}record\t{flag}\texample\t1\t60\t3M\t*\t0\t0\tAAA\tFFF\n"),
            )
            .unwrap();
            let made = cli(cwd)
                .args([
                    "SortSam",
                    &format!("I={input}"),
                    &format!("O={output}"),
                    "SO=coordinate",
                    "CREATE_INDEX=true",
                    "COMPRESSION_LEVEL=0",
                ])
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        };
        make("first", 0, 10);
        make("same", 0, 120);
        make("changed", 1024, 180);
        let read = |name: &str| fs::read(cwd.join(name)).unwrap();
        assert_ne!(read("first.bai"), read("changed.bai"));
        assert_ne!(read("first.bai"), read("same.bai"));
        let compare = |other: &str, code| {
            report(&verify(
                cwd,
                &["--json", "--files", "first.bai", other],
                code,
            ))
        };
        assert_eq!(compare("same.bai", 0)["outputs"][0]["records_compared"], 1);
        let diff = compare("changed.bai", 1);
        assert!(
            diff["outputs"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("flags")
        );
    }
}
