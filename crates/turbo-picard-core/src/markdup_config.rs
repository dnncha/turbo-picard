use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

#[expect(
    clippy::struct_excessive_bools,
    reason = "public config mirrors Picard's flat boolean options and is read field by field by the CLI and markdup crates"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkDuplicatesConfig {
    pub input: String,
    pub inputs: Vec<String>,
    pub output: String,
    pub metrics_file: String,
    pub remove_duplicates: bool,
    pub remove_sequencing_duplicates: bool,
    pub assume_sorted: bool,
    pub assume_sort_order: Option<String>,
    pub validation_stringency: Option<String>,
    pub quiet: bool,
    pub create_index: bool,
    pub create_md5_file: bool,
    pub add_pg_tag_to_reads: bool,
    pub tag_duplicate_set_members: bool,
    pub duplicate_scoring_strategy: Option<String>,
    pub read_name_regex: Option<String>,
    pub tagging_policy: Option<String>,
    pub barcode_tag: Option<String>,
    pub read_one_barcode_tag: Option<String>,
    pub read_two_barcode_tag: Option<String>,
    pub clear_dt: bool,
    pub optical_duplicate_pixel_distance: Option<u32>,
    pub compression_level: Option<u32>,
    pub reference_sequence: Option<String>,
    pub tmp_dir: Option<String>,
    pub program_record_id: Option<String>,
    pub program_group_name: Option<String>,
    pub program_group_version: Option<String>,
    pub program_group_command_line: Option<String>,
    pub comments: Vec<String>,
    pub max_records_in_ram: Option<u32>,
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum MarkDuplicatesConfigError {
    #[error("missing required MarkDuplicates argument: {0}")]
    MissingRequired(&'static str),
    #[error("duplicate scalar MarkDuplicates argument: {0}")]
    DuplicateScalar(String),
    #[error("invalid boolean for MarkDuplicates argument {key}: {value}")]
    InvalidBoolean { key: String, value: String },
    #[error("unsupported MarkDuplicates argument: {0}")]
    UnsupportedOption(String),
}

impl MarkDuplicatesConfig {
    pub fn try_from_args(
        args: &BTreeMap<String, Vec<String>>,
    ) -> Result<Self, MarkDuplicatesConfigError> {
        reject_unsupported(args)?;
        validate_passthrough_options(args)?;
        let inputs = required_values(args, "INPUT")?;

        Ok(Self {
            input: inputs[0].clone(),
            inputs,
            output: required_scalar(args, "OUTPUT")?,
            metrics_file: required_scalar(args, "METRICS_FILE")?,
            remove_duplicates: optional_bool(args, "REMOVE_DUPLICATES")?.unwrap_or(false),
            remove_sequencing_duplicates: optional_bool(args, "REMOVE_SEQUENCING_DUPLICATES")?
                .unwrap_or(false),
            assume_sorted: optional_bool(args, "ASSUME_SORTED")?.unwrap_or(false),
            assume_sort_order: optional_assume_sort_order(args)?,
            validation_stringency: optional_scalar(args, "VALIDATION_STRINGENCY")?,
            quiet: optional_bool(args, "QUIET")?.unwrap_or(false),
            create_index: optional_bool(args, "CREATE_INDEX")?.unwrap_or(false),
            create_md5_file: optional_bool(args, "CREATE_MD5_FILE")?.unwrap_or(false),
            add_pg_tag_to_reads: optional_bool(args, "ADD_PG_TAG_TO_READS")?.unwrap_or(true),
            tag_duplicate_set_members: optional_bool(args, "TAG_DUPLICATE_SET_MEMBERS")?
                .unwrap_or(false),
            duplicate_scoring_strategy: optional_duplicate_scoring_strategy(args)?,
            read_name_regex: optional_read_name_regex(args)?,
            tagging_policy: optional_tagging_policy(args)?,
            barcode_tag: optional_tag_name(args, "BARCODE_TAG")?,
            read_one_barcode_tag: optional_tag_name(args, "READ_ONE_BARCODE_TAG")?,
            read_two_barcode_tag: optional_tag_name(args, "READ_TWO_BARCODE_TAG")?,
            clear_dt: optional_bool(args, "CLEAR_DT")?.unwrap_or(true),
            optical_duplicate_pixel_distance: optional_u32(
                args,
                "OPTICAL_DUPLICATE_PIXEL_DISTANCE",
            )?,
            compression_level: optional_compression_level(args)?,
            reference_sequence: optional_scalar(args, "REFERENCE_SEQUENCE")?,
            tmp_dir: args
                .get("TMP_DIR")
                .and_then(|values| values.last().cloned()),
            program_record_id: match optional_scalar(args, "PROGRAM_RECORD_ID")? {
                Some(value) if value.eq_ignore_ascii_case("null") => None,
                Some(value) => Some(value),
                None => Some("MarkDuplicates".to_string()),
            },
            program_group_name: optional_scalar(args, "PROGRAM_GROUP_NAME")?,
            program_group_version: optional_scalar(args, "PROGRAM_GROUP_VERSION")?,
            program_group_command_line: optional_scalar(args, "PROGRAM_GROUP_COMMAND_LINE")?,
            comments: args.get("COMMENT").cloned().unwrap_or_default(),
            max_records_in_ram: optional_u32(args, "MAX_RECORDS_IN_RAM")?,
        })
    }
}

fn reject_unsupported(
    args: &BTreeMap<String, Vec<String>>,
) -> Result<(), MarkDuplicatesConfigError> {
    let supported = BTreeSet::from([
        "INPUT",
        "OUTPUT",
        "METRICS_FILE",
        "REMOVE_DUPLICATES",
        "REMOVE_SEQUENCING_DUPLICATES",
        "ASSUME_SORTED",
        "ASSUME_SORT_ORDER",
        "VALIDATION_STRINGENCY",
        "QUIET",
        "CREATE_INDEX",
        "CREATE_MD5_FILE",
        "DUPLICATE_SCORING_STRATEGY",
        "READ_NAME_REGEX",
        "TAGGING_POLICY",
        "TAG_DUPLICATE_SET_MEMBERS",
        "BARCODE_TAG",
        "READ_ONE_BARCODE_TAG",
        "READ_TWO_BARCODE_TAG",
        "CLEAR_DT",
        "OPTICAL_DUPLICATE_PIXEL_DISTANCE",
        "MAX_RECORDS_IN_RAM",
        "MAX_FILE_HANDLES_FOR_READ_ENDS_MAP",
        "MAX_SEQUENCES_FOR_DISK_READ_ENDS_MAP",
        "SORTING_COLLECTION_SIZE_RATIO",
        "COMPRESSION_LEVEL",
        "TMP_DIR",
        "VERBOSITY",
        "ADD_PG_TAG_TO_READS",
        "USE_JDK_INFLATER",
        "USE_JDK_DEFLATER",
        "PROGRAM_RECORD_ID",
        "PROGRAM_GROUP_NAME",
        "PROGRAM_GROUP_VERSION",
        "PROGRAM_GROUP_COMMAND_LINE",
        "REFERENCE_SEQUENCE",
        "COMMENT",
    ]);

    for key in args.keys() {
        if !supported.contains(key.as_str()) {
            return Err(MarkDuplicatesConfigError::UnsupportedOption(key.clone()));
        }
    }

    Ok(())
}

fn validate_passthrough_options(
    args: &BTreeMap<String, Vec<String>>,
) -> Result<(), MarkDuplicatesConfigError> {
    optional_bool(args, "USE_JDK_INFLATER")?;
    optional_bool(args, "USE_JDK_DEFLATER")?;
    optional_u32(args, "MAX_RECORDS_IN_RAM")?;
    optional_u32(args, "MAX_FILE_HANDLES_FOR_READ_ENDS_MAP")?;
    optional_u32(args, "MAX_SEQUENCES_FOR_DISK_READ_ENDS_MAP")?;
    optional_f64(args, "SORTING_COLLECTION_SIZE_RATIO")?;
    optional_scalar(args, "VERBOSITY")?;
    optional_scalar(args, "PROGRAM_RECORD_ID")?;
    optional_scalar(args, "PROGRAM_GROUP_NAME")?;
    optional_scalar(args, "PROGRAM_GROUP_VERSION")?;
    optional_scalar(args, "PROGRAM_GROUP_COMMAND_LINE")?;
    optional_scalar(args, "REFERENCE_SEQUENCE")?;
    let _ = args.get("TMP_DIR");
    let _ = args.get("COMMENT");
    Ok(())
}

fn required_scalar(
    args: &BTreeMap<String, Vec<String>>,
    key: &'static str,
) -> Result<String, MarkDuplicatesConfigError> {
    let values = args
        .get(key)
        .ok_or(MarkDuplicatesConfigError::MissingRequired(key))?;

    scalar_value(values, key)
}

fn required_values(
    args: &BTreeMap<String, Vec<String>>,
    key: &'static str,
) -> Result<Vec<String>, MarkDuplicatesConfigError> {
    args.get(key)
        .filter(|values| !values.is_empty())
        .cloned()
        .ok_or(MarkDuplicatesConfigError::MissingRequired(key))
}

fn optional_bool(
    args: &BTreeMap<String, Vec<String>>,
    key: &str,
) -> Result<Option<bool>, MarkDuplicatesConfigError> {
    let Some(values) = args.get(key) else {
        return Ok(None);
    };
    let value = scalar_value(values, key)?;

    match value.to_ascii_lowercase().as_str() {
        "true" => Ok(Some(true)),
        "false" => Ok(Some(false)),
        _ => Err(MarkDuplicatesConfigError::InvalidBoolean {
            key: key.to_string(),
            value,
        }),
    }
}

fn optional_scalar(
    args: &BTreeMap<String, Vec<String>>,
    key: &str,
) -> Result<Option<String>, MarkDuplicatesConfigError> {
    let Some(values) = args.get(key) else {
        return Ok(None);
    };

    scalar_value(values, key).map(Some)
}

fn optional_duplicate_scoring_strategy(
    args: &BTreeMap<String, Vec<String>>,
) -> Result<Option<String>, MarkDuplicatesConfigError> {
    let Some(strategy) = optional_scalar(args, "DUPLICATE_SCORING_STRATEGY")? else {
        return Ok(None);
    };

    if strategy == "SUM_OF_BASE_QUALITIES" {
        Ok(Some(strategy))
    } else {
        Err(MarkDuplicatesConfigError::UnsupportedOption(format!(
            "DUPLICATE_SCORING_STRATEGY={strategy}"
        )))
    }
}

fn optional_assume_sort_order(
    args: &BTreeMap<String, Vec<String>>,
) -> Result<Option<String>, MarkDuplicatesConfigError> {
    let Some(value) = optional_scalar(args, "ASSUME_SORT_ORDER")? else {
        return Ok(None);
    };

    if matches!(value.as_str(), "coordinate" | "queryname") {
        Ok(Some(value))
    } else {
        Err(MarkDuplicatesConfigError::UnsupportedOption(format!(
            "ASSUME_SORT_ORDER={value}"
        )))
    }
}

fn optional_read_name_regex(
    args: &BTreeMap<String, Vec<String>>,
) -> Result<Option<String>, MarkDuplicatesConfigError> {
    let Some(value) = optional_scalar(args, "READ_NAME_REGEX")? else {
        return Ok(None);
    };

    if value == "null" {
        Ok(Some(value))
    } else if value.is_empty() {
        Err(MarkDuplicatesConfigError::UnsupportedOption(format!(
            "READ_NAME_REGEX={value}"
        )))
    } else {
        let regex_is_valid = regex::Regex::new(&value).is_ok_and(|regex| regex.captures_len() == 4);
        if regex_is_valid {
            Ok(Some(value))
        } else {
            Err(MarkDuplicatesConfigError::UnsupportedOption(format!(
                "READ_NAME_REGEX={value}"
            )))
        }
    }
}

fn optional_tagging_policy(
    args: &BTreeMap<String, Vec<String>>,
) -> Result<Option<String>, MarkDuplicatesConfigError> {
    let Some(value) = optional_scalar(args, "TAGGING_POLICY")? else {
        return Ok(None);
    };

    if matches!(value.as_str(), "All" | "OpticalOnly" | "DontTag") {
        Ok(Some(value))
    } else {
        Err(MarkDuplicatesConfigError::UnsupportedOption(format!(
            "TAGGING_POLICY={value}"
        )))
    }
}

fn optional_tag_name(
    args: &BTreeMap<String, Vec<String>>,
    key: &str,
) -> Result<Option<String>, MarkDuplicatesConfigError> {
    let Some(value) = optional_scalar(args, key)? else {
        return Ok(None);
    };

    if value.len() == 2 && value.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        Ok(Some(value))
    } else {
        Err(MarkDuplicatesConfigError::UnsupportedOption(format!(
            "{key}={value}"
        )))
    }
}

fn optional_u32(
    args: &BTreeMap<String, Vec<String>>,
    key: &str,
) -> Result<Option<u32>, MarkDuplicatesConfigError> {
    let Some(value) = optional_scalar(args, key)? else {
        return Ok(None);
    };

    value
        .parse::<u32>()
        .map(Some)
        .map_err(|_| MarkDuplicatesConfigError::UnsupportedOption(format!("{key}={value}")))
}

fn optional_compression_level(
    args: &BTreeMap<String, Vec<String>>,
) -> Result<Option<u32>, MarkDuplicatesConfigError> {
    let Some(value) = optional_u32(args, "COMPRESSION_LEVEL")? else {
        return Ok(None);
    };

    if value <= 9 {
        Ok(Some(value))
    } else {
        Err(MarkDuplicatesConfigError::UnsupportedOption(format!(
            "COMPRESSION_LEVEL={value}"
        )))
    }
}

fn optional_f64(
    args: &BTreeMap<String, Vec<String>>,
    key: &str,
) -> Result<Option<f64>, MarkDuplicatesConfigError> {
    let Some(value) = optional_scalar(args, key)? else {
        return Ok(None);
    };

    value
        .parse::<f64>()
        .map(Some)
        .map_err(|_| MarkDuplicatesConfigError::UnsupportedOption(format!("{key}={value}")))
}

fn scalar_value(values: &[String], key: &str) -> Result<String, MarkDuplicatesConfigError> {
    if values.len() != 1 {
        return Err(MarkDuplicatesConfigError::DuplicateScalar(key.to_string()));
    }

    Ok(values[0].clone())
}
