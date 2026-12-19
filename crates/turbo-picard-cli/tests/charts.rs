#[cfg(test)]
mod charts {
    use std::fs;
    use std::process::Command;

    fn pdf(kind: &str, body: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let header = "@HD\tVN:1.6\tSO:queryname\n@SQ\tSN:chr1\tLN:100\n";
        let input = dir.path().join("test.sam");
        fs::write(input, format!("{header}{body}")).unwrap();
        let command = Command::new(assert_cmd::cargo::cargo_bin!("turbo-picard"))
            .current_dir(dir.path())
            .env("TURBO_PICARD_REQUIRE_NATIVE", "1")
            .args([kind, "I=test.sam", "O=result.txt", "CHART=private-name.pdf"])
            .output()
            .unwrap();
        assert!(command.status.success(), "{command:?}");
        fs::read_to_string(dir.path().join("private-name.pdf")).unwrap()
    }

    #[test]
    fn charts_depend_on_the_data_at_the_same_output_name() {
        let low = "a\t4\t*\t0\t0\t*\t*\t0\t0\tACTG\t!!!!\n";
        let high = "a\t4\t*\t0\t0\t*\t*\t0\t0\tACTG\tIIII\n";
        for command in ["QualityScoreDistribution", "MeanQualityByCycle"] {
            let a = pdf(command, low);
            let b = pdf(command, high);
            assert!(
                a != b,
                "the chart ignored changed input values for {command}"
            );
            assert_eq!(b, pdf(command, high));
            assert!(!b.contains("private-name"));
            assert!(b.starts_with("%PDF-1.4"));
            assert!(b.contains("Phred"));
            assert!(b.contains("/Count 1"));
            assert!(b.ends_with("%%EOF\n"));
        }
    }

    #[test]
    fn separate_read_ends_and_missing_cycle_data_are_explicit() {
        let paired = concat!(
            "a\t77\t*\t0\t0\t*\t*\t0\t0\tACTG\tIIII\n",
            "a\t141\t*\t0\t0\t*\t*\t0\t0\tTTNN\tIIII\n"
        );
        let both = pdf("CollectBaseDistributionByCycle", paired);
        assert!(both.contains("/Count 2"));
        assert!(both.contains("Read 1"));
        assert!(both.contains("Read 2"));
        assert!(both.contains("100%"));
        let empty = pdf("MeanQualityByCycle", "");
        assert!(empty.contains("No observations to plot"));
        assert!(!empty.contains("NaN"));
    }
}
