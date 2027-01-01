use rust_htslib::bam::record::Aux;
use rust_htslib::bam::{self, Read};
use turbo_picard_core::markdup_config::MarkDuplicatesConfig;

use fixtures::{
    PairRecordFixture, duplicate_dt_tags, duplicate_fixture_writer, duplicate_set_member_tags,
    header_text, read_flags, read_has_dt_tags, read_has_no_dt_tags, write_mapped_pair_record,
    write_mate_unmapped_duplicate_fixture, write_orphaned_pair_fixture, write_q15_scoring_fixture,
};

#[test]
fn marks_duplicate_records_in_bam() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let scratch = tempdir.path().join("scratch");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/basic/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: None,
        barcode_tag: None,
        read_one_barcode_tag: None,
        read_two_barcode_tag: None,
        clear_dt: true,
        optical_duplicate_pixel_distance: None,
        compression_level: None,
        reference_sequence: None,
        tmp_dir: Some(scratch.display().to_string()),
        program_record_id: Some("MarkDuplicates".into()),
        program_group_name: None,
        program_group_version: None,
        program_group_command_line: None,
        comments: Vec::new(),
        max_records_in_ram: None,
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let flags = read_flags(&output);
    assert_eq!(flags, vec![0, 1024, 0]);
    assert!(!scratch.exists());
}

#[test]
fn marks_duplicate_pairs_and_reports_paired_metrics() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/paired/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let flags = read_flags(&output);
    assert_eq!(flags, vec![99, 1123, 99, 147, 1171, 147]);

    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("lib1\t0\t3\t0\t0\t0\t1\t0\t0.333333\t3\n"));
    assert!(metrics_text.contains("BIN\tCoverageMult\tall_sets\tnon_optical_sets\n"));
    assert!(
        metrics_text
            .lines()
            .any(|line| line.starts_with("1.0\t") && line.ends_with("\t1\t1"))
    );
    assert!(
        metrics_text
            .lines()
            .any(|line| line.starts_with("2.0\t") && line.ends_with("\t0\t0"))
    );
}

#[test]
fn mate_unmapped_aligned_reads_are_unpaired_duplicate_candidates() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let input = tempdir.path().join("input.bam");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    write_mate_unmapped_duplicate_fixture(&input);
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![73, 1097, 77, 77]);
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(
        metrics_text.contains("lib1\t2\t0\t0\t2\t1\t0\t0\t0.5\t\n"),
        "{metrics_text}"
    );
}

#[test]
fn keeps_highest_quality_duplicate_representative() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/scoring/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let flags = read_flags(&output);
    assert_eq!(flags, vec![1024, 0, 0]);
}

#[test]
fn groups_duplicates_by_unclipped_five_prime_position() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/softclip/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let flags = read_flags(&output);
    assert_eq!(flags, vec![0, 1024, 0]);
}

#[test]
fn excludes_secondary_alignments_from_duplicate_testing() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/secondary/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let flags = read_flags(&output);
    assert_eq!(flags, vec![0, 256, 1024, 0]);

    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("Unknown Library\t3\t0\t1\t0\t1\t0\t0\t0.333333\t\n"));
}

#[test]
fn chooses_duplicate_representative_per_pair_not_per_mate() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/pair-score-tie/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let flags = read_flags(&output);
    assert_eq!(flags, vec![99, 1123, 99, 147, 1171, 147]);
}

#[test]
fn tied_pair_scores_break_on_tile_x_y_like_picard() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/pair-score-tie-reverse-r1");
    let input = fixture.join("input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), read_flags(&fixture.join("picard.bam")));
    assert_eq!(
        read_flags(&output),
        vec![
            1187, 163, 1187, 163, 83, 1107, 83, 1107, 1123, 99, 147, 1171, 1187, 163, 83, 1107,
            1187, 163, 1107, 83, 1024, 0
        ]
    );
}

#[test]
fn duplicate_scoring_ignores_bases_below_q15() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let input = tempdir.path().join("input.bam");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    write_q15_scoring_fixture(&input);
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![1123, 1171, 99, 147]);
}

#[test]
fn paired_records_without_an_eligible_mate_are_not_marked_as_singleton_duplicates() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let input = tempdir.path().join("input.bam");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    write_orphaned_pair_fixture(&input);
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 99]);
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(
        metrics_text.contains("lib1\t0\t1\t0\t0\t0\t0\t0\t0\t\n"),
        "{metrics_text}"
    );
}

#[test]
fn creates_bam_index_when_requested() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/basic/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: true,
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert!(output.with_extension("bai").exists());
}

#[test]
fn creates_md5_sidecar_when_requested() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/basic/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: true,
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let md5_path = output.with_extension("bam.md5");
    let md5_text = std::fs::read_to_string(md5_path).expect("MD5 sidecar exists");
    assert_eq!(md5_text.trim().len(), 32);
}

#[test]
fn adds_picard_program_group_header_and_read_tags_by_default() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/basic/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let mut reader = bam::Reader::from_path(&output).expect("BAM opens");
    let header = String::from_utf8_lossy(reader.header().as_bytes());
    assert!(header.contains("@PG\tID:MarkDuplicates"));
    assert!(reader.records().all(|record| matches!(
        record.expect("record decodes").aux(b"PG"),
        Ok(Aux::String("MarkDuplicates"))
    )));
}

#[test]
fn tags_library_duplicates_when_tagging_policy_is_all() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/basic/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("All".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let duplicate_dt_tags = duplicate_dt_tags(&output);
    assert_eq!(duplicate_dt_tags, vec![Some("LB".to_string())]);
}

#[test]
fn tags_duplicate_set_members_when_requested() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/paired/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: true,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 1123, 99, 147, 1171, 147]);
    assert_eq!(
        duplicate_set_member_tags(&output),
        vec![
            ("pair-a".to_string(), Some((2, 0))),
            ("pair-b".to_string(), Some((2, 0))),
            ("pair-c".to_string(), None),
            ("pair-a".to_string(), Some((2, 0))),
            ("pair-b".to_string(), Some((2, 0))),
            ("pair-c".to_string(), None),
        ]
    );
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("lib1\t0\t3\t0\t0\t0\t1\t0\t0.333333\t3\n"));
}

#[test]
fn separates_duplicate_groups_by_barcode_tag() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let scratch = tempdir.path().join("scratch");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/barcode-tag/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: None,
        barcode_tag: Some("RX".to_string()),
        read_one_barcode_tag: None,
        read_two_barcode_tag: None,
        clear_dt: true,
        optical_duplicate_pixel_distance: None,
        compression_level: None,
        reference_sequence: None,
        tmp_dir: Some(scratch.display().to_string()),
        program_record_id: Some("MarkDuplicates".into()),
        program_group_name: None,
        program_group_version: None,
        program_group_command_line: None,
        comments: Vec::new(),
        max_records_in_ram: None,
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![0, 1024, 0, 0]);
    assert!(!scratch.exists());
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(!metrics_text.contains("## HISTOGRAM"));
}

#[test]
fn separates_duplicate_groups_by_read_one_and_read_two_barcode_tags() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let scratch = tempdir.path().join("scratch");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/read-barcode-tags/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: None,
        barcode_tag: None,
        read_one_barcode_tag: Some("BX".to_string()),
        read_two_barcode_tag: Some("BY".to_string()),
        clear_dt: true,
        optical_duplicate_pixel_distance: None,
        compression_level: None,
        reference_sequence: None,
        tmp_dir: Some(scratch.display().to_string()),
        program_record_id: Some("MarkDuplicates".into()),
        program_group_name: None,
        program_group_version: None,
        program_group_command_line: None,
        comments: Vec::new(),
        max_records_in_ram: None,
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 1123, 99, 147, 1171, 147]);
    assert!(!scratch.exists());
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(
        metrics_text
            .lines()
            .any(|line| line.starts_with("1.0\t") && line.ends_with("\t1\t1"))
    );
    assert!(
        metrics_text
            .lines()
            .any(|line| line.starts_with("2.0\t") && line.ends_with("\t0\t0"))
    );
}

#[test]
fn respects_mate_specific_barcode_tags() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let input = tempdir.path().join("input.bam");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let scratch = tempdir.path().join("scratch");
    let mut writer = duplicate_fixture_writer(&input);
    for (qname, barcode) in [
        (b"pair-a".as_slice(), "AAAA"),
        (b"pair-b".as_slice(), "AAAA"),
        (b"pair-c".as_slice(), "CCCC"),
    ] {
        write_mapped_pair_record(
            &mut writer,
            &PairRecordFixture {
                qname,
                flag: 99,
                pos: 10,
                mate_pos: 100,
                insert_size: 90,
                seq: b"AAAAAAAAAA",
                qual: b"FFFFFFFFFF",
                tags: &[(b"BX", barcode)],
            },
        );
    }
    for qname in [
        b"pair-a".as_slice(),
        b"pair-b".as_slice(),
        b"pair-c".as_slice(),
    ] {
        write_mapped_pair_record(
            &mut writer,
            &PairRecordFixture {
                qname,
                flag: 147,
                pos: 100,
                mate_pos: 10,
                insert_size: -90,
                seq: b"TTTTTTTTTT",
                qual: b"FFFFFFFFFF",
                tags: &[(b"BY", "TTTT")],
            },
        );
    }
    drop(writer);

    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: None,
        barcode_tag: None,
        read_one_barcode_tag: Some("BX".to_string()),
        read_two_barcode_tag: Some("BY".to_string()),
        clear_dt: true,
        optical_duplicate_pixel_distance: None,
        compression_level: None,
        reference_sequence: None,
        tmp_dir: Some(scratch.display().to_string()),
        program_record_id: Some("MarkDuplicates".into()),
        program_group_name: None,
        program_group_version: None,
        program_group_command_line: None,
        comments: Vec::new(),
        max_records_in_ram: None,
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 1123, 99, 147, 1171, 147]);
    assert!(!scratch.exists());
}

#[test]
fn tags_optical_duplicate_pairs_and_reports_metrics() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/optical/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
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

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(
        duplicate_dt_tags(&output),
        vec![Some("SQ".to_string()), Some("SQ".to_string())]
    );
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("lib1\t0\t2\t0\t0\t0\t1\t1\t0.5\t\n"));
    assert!(metrics_text.contains("set_size\tall_sets\toptical_sets\tnon_optical_sets\n"));
    assert!(metrics_text.contains("2.0\t1\t1\t0\n"));
}

#[test]
fn bounded_optical_plan_accepts_custom_read_name_regex() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/optical/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("^INST:[^:]+:[^:]+:[^:]+:([0-9]+):([0-9]+):([0-9]+)$".to_string()),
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

    turbo_picard_markdup::run(&config).expect("custom optical regex succeeds");

    assert_eq!(read_flags(&output), vec![99, 1123, 147, 1171]);
    assert_eq!(
        duplicate_dt_tags(&output),
        vec![Some("SQ".to_string()), Some("SQ".to_string())]
    );
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("lib1\t0\t2\t0\t0\t0\t1\t1\t0.5\t\n"));
}

#[test]
fn removes_only_optical_duplicates_when_requested() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/remove-sequencing-duplicates/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: true,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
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

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 1123, 147, 1171]);
    assert_eq!(
        duplicate_dt_tags(&output),
        vec![Some("LB".to_string()), Some("LB".to_string())]
    );
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("lib1\t0\t3\t0\t0\t0\t2\t1\t0.666667\t1\n"));
}

#[test]
fn removes_duplicate_pairs_when_requested() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/paired/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: true,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    let flags = read_flags(&output);
    assert_eq!(flags, vec![99, 99, 147, 147]);
}

#[test]
fn clears_existing_duplicate_type_tags_when_requested() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/clear-dt/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
        barcode_tag: None,
        read_one_barcode_tag: None,
        read_two_barcode_tag: None,
        clear_dt: true,
        optical_duplicate_pixel_distance: Some(2500),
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

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert!(read_has_no_dt_tags(&output));
}

#[test]
fn preserves_existing_duplicate_type_tags_when_clear_dt_is_false() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/clear-dt/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
        barcode_tag: None,
        read_one_barcode_tag: None,
        read_two_barcode_tag: None,
        clear_dt: false,
        optical_duplicate_pixel_distance: Some(2500),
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

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert!(read_has_dt_tags(&output));
}

#[test]
fn marks_duplicate_pairs_across_multiple_bam_inputs() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let fixture_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/multi-input");
    let input1 = fixture_dir.join("input1.bam");
    let input2 = fixture_dir.join("input2.bam");
    let config = MarkDuplicatesConfig {
        input: input1.display().to_string(),
        inputs: vec![input1.display().to_string(), input2.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 1123, 147, 1171]);
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("lib1\t0\t2\t0\t0\t0\t1\t0\t0.5\t1\n"));
}

#[test]
fn uses_bounded_plan_for_globally_ordered_multiple_bam_inputs() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let input1 = tempdir.path().join("lane-1.bam");
    let input2 = tempdir.path().join("lane-2.bam");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let scratch = tempdir.path().join("scratch");

    let mut writer = duplicate_fixture_writer(&input1);
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"lane-1",
            flag: 0x63,
            pos: 10,
            mate_pos: 20,
            insert_size: 14,
            seq: b"ACGT",
            qual: b"FFFF",
            tags: &[],
        },
    );
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"lane-1",
            flag: 0x93,
            pos: 20,
            mate_pos: 10,
            insert_size: -14,
            seq: b"TGCA",
            qual: b"FFFF",
            tags: &[],
        },
    );
    drop(writer);

    let mut writer = duplicate_fixture_writer(&input2);
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"lane-2",
            flag: 0x63,
            pos: 30,
            mate_pos: 40,
            insert_size: 14,
            seq: b"ACGT",
            qual: b"FFFF",
            tags: &[],
        },
    );
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"lane-2",
            flag: 0x93,
            pos: 40,
            mate_pos: 30,
            insert_size: -14,
            seq: b"TGCA",
            qual: b"FFFF",
            tags: &[],
        },
    );
    drop(writer);

    let config = MarkDuplicatesConfig {
        input: input1.display().to_string(),
        inputs: vec![input1.display().to_string(), input2.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
        barcode_tag: None,
        read_one_barcode_tag: None,
        read_two_barcode_tag: None,
        clear_dt: true,
        optical_duplicate_pixel_distance: None,
        compression_level: None,
        reference_sequence: None,
        tmp_dir: Some(scratch.display().to_string()),
        program_record_id: Some("MarkDuplicates".into()),
        program_group_name: None,
        program_group_version: None,
        program_group_command_line: None,
        comments: Vec::new(),
        max_records_in_ram: None,
    };

    turbo_picard_markdup::run(&config).expect("bounded multi-input duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 147, 99, 147]);
    assert!(scratch.is_dir());
    assert!(
        scratch
            .read_dir()
            .expect("scratch directory reads")
            .next()
            .is_none()
    );
}

#[test]
fn keeps_duplicate_positions_separate_by_library() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/multi-library/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 99, 147, 147]);
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("libA\t0\t1\t0\t0\t0\t0\t0\t0\t\n"));
    assert!(metrics_text.contains("libB\t0\t1\t0\t0\t0\t0\t0\t0\t\n"));
}

#[test]
fn copies_single_bam_when_no_duplicates_and_no_rewrite_options_are_requested() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/multi-library/input.bam");
    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: false,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
        barcode_tag: None,
        read_one_barcode_tag: None,
        read_two_barcode_tag: None,
        clear_dt: false,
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(
        std::fs::read(&output).expect("output BAM exists"),
        std::fs::read(&input).expect("input BAM exists")
    );
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("libA\t0\t1\t0\t0\t0\t0\t0\t0\t\n"));
    assert!(metrics_text.contains("libB\t0\t1\t0\t0\t0\t0\t0\t0\t\n"));
}

#[test]
fn preserves_libraries_from_later_bam_inputs() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let fixture_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/markduplicates/multi-input-libraries");
    let input1 = fixture_dir.join("input1.bam");
    let input2 = fixture_dir.join("input2.bam");
    let config = MarkDuplicatesConfig {
        input: input1.display().to_string(),
        inputs: vec![input1.display().to_string(), input2.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: Some("DontTag".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 99, 147, 147]);
    assert!(header_text(&output).contains("@RG\tID:rgB\tLB:libB\tSM:sample1"));
    let metrics_text = std::fs::read_to_string(&metrics).expect("metrics file exists");
    assert!(metrics_text.contains("libA\t0\t1\t0\t0\t0\t0\t0\t0\t\n"));
    assert!(metrics_text.contains("libB\t0\t1\t0\t0\t0\t0\t0\t0\t\n"));
}

#[cfg(test)]
mod fixtures {
    use rust_htslib::bam::header::HeaderRecord;
    use rust_htslib::bam::record::{Aux, Cigar, CigarString};
    use rust_htslib::bam::{self, Read};

    pub fn write_mate_unmapped_duplicate_fixture(path: &std::path::Path) {
        let mut header = bam::Header::new();
        header.push_record(
            HeaderRecord::new(b"SQ")
                .push_tag(b"SN", "chr1")
                .push_tag(b"LN", 1000),
        );
        header.push_record(
            HeaderRecord::new(b"RG")
                .push_tag(b"ID", "rg1")
                .push_tag(b"LB", "lib1")
                .push_tag(b"SM", "sample1"),
        );
        let mut writer =
            bam::Writer::from_path(path, &header, bam::Format::Bam).expect("fixture writer opens");
        let cigar = CigarString(vec![Cigar::Match(4)]);
        for (qname, flag, pos, seq) in [
            (b"frag-a".as_slice(), 0x449, 10_i64, b"ACGT".as_slice()),
            (b"frag-b".as_slice(), 0x49, 10_i64, b"ACGT".as_slice()),
            (b"frag-a".as_slice(), 0x4d, -1_i64, b"TGCA".as_slice()),
            (b"frag-b".as_slice(), 0x4d, -1_i64, b"TGCA".as_slice()),
        ] {
            let mut record = bam::Record::new();
            if flag & 0x4 == 0 {
                record.set(qname, Some(&cigar), seq, b"FFFF");
                record.set_tid(0);
                record.set_pos(pos);
                record.set_mapq(60);
            } else {
                record.set(qname, None, seq, b"FFFF");
                record.set_tid(-1);
                record.set_pos(-1);
                record.set_mapq(0);
            }
            record.set_flags(flag);
            record.set_mtid(-1);
            record.set_mpos(-1);
            record.set_insert_size(0);
            record
                .push_aux(b"RG", Aux::String("rg1"))
                .expect("RG tag can be written");
            writer.write(&record).expect("fixture record writes");
        }
    }

    pub fn write_q15_scoring_fixture(path: &std::path::Path) {
        let mut writer = duplicate_fixture_writer(path);
        for (qname, flag, pos, mate_pos, insert_size, seq, qual) in [
            (
                b"low-q-frag".as_slice(),
                0x63,
                10_i64,
                80_i64,
                74_i64,
                b"ACGTACGT".as_slice(),
                b"\x0e\x0e\x0e\x0e\x0e\x0e\x0e\x0e".as_slice(),
            ),
            (
                b"low-q-frag".as_slice(),
                0x93,
                80_i64,
                10_i64,
                -74_i64,
                b"TGCATGCA".as_slice(),
                b"\x0e\x0e\x0e\x0e\x0e\x0e\x0e\x0e".as_slice(),
            ),
            (
                b"q15-frag".as_slice(),
                0x63,
                10_i64,
                80_i64,
                74_i64,
                b"ACGTACGT".as_slice(),
                b"\x0f\x0f\x0f\x0f\0\0\0\0".as_slice(),
            ),
            (
                b"q15-frag".as_slice(),
                0x93,
                80_i64,
                10_i64,
                -74_i64,
                b"TGCATGCA".as_slice(),
                b"\x0f\x0f\x0f\x0f\0\0\0\0".as_slice(),
            ),
        ] {
            write_mapped_pair_record(
                &mut writer,
                &PairRecordFixture {
                    qname,
                    flag,
                    pos,
                    mate_pos,
                    insert_size,
                    seq,
                    qual,
                    tags: &[],
                },
            );
        }
    }

    pub fn write_orphaned_pair_fixture(path: &std::path::Path) {
        let mut writer = duplicate_fixture_writer(path);
        for qname in [b"orphan-a".as_slice(), b"orphan-b".as_slice()] {
            write_mapped_pair_record(
                &mut writer,
                &PairRecordFixture {
                    qname,
                    flag: 0x63,
                    pos: 10,
                    mate_pos: 80,
                    insert_size: 74,
                    seq: b"ACGT",
                    qual: b"FFFF",
                    tags: &[],
                },
            );
        }
    }

    pub fn duplicate_fixture_writer(path: &std::path::Path) -> bam::Writer {
        let mut header = bam::Header::new();
        header.push_record(
            HeaderRecord::new(b"SQ")
                .push_tag(b"SN", "chr1")
                .push_tag(b"LN", 1000),
        );
        header.push_record(
            HeaderRecord::new(b"RG")
                .push_tag(b"ID", "rg1")
                .push_tag(b"LB", "lib1")
                .push_tag(b"SM", "sample1"),
        );
        bam::Writer::from_path(path, &header, bam::Format::Bam).expect("fixture writer opens")
    }

    #[derive(Default)]
    pub struct PairRecordFixture<'a> {
        pub qname: &'a [u8],
        pub flag: u16,
        pub pos: i64,
        pub mate_pos: i64,
        pub insert_size: i64,
        pub seq: &'a [u8],
        pub qual: &'a [u8],
        pub tags: &'a [(&'a [u8], &'a str)],
    }

    pub fn write_mapped_pair_record(writer: &mut bam::Writer, fixture: &PairRecordFixture<'_>) {
        let cigar = CigarString(vec![Cigar::Match(
            u32::try_from(fixture.seq.len()).expect("sequence length fits in CIGAR"),
        )]);
        let mut record = bam::Record::new();
        record.set(fixture.qname, Some(&cigar), fixture.seq, fixture.qual);
        record.set_tid(0);
        record.set_pos(fixture.pos);
        record.set_mapq(60);
        record.set_flags(fixture.flag);
        record.set_mtid(0);
        record.set_mpos(fixture.mate_pos);
        record.set_insert_size(fixture.insert_size);
        record
            .push_aux(b"RG", Aux::String("rg1"))
            .expect("RG tag can be written");
        for (tag, value) in fixture.tags {
            record
                .push_aux(tag, Aux::String(value))
                .expect("barcode tag can be written");
        }
        writer.write(&record).expect("fixture record writes");
    }

    pub fn read_flags(path: &std::path::Path) -> Vec<u16> {
        let mut reader = bam::Reader::from_path(path).expect("BAM opens");
        reader
            .records()
            .map(|record| record.expect("record decodes").flags())
            .collect()
    }

    pub fn header_text(path: &std::path::Path) -> String {
        let reader = bam::Reader::from_path(path).expect("BAM opens");
        String::from_utf8_lossy(reader.header().as_bytes()).into_owned()
    }

    pub fn read_has_no_dt_tags(path: &std::path::Path) -> bool {
        let mut reader = bam::Reader::from_path(path).expect("BAM opens");
        reader
            .records()
            .all(|record| record.expect("record decodes").aux(b"DT").is_err())
    }

    pub fn read_has_dt_tags(path: &std::path::Path) -> bool {
        let mut reader = bam::Reader::from_path(path).expect("BAM opens");
        reader
            .records()
            .any(|record| record.expect("record decodes").aux(b"DT").is_ok())
    }

    pub fn duplicate_dt_tags(path: &std::path::Path) -> Vec<Option<String>> {
        let mut reader = bam::Reader::from_path(path).expect("BAM opens");
        reader
            .records()
            .filter_map(|record| {
                let record = record.expect("record decodes");
                if record.flags() & 0x400 == 0 {
                    return None;
                }
                let tag = match record.aux(b"DT") {
                    Ok(Aux::String(value)) => Some(value.to_string()),
                    _ => None,
                };
                Some(tag)
            })
            .collect()
    }

    pub fn duplicate_set_member_tags(path: &std::path::Path) -> Vec<(String, Option<(i32, i32)>)> {
        let mut reader = bam::Reader::from_path(path).expect("BAM opens");
        reader
            .records()
            .map(|record| {
                let record = record.expect("record decodes");
                let name = String::from_utf8_lossy(record.qname()).into_owned();
                let ds = match record.aux(b"DS") {
                    Ok(Aux::I32(value)) => Some(value),
                    _ => None,
                };
                let di = match record.aux(b"DI") {
                    Ok(Aux::I32(value)) => Some(value),
                    _ => None,
                };
                (name, ds.zip(di))
            })
            .collect()
    }
}

#[test]
fn qcfail_read_loses_to_passing_read_and_program_record_id_null_and_comments_work() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let input = tempdir.path().join("qcfail.bam");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let mut writer = duplicate_fixture_writer(&input);
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"qcfail_hi",
            flag: 0x200,
            pos: 10,
            mate_pos: -1,
            insert_size: 0,
            seq: b"AAAAAAAAAA",
            qual: b"IIIIIIIIII",
            tags: &[],
        },
    );
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"pass_lo",
            flag: 0,
            pos: 10,
            mate_pos: -1,
            insert_size: 0,
            seq: b"AAAAAAAAAA",
            qual: b"0000000000",
            tags: &[],
        },
    );
    drop(writer);

    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: true,
        tag_duplicate_set_members: false,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
        tagging_policy: None,
        barcode_tag: None,
        read_one_barcode_tag: None,
        read_two_barcode_tag: None,
        clear_dt: true,
        optical_duplicate_pixel_distance: None,
        compression_level: None,
        reference_sequence: None,
        tmp_dir: None,
        program_record_id: None,
        program_group_name: None,
        program_group_version: None,
        program_group_command_line: None,
        comments: vec!["audit-comment".to_string()],
        max_records_in_ram: None,
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![0x200 | 0x400, 0]);
    let header = header_text(&output);
    assert!(!header.contains("@PG\t"));
    assert!(header.contains("@CO\taudit-comment\n"));
}

#[test]
fn same_position_opposite_strand_pairs_are_order_invariant() {
    let tempdir = tempfile::tempdir().expect("tempdir exists");
    let input = tempdir.path().join("samepos.bam");
    let output = tempdir.path().join("output.bam");
    let metrics = tempdir.path().join("metrics.txt");
    let mut writer = duplicate_fixture_writer(&input);
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"pair_a",
            flag: 99,
            pos: 100,
            mate_pos: 91,
            insert_size: 10,
            seq: b"AAAAAAAAAA",
            qual: b"IIIIIIIIII",
            tags: &[],
        },
    );
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"pair_a",
            flag: 147,
            pos: 91,
            mate_pos: 100,
            insert_size: -10,
            seq: b"TTTTTTTTTT",
            qual: b"IIIIIIIIII",
            tags: &[],
        },
    );
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"pair_b",
            flag: 147,
            pos: 91,
            mate_pos: 100,
            insert_size: -10,
            seq: b"TTTTTTTTTT",
            qual: b"GGGGGGGGGG",
            tags: &[],
        },
    );
    write_mapped_pair_record(
        &mut writer,
        &PairRecordFixture {
            qname: b"pair_b",
            flag: 99,
            pos: 100,
            mate_pos: 91,
            insert_size: 10,
            seq: b"AAAAAAAAAA",
            qual: b"GGGGGGGGGG",
            tags: &[],
        },
    );
    drop(writer);

    let config = MarkDuplicatesConfig {
        input: input.display().to_string(),
        inputs: vec![input.display().to_string()],
        output: output.display().to_string(),
        metrics_file: metrics.display().to_string(),
        remove_duplicates: false,
        remove_sequencing_duplicates: false,
        assume_sorted: true,
        assume_sort_order: None,
        validation_stringency: Some("SILENT".to_string()),
        quiet: true,
        create_index: false,
        create_md5_file: false,
        add_pg_tag_to_reads: false,
        tag_duplicate_set_members: true,
        duplicate_scoring_strategy: None,
        read_name_regex: Some("null".to_string()),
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
    };

    turbo_picard_markdup::run(&config).expect("BAM duplicate marking succeeds");

    assert_eq!(read_flags(&output), vec![99, 147, 1171, 1123]);
}
