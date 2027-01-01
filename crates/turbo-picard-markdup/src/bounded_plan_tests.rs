use super::*;
use rust_htslib::bam::record::{Cigar, CigarString};
use std::io::{self, BufReader, Cursor};

fn config(dir: &Path) -> MarkDuplicatesConfig {
    let input = dir.join("input.bam").display().to_string();
    MarkDuplicatesConfig {
        input: input.clone(),
        inputs: vec![input],
        output: dir.join("output.bam").display().to_string(),
        metrics_file: dir.join("metrics.txt").display().to_string(),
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
        clear_dt: true,
        optical_duplicate_pixel_distance: None,
        compression_level: Some(1),
        reference_sequence: None,
        tmp_dir: Some(dir.join("scratch").display().to_string()),
        program_record_id: Some("MarkDuplicates".into()),
        program_group_name: None,
        program_group_version: None,
        program_group_command_line: None,
        comments: Vec::new(),
        max_records_in_ram: None,
    }
}

fn header(second_library: &str) -> bam::Header {
    let mut header = bam::Header::new();
    header.push_record(
        HeaderRecord::new(b"HD")
            .push_tag(b"VN", "1.6")
            .push_tag(b"SO", "coordinate"),
    );
    header.push_record(
        HeaderRecord::new(b"SQ")
            .push_tag(b"SN", "chr1")
            .push_tag(b"LN", 10_000_000),
    );
    for (id, library) in [("rg1", "lib1"), ("rg2", second_library)] {
        header.push_record(
            HeaderRecord::new(b"RG")
                .push_tag(b"ID", id)
                .push_tag(b"SM", "sample")
                .push_tag(b"LB", library)
                .push_tag(b"PL", "ILLUMINA"),
        );
    }
    header
}

fn record(
    name: &[u8],
    group: &str,
    flags: u16,
    position: i64,
    mate: i64,
    quality: u8,
) -> bam::Record {
    let mut record = bam::Record::new();
    let cigar = CigarString(vec![Cigar::Match(20)]);
    record.set(name, Some(&cigar), &[b'A'; 20], &[quality; 20]);
    record.set_flags(flags);
    record.set_tid(0);
    record.set_pos(position);
    record.set_mapq(60);
    record.set_mtid(if flags & 1 != 0 { 0 } else { -1 });
    record.set_mpos(mate);
    record.set_insert_size(if flags & 1 == 0 {
        0
    } else if flags & 64 != 0 {
        120
    } else {
        -120
    });
    record.push_aux(b"RG", Aux::String(group)).unwrap();
    record
}

fn write_pair_fixture(
    config: &MarkDuplicatesConfig,
    second_library: &str,
    shared_name: bool,
    padding: usize,
    unmapped: bool,
) {
    let mut writer =
        bam::Writer::from_path(&config.input, &header(second_library), bam::Format::Bam).unwrap();
    writer
        .set_compression_level(bam::CompressionLevel::Level(1))
        .unwrap();
    let first_name = if shared_name {
        b"shared".as_slice()
    } else {
        b"z-winner".as_slice()
    };
    let second_name = if shared_name {
        b"shared".as_slice()
    } else {
        b"a-duplicate".as_slice()
    };
    for (flags, position, mate) in [(99, 100, 200), (147, 200, 100)] {
        writer
            .write(&record(first_name, "rg1", flags, position, mate, 40))
            .unwrap();
        writer
            .write(&record(second_name, "rg2", flags, position, mate, 20))
            .unwrap();
    }
    for index in 0..padding {
        writer
            .write(&record(
                format!("padding-{index:08}").as_bytes(),
                "rg1",
                0,
                1000 + i64::try_from(index).unwrap() * 30,
                -1,
                30,
            ))
            .unwrap();
    }
    if unmapped {
        let mut record = bam::Record::new();
        record.set(b"unplaced", None, &[b'A'; 20], &[30; 20]);
        record.push_aux(b"RG", Aux::String("rg1")).unwrap();
        writer.write(&record).unwrap();
    }
}

fn output_flags(config: &MarkDuplicatesConfig) -> Vec<u16> {
    bam::Reader::from_path(&config.output)
        .unwrap()
        .records()
        .map(|record| record.unwrap().flags())
        .collect()
}

#[test]
fn paired_ends_dominate_fragments_even_when_the_mate_is_absent() {
    let dir = tempdir().unwrap();
    let config = config(dir.path());
    let mut writer =
        bam::Writer::from_path(&config.input, &header("lib1"), bam::Format::Bam).unwrap();
    for (name, flags, position, mate) in [
        ("pair", 99, 100, 200),
        ("fragment-at-pair", 0, 100, -1),
        ("pair", 147, 200, 100),
        ("orphan", 99, 300, 400),
        ("fragment-at-orphan", 0, 300, -1),
    ] {
        writer
            .write(&record(name.as_bytes(), "rg1", flags, position, mate, 30))
            .unwrap();
    }
    drop(writer);
    let summary = try_run_external_plan(&config).unwrap().unwrap();
    assert_eq!(output_flags(&config), [99, 1024, 147, 99, 1024]);
    assert_eq!(summary.unpaired_duplicate_records, 2);
    assert_eq!(summary.duplicate_pair_records, 0);
}

#[test]
fn external_plan_accepts_coordinate_ties_and_unplaced_tail_above_compact_cutoff() {
    let dir = tempdir().unwrap();
    let config = config(dir.path());
    write_pair_fixture(
        &config,
        "lib1",
        false,
        COMPACT_MARKDUP_MAX_RECORDS + 1,
        true,
    );
    let summary = try_run_external_plan(&config)
        .unwrap()
        .expect("ordinary coordinate order must stay on the external path");
    let flags = output_flags(&config);
    assert_eq!(&flags[..4], &[99, 1123, 147, 1171]);
    assert_eq!(flags.last(), Some(&4));
    assert_eq!(flags.len(), COMPACT_MARKDUP_MAX_RECORDS + 6);
    assert_eq!(summary.duplicate_pair_records, 2);
    assert_eq!(summary.unmapped_records, 1);
    assert!(
        fs::read_dir(config.tmp_dir.as_ref().unwrap())
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn repeated_names_across_groups_in_one_library_are_distinct_templates() {
    let dir = tempdir().unwrap();
    let mut config = config(dir.path());
    config.tag_duplicate_set_members = true;
    write_pair_fixture(&config, "lib1", true, 0, false);
    assert!(
        try_run_small_single_bam_compact_plan(&config)
            .unwrap()
            .is_none()
    );
    let summary = run(&config).unwrap();
    assert_eq!(output_flags(&config), [99, 1123, 147, 1171]);
    assert_eq!(summary.read_pairs_examined, 2);
    assert_eq!(summary.duplicate_pair_records, 2);
    for record in bam::Reader::from_path(&config.output).unwrap().records() {
        let record = record.unwrap();
        assert_eq!(record.aux(b"DS").unwrap(), Aux::I32(2));
        assert_eq!(record.aux(b"DI").unwrap(), Aux::I32(0));
    }
}

#[test]
fn repeated_names_across_libraries_are_not_paired_together() {
    let dir = tempdir().unwrap();
    let config = config(dir.path());
    write_pair_fixture(&config, "lib2", true, 0, false);
    assert!(
        try_run_single_bam_no_duplicate_fast_path(&config)
            .unwrap()
            .is_none()
    );
    assert!(
        try_run_small_single_bam_compact_plan(&config)
            .unwrap()
            .is_none()
    );
    let summary = run(&config).unwrap();
    assert_eq!(output_flags(&config), [99, 99, 147, 147]);
    assert_eq!(summary.duplicate_pair_records, 0);
    let text = fs::read_to_string(&config.metrics_file).unwrap();
    assert!(text.lines().any(|line| line.starts_with("lib1\t")));
    assert!(text.lines().any(|line| line.starts_with("lib2\t")));
}

#[test]
fn genuine_coordinate_reversal_does_not_claim_external_eligibility() {
    let dir = tempdir().unwrap();
    let config = config(dir.path());
    {
        let mut writer =
            bam::Writer::from_path(&config.input, &header("lib1"), bam::Format::Bam).unwrap();
        writer
            .write(&record(b"later", "rg1", 0, 200, -1, 30))
            .unwrap();
        writer
            .write(&record(b"earlier", "rg1", 0, 100, -1, 30))
            .unwrap();
    }
    assert!(try_run_external_plan(&config).unwrap().is_none());
    assert!(!Path::new(&config.output).exists());
    assert!(
        fs::read_dir(config.tmp_dir.as_ref().unwrap())
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn no_duplicate_probe_stops_at_its_record_budget() {
    let dir = tempdir().unwrap();
    let config = config(dir.path());
    {
        let mut header = bam::Header::new();
        header.push_record(
            HeaderRecord::new(b"HD")
                .push_tag(b"VN", "1.6")
                .push_tag(b"SO", "coordinate"),
        );
        header.push_record(
            HeaderRecord::new(b"SQ")
                .push_tag(b"SN", "chr1")
                .push_tag(b"LN", 10_000_000),
        );
        header.push_record(
            HeaderRecord::new(b"RG")
                .push_tag(b"ID", "rg1")
                .push_tag(b"LB", "lib1"),
        );
        let mut writer = bam::Writer::from_path(&config.input, &header, bam::Format::Bam).unwrap();
        for index in 0..=COMPACT_MARKDUP_MAX_RECORDS {
            writer
                .write(&record(
                    format!("unique-{index:08}").as_bytes(),
                    "rg1",
                    0,
                    i64::try_from(index).unwrap() * 30,
                    -1,
                    30,
                ))
                .unwrap();
        }
    }
    assert!(
        try_run_single_bam_no_duplicate_fast_path(&config)
            .unwrap()
            .is_none()
    );
    assert!(!Path::new(&config.output).exists());
    assert!(!Path::new(&temp_hts_output_path(&config.output)).exists());
}

#[test]
fn decision_replay_rejects_every_truncated_record_boundary() {
    let decision = ExternalDecision {
        flags: EXTERNAL_DECISION_DUPLICATE,
        duplicate_set_size: None,
        duplicate_set_index: None,
    };
    let mut bytes = 7_u64.to_be_bytes().to_vec();
    bytes.extend(encode_external_decision_payload(&decision));
    assert!(
        read_external_duplicate_decision(&mut Cursor::new(&[]))
            .unwrap()
            .is_none()
    );
    for end in 1..bytes.len() {
        assert!(
            read_external_duplicate_decision(&mut Cursor::new(&bytes[..end])).is_err(),
            "accepted truncation at {end}"
        );
    }
    assert_eq!(
        read_external_duplicate_decision(&mut Cursor::new(&bytes)).unwrap(),
        Some((7, decision))
    );
}

#[test]
fn buffered_decision_replay_batches_underlying_reads() {
    struct Counted {
        inner: Cursor<Vec<u8>>,
        reads: usize,
    }
    impl io::Read for Counted {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.reads += 1;
            self.inner.read(buffer)
        }
    }
    let decision = ExternalDecision {
        flags: EXTERNAL_DECISION_DUPLICATE,
        duplicate_set_size: None,
        duplicate_set_index: None,
    };
    let mut data = Vec::new();
    for ordinal in 0..2000_u64 {
        data.extend_from_slice(&ordinal.to_be_bytes());
        data.extend(encode_external_decision_payload(&decision));
    }
    let mut reader = BufReader::new(Counted {
        inner: Cursor::new(data),
        reads: 0,
    });
    for ordinal in 0..2000 {
        assert_eq!(
            read_external_duplicate_decision(&mut reader).unwrap(),
            Some((ordinal, decision))
        );
    }
    assert!(
        read_external_duplicate_decision(&mut reader)
            .unwrap()
            .is_none()
    );
    assert!(
        reader.get_ref().reads < 10,
        "decision replay should batch thousands of short reads"
    );
}

fn query_header(sort_order: &str, group_order: Option<&str>, second_library: &str) -> bam::Header {
    let mut header = bam::Header::new();
    let mut hd = HeaderRecord::new(b"HD");
    hd.push_tag(b"VN", "1.6").push_tag(b"SO", sort_order);
    if let Some(go) = group_order {
        hd.push_tag(b"GO", go);
    }
    header.push_record(&hd);
    header.push_record(
        HeaderRecord::new(b"SQ")
            .push_tag(b"SN", "chr1")
            .push_tag(b"LN", 10_000_000),
    );
    for (id, library) in [("rg1", "lib1"), ("rg2", second_library)] {
        header.push_record(
            HeaderRecord::new(b"RG")
                .push_tag(b"ID", id)
                .push_tag(b"SM", "sample")
                .push_tag(b"LB", library)
                .push_tag(b"PL", "ILLUMINA"),
        );
    }
    header
}

fn unmapped_record(name: &[u8], group: &str, flags: u16, tid: i32, pos: i64) -> bam::Record {
    let mut rec = bam::Record::new();
    rec.set(name, None, &[b'A'; 20], &[30; 20]);
    rec.set_flags(flags);
    rec.set_tid(tid);
    rec.set_pos(pos);
    rec.set_mtid(tid);
    rec.set_mpos(pos);
    rec.push_aux(b"RG", Aux::String(group)).unwrap();
    rec
}

#[test]
fn header_order_parsing_and_assume_queryname_rewrite_match_picard() {
    let coord = query_header("coordinate", None, "lib1");
    let coord_view = bam::HeaderView::from_bytes(coord.to_bytes().as_slice());
    assert_eq!(
        parse_header_order(&coord_view),
        (Some("coordinate".to_string()), None)
    );

    let rewritten = rewrite_header_to_unknown_query_group(&coord_view);
    let rewritten_view = bam::HeaderView::from_bytes(rewritten.to_bytes().as_slice());
    assert_eq!(
        parse_header_order(&rewritten_view),
        (Some("unknown".to_string()), Some("query".to_string()))
    );

    let qgroup = query_header("unsorted", Some("query"), "lib1");
    let qgroup_view = bam::HeaderView::from_bytes(qgroup.to_bytes().as_slice());
    assert_eq!(
        parse_header_order(&qgroup_view),
        (Some("unsorted".to_string()), Some("query".to_string()))
    );
}

#[test]
fn queryname_bounded_plan_marks_tag_along_records_without_inflating_metrics() {
    let dir = tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.assume_sorted = false;
    cfg.tag_duplicate_set_members = true;
    cfg.tagging_policy = Some("All".to_string());
    cfg.read_name_regex = None;
    cfg.optical_duplicate_pixel_distance = Some(100);

    {
        let mut writer = bam::Writer::from_path(
            &cfg.input,
            &query_header("queryname", None, "lib1"),
            bam::Format::Bam,
        )
        .unwrap();

        // Template A (tile 1101, 100:100): score 80 -> winner, template_first_ordinal = 0
        writer
            .write(&record(b"SIM:1:FC:1:1101:100:100", "rg1", 99, 100, 200, 40))
            .unwrap();
        writer
            .write(&record(
                b"SIM:1:FC:1:1101:100:100",
                "rg1",
                147,
                200,
                100,
                40,
            ))
            .unwrap();
        writer
            .write(&record(
                b"SIM:1:FC:1:1101:100:100",
                "rg1",
                0x0063 | 0x0100,
                500,
                200,
                30,
            ))
            .unwrap();

        // Template B (tile 1101, 120:120): optical duplicate; unmapped mate comes FIRST (ordinal 3)!
        writer
            .write(&unmapped_record(
                b"SIM:1:FC:1:1101:120:120",
                "rg1",
                0x1 | 0x4 | 0x40,
                0,
                100,
            ))
            .unwrap();
        writer
            .write(&record(b"SIM:1:FC:1:1101:120:120", "rg1", 99, 100, 200, 20))
            .unwrap();
        writer
            .write(&record(
                b"SIM:1:FC:1:1101:120:120",
                "rg1",
                147,
                200,
                100,
                20,
            ))
            .unwrap();
        writer
            .write(&record(
                b"SIM:1:FC:1:1101:120:120",
                "rg1",
                0x0093 | 0x0800,
                800,
                100,
                20,
            ))
            .unwrap();

        // Template C (tile 1101, 5000:5000): library duplicate with secondary record
        writer
            .write(&record(
                b"SIM:1:FC:1:1101:5000:5000",
                "rg1",
                99,
                100,
                200,
                15,
            ))
            .unwrap();
        writer
            .write(&record(
                b"SIM:1:FC:1:1101:5000:5000",
                "rg1",
                147,
                200,
                100,
                15,
            ))
            .unwrap();
        writer
            .write(&record(
                b"SIM:1:FC:1:1101:5000:5000",
                "rg1",
                0x0063 | 0x0100,
                900,
                200,
                15,
            ))
            .unwrap();

        // Template D: orphan mapped R1 tainted by pair at (100, -1) plus unmapped R2
        writer
            .write(&record(b"frag-orphan", "rg1", 73, 100, -1, 25))
            .unwrap();
        writer
            .write(&unmapped_record(b"frag-orphan", "rg1", 133, 0, 100))
            .unwrap();
    }

    assert!(
        try_run_small_single_bam_compact_plan(&cfg)
            .unwrap()
            .is_none()
    );
    let summary = run(&cfg).unwrap();
    assert_eq!(summary.read_pairs_examined, 3);
    assert_eq!(summary.paired_records_examined, 6);
    assert_eq!(summary.unpaired_reads_examined, 1);
    assert_eq!(summary.duplicate_pair_records, 4);
    assert_eq!(summary.unpaired_duplicate_records, 1);
    assert_eq!(summary.read_pair_optical_duplicates, 1);
    assert_eq!(summary.secondary_or_supplementary_records, 3);
    assert_eq!(summary.unmapped_records, 2);

    let mut out_reader = bam::Reader::from_path(&cfg.output).unwrap();
    let out_records: Vec<bam::Record> = out_reader.records().map(Result::unwrap).collect();
    assert_eq!(out_records.len(), 12);

    // Template A: not duplicate, primary records have DI=0 DS=3, secondary has no DI/DS
    for idx in [0, 1] {
        assert_eq!(out_records[idx].flags() & DUPLICATE_FLAG, 0);
        assert_eq!(out_records[idx].aux(b"DI").unwrap(), Aux::I32(0));
        assert_eq!(out_records[idx].aux(b"DS").unwrap(), Aux::I32(3));
        assert!(out_records[idx].aux(b"DT").is_err());
    }
    assert_eq!(out_records[2].flags() & DUPLICATE_FLAG, 0);
    assert!(out_records[2].aux(b"DI").is_err());

    // Template B: optical duplicate -> ALL 4 records (unmapped, R1, R2, supp) have 0x400 + DT=SQ;
    // only primary mapped R1 & R2 have DI=0 DS=3
    for idx in [3, 4, 5, 6] {
        assert_ne!(out_records[idx].flags() & DUPLICATE_FLAG, 0);
        assert_eq!(out_records[idx].aux(b"DT").unwrap(), Aux::String("SQ"));
    }
    assert!(out_records[3].aux(b"DI").is_err());
    assert_eq!(out_records[4].aux(b"DI").unwrap(), Aux::I32(0));
    assert_eq!(out_records[5].aux(b"DI").unwrap(), Aux::I32(0));
    assert!(out_records[6].aux(b"DI").is_err());

    // Template C: library duplicate -> ALL 3 records have 0x400 + DT=LB; primary have DI=0 DS=3
    for idx in [7, 8, 9] {
        assert_ne!(out_records[idx].flags() & DUPLICATE_FLAG, 0);
        assert_eq!(out_records[idx].aux(b"DT").unwrap(), Aux::String("LB"));
    }
    assert_eq!(out_records[7].aux(b"DI").unwrap(), Aux::I32(0));
    assert_eq!(out_records[8].aux(b"DI").unwrap(), Aux::I32(0));
    assert!(out_records[9].aux(b"DI").is_err());

    // Template D (orphan + unmapped mate tainted by pair): both get 0x400
    assert_ne!(out_records[10].flags() & DUPLICATE_FLAG, 0);
    assert_ne!(out_records[11].flags() & DUPLICATE_FLAG, 0);

    // Bitset path + REMOVE_SEQUENCING_DUPLICATES + GO:query + ASSUME_SORT_ORDER=queryname
    let mut cfg_rm_seq = cfg.clone();
    cfg_rm_seq.assume_sort_order = Some("queryname".to_string());
    cfg_rm_seq.tag_duplicate_set_members = false;
    cfg_rm_seq.remove_sequencing_duplicates = true;
    cfg_rm_seq.output = dir.path().join("rm_seq.bam").display().to_string();
    cfg_rm_seq.metrics_file = dir.path().join("rm_seq.metrics").display().to_string();
    run(&cfg_rm_seq).unwrap();

    let mut rm_reader = bam::Reader::from_path(&cfg_rm_seq.output).unwrap();
    assert_eq!(
        parse_header_order(rm_reader.header()),
        (Some("unknown".to_string()), Some("query".to_string()))
    );
    let kept_names: Vec<String> = rm_reader
        .records()
        .map(|r| String::from_utf8_lossy(r.unwrap().qname()).into_owned())
        .collect();
    assert_eq!(kept_names.len(), 8);
    assert!(!kept_names.iter().any(|n| n == "SIM:1:FC:1:1101:120:120"));

    // Explicit GO:query header without ASSUME_SORT_ORDER
    let mut cfg_go = config(dir.path());
    cfg_go.assume_sorted = false;
    cfg_go.input = dir.path().join("go_query.bam").display().to_string();
    cfg_go.inputs = vec![cfg_go.input.clone()];
    cfg_go.output = dir.path().join("go_out.bam").display().to_string();
    cfg_go.metrics_file = dir.path().join("go.metrics").display().to_string();
    cfg_go.remove_duplicates = true;
    {
        let mut writer = bam::Writer::from_path(
            &cfg_go.input,
            &query_header("unsorted", Some("query"), "lib2"),
            bam::Format::Bam,
        )
        .unwrap();
        for &(name, q) in &[("win", 40_u8), ("dup", 15_u8)] {
            writer
                .write(&record(name.as_bytes(), "rg1", 99, 100, 200, q))
                .unwrap();
            writer
                .write(&record(name.as_bytes(), "rg1", 147, 200, 100, q))
                .unwrap();
            writer
                .write(&record(
                    name.as_bytes(),
                    "rg1",
                    0x0063 | 0x0100,
                    400,
                    200,
                    q,
                ))
                .unwrap();
        }
    }
    let go_summary = run(&cfg_go).unwrap();
    assert_eq!(go_summary.read_pairs_examined, 2);
    assert_eq!(go_summary.duplicate_pair_records, 2);
    let go_kept: Vec<Vec<u8>> = bam::Reader::from_path(&cfg_go.output)
        .unwrap()
        .records()
        .map(|r| r.unwrap().qname().to_vec())
        .collect();
    assert_eq!(
        go_kept,
        vec![b"win".to_vec(), b"win".to_vec(), b"win".to_vec()]
    );
}

#[test]
fn query_grouped_separates_identical_qnames_by_read_group() {
    let dir = tempdir().unwrap();

    // Case 1: contiguous by RG (`rg1` pair then `rg2` pair) with same QNAME in one library,
    // exercising DecisionStore::External (tag_duplicate_set_members = true).
    let mut cfg = config(dir.path());
    cfg.assume_sorted = false;
    cfg.input = dir
        .path()
        .join("same_qname_contiguous.bam")
        .display()
        .to_string();
    cfg.inputs = vec![cfg.input.clone()];
    cfg.output = dir
        .path()
        .join("same_qname_contiguous.out.bam")
        .display()
        .to_string();
    cfg.metrics_file = dir
        .path()
        .join("same_qname_contiguous.metrics")
        .display()
        .to_string();
    cfg.tag_duplicate_set_members = true;
    cfg.tagging_policy = Some("All".to_string());
    {
        let mut writer = bam::Writer::from_path(
            &cfg.input,
            &query_header("queryname", None, "lib1"),
            bam::Format::Bam,
        )
        .unwrap();
        // Template 1 (rg1): higher quality (40) -> representative, ordinal 0
        writer
            .write(&record(b"shared", "rg1", 99, 100, 200, 40))
            .unwrap();
        writer
            .write(&record(b"shared", "rg1", 147, 200, 100, 40))
            .unwrap();
        // Template 2 (rg2): lower quality (15) -> duplicate, ordinal 2
        writer
            .write(&record(b"shared", "rg2", 99, 100, 200, 15))
            .unwrap();
        writer
            .write(&record(b"shared", "rg2", 147, 200, 100, 15))
            .unwrap();
    }
    let summary = run(&cfg).unwrap();
    assert_eq!(summary.read_pairs_examined, 2);
    assert_eq!(summary.duplicate_pair_records, 2);
    let out_records: Vec<bam::Record> = bam::Reader::from_path(&cfg.output)
        .unwrap()
        .records()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        out_records
            .iter()
            .map(bam::Record::flags)
            .collect::<Vec<_>>(),
        vec![99, 147, 0x0063 | DUPLICATE_FLAG, 0x0093 | DUPLICATE_FLAG]
    );
    for (idx, rec) in out_records.iter().enumerate() {
        assert_eq!(rec.aux(b"DS").unwrap(), Aux::I32(2));
        assert_eq!(rec.aux(b"DI").unwrap(), Aux::I32(0));
        if idx < 2 {
            assert!(rec.aux(b"DT").is_err());
        } else {
            assert_eq!(rec.aux(b"DT").unwrap(), Aux::String("LB"));
        }
    }

    // Case 2: interleaved across RGs with unmapped and secondary tag-along records first,
    // exercising DecisionStore::Bitset (tag_duplicate_set_members = false).
    let mut cfg_interleaved = config(dir.path());
    cfg_interleaved.assume_sorted = false;
    cfg_interleaved.input = dir
        .path()
        .join("same_qname_interleaved.bam")
        .display()
        .to_string();
    cfg_interleaved.inputs = vec![cfg_interleaved.input.clone()];
    cfg_interleaved.output = dir
        .path()
        .join("same_qname_interleaved.out.bam")
        .display()
        .to_string();
    cfg_interleaved.metrics_file = dir
        .path()
        .join("same_qname_interleaved.metrics")
        .display()
        .to_string();
    cfg_interleaved.tag_duplicate_set_members = false;
    {
        let mut writer = bam::Writer::from_path(
            &cfg_interleaved.input,
            &query_header("unsorted", Some("query"), "lib1"),
            bam::Format::Bam,
        )
        .unwrap();
        // Record 0: rg1 unmapped R1 (first ordinal for rg1 = 0)
        writer
            .write(&unmapped_record(b"shared", "rg1", 0x1 | 0x4 | 0x40, 0, 100))
            .unwrap();
        // Record 1: rg2 secondary (first ordinal for rg2 = 1)
        writer
            .write(&record(b"shared", "rg2", 0x0063 | 0x100, 500, 200, 30))
            .unwrap();
        // Record 2: rg1 primary R1 (score 15 -> duplicate)
        writer
            .write(&record(b"shared", "rg1", 99, 100, 200, 15))
            .unwrap();
        // Record 3: rg2 primary R1 (score 40 -> representative)
        writer
            .write(&record(b"shared", "rg2", 99, 100, 200, 40))
            .unwrap();
        // Record 4: rg1 primary R2
        writer
            .write(&record(b"shared", "rg1", 147, 200, 100, 15))
            .unwrap();
        // Record 5: rg2 primary R2
        writer
            .write(&record(b"shared", "rg2", 147, 200, 100, 40))
            .unwrap();
    }
    let summary_interleaved = run(&cfg_interleaved).unwrap();
    assert_eq!(summary_interleaved.read_pairs_examined, 2);
    assert_eq!(summary_interleaved.duplicate_pair_records, 2);
    assert_eq!(
        output_flags(&cfg_interleaved),
        vec![
            (0x1 | 0x4 | 0x40) | DUPLICATE_FLAG,
            0x0063 | 0x100,
            0x0063 | DUPLICATE_FLAG,
            99,
            0x0093 | DUPLICATE_FLAG,
            147,
        ]
    );

    // Case 3: same QNAME across RGs in different libraries (lib1, lib2) produces 0 duplicates.
    let mut cfg_libs = config(dir.path());
    cfg_libs.assume_sorted = false;
    cfg_libs.input = dir.path().join("same_qname_libs.bam").display().to_string();
    cfg_libs.inputs = vec![cfg_libs.input.clone()];
    cfg_libs.output = dir
        .path()
        .join("same_qname_libs.out.bam")
        .display()
        .to_string();
    cfg_libs.metrics_file = dir
        .path()
        .join("same_qname_libs.metrics")
        .display()
        .to_string();
    {
        let mut writer = bam::Writer::from_path(
            &cfg_libs.input,
            &query_header("queryname", None, "lib2"),
            bam::Format::Bam,
        )
        .unwrap();
        writer
            .write(&record(b"shared", "rg1", 99, 100, 200, 40))
            .unwrap();
        writer
            .write(&record(b"shared", "rg2", 99, 100, 200, 15))
            .unwrap();
        writer
            .write(&record(b"shared", "rg1", 147, 200, 100, 40))
            .unwrap();
        writer
            .write(&record(b"shared", "rg2", 147, 200, 100, 15))
            .unwrap();
    }
    let summary_libs = run(&cfg_libs).unwrap();
    assert_eq!(summary_libs.read_pairs_examined, 2);
    assert_eq!(summary_libs.duplicate_pair_records, 0);
    assert_eq!(output_flags(&cfg_libs), vec![99, 99, 147, 147]);
}
