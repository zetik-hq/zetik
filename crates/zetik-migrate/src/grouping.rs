//! Structure grouping: streams that share a label structure become one template.
//!
//! Two streams share a label structure when they hold the same commands with the same
//! parameters in the same order and differ only by field data: the parameters of `^FD`
//! in ZPL, the quoted content of `TEXT` and `BARCODE` in TSPL. A field whose data differs
//! across the streams of a group becomes a string variable of the template. A field whose
//! data never changed stays static.
//!
//! Nothing is guessed from the data itself: no pattern, no length limit and no counter is
//! inferred, and a field that happens to hold the same data in every stream of the batch
//! is not a variable. The group report says so.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_ir::DocumentId;

use crate::decompiler::{Import, ImportOptions, ImportReport, decompile_observed};
use crate::import::judge;
use crate::language::LegacyLanguage;
use crate::parser::{LegacyStream, SupportLevel};
use crate::tspl::split_field_data;

/// Prefix of the variables found by comparing streams: `field_<rank>`.
const OBSERVED_PREFIX: &str = "field_";

/// One data field of a label structure, as the first stream of the group prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupField {
    /// One-based rank of the field among the data fields of the stream.
    pub index: u32,
    /// Legacy command that carries the data: `^FD`, `TEXT` or `BARCODE`.
    pub command: String,
    /// One-based source line of the command in the first stream of the group.
    pub line: u32,
    /// Byte offset of the command in the first stream of the group.
    pub offset: usize,
    /// `true` when at least two streams of the group hold different data for the field.
    pub varying: bool,
    /// Data of the field in the first stream of the group.
    pub sample: String,
}

/// Streams that share one label structure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureGroup {
    /// Indexes of the streams of the group, in input order.
    pub streams: Vec<usize>,
    /// Data fields of the structure, in source order.
    pub fields: Vec<GroupField>,
}

/// What a data field is in the template of its group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldRole {
    /// The field prints a variable of the template.
    Variable,
    /// The data never changed across the streams of the group: the template prints it as is.
    Static,
    /// The data changes across the streams, but the field is not a variable of the
    /// template because its element could not be imported as a native layer.
    Unbound,
}

/// One data field of a group with its role in the template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldReport {
    /// One-based rank of the field among the data fields of the stream.
    pub index: u32,
    /// Legacy command that carries the data: `^FD`, `TEXT` or `BARCODE`.
    pub command: String,
    /// One-based source line of the command in the first stream of the group.
    pub line: u32,
    /// Byte offset of the command in the first stream of the group.
    pub offset: usize,
    /// Data of the field in the first stream of the group.
    pub sample: String,
    /// Role of the field in the template.
    pub role: FieldRole,
    /// Name of the variable the field prints, when its role is [`FieldRole::Variable`].
    pub variable: Option<String>,
}

/// Import report of one stream of a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamReport {
    /// Index of the stream in the batch.
    pub stream: usize,
    /// `true` when the verdict compares the stream with the template of the group.
    ///
    /// `false` when the stream imports to other layers than the template, for example
    /// because its data holds a character the template stream does not. The verdict then
    /// compares the stream with its own import, and the template does not cover it.
    pub matches_template: bool,
    /// Import report of the stream, with its equivalence verdict.
    ///
    /// The variables carry the data of this stream as their sample.
    pub report: ImportReport,
}

/// Report of one structure group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupReport {
    /// One report per imported stream of the group, in input order.
    pub streams: Vec<StreamReport>,
    /// Data fields of the structure with their role in the template, in source order.
    pub fields: Vec<FieldReport>,
    /// Always `false`: the kind of a variable is not inferred from its data.
    ///
    /// Every variable found by comparing streams is a string variable without a pattern or
    /// a length limit.
    pub variable_kinds_inferred: bool,
    /// Plain-language remarks for the person who reviews the template.
    pub notes: Vec<String>,
}

/// Template and report of one structure group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupImport {
    /// Import of the first stream of the group, with the changing fields as variables.
    pub template: Import,
    /// Fields, per-stream reports and review notes of the group.
    pub report: GroupReport,
}

/// One stream the batch could not import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamFailure {
    /// Index of the stream in the batch.
    pub stream: usize,
    /// Why the import failed.
    pub error: String,
}

/// Result of a batch import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchImport {
    /// One entry per label structure with at least one imported stream, in order of first
    /// appearance.
    pub groups: Vec<GroupImport>,
    /// Streams that could not be imported, in input order.
    pub failures: Vec<StreamFailure>,
}

/// One data-carrying command of a stream.
struct DataField {
    /// Byte offset of the first command of the field that holds the data command.
    start: usize,
    offset: usize,
    line: u32,
    command: String,
    data: String,
}

/// Structure key and data fields of one stream.
struct Scan {
    key: Vec<(String, String)>,
    fields: Vec<DataField>,
}

/// Splits a stream into what defines its structure and the data of its fields.
///
/// Commands without any effect on the printed dots are left out of the structure.
fn scan(stream: &LegacyStream) -> Scan {
    let tspl = stream.language == LegacyLanguage::Tspl;
    let mut key = Vec::new();
    let mut fields = Vec::new();
    // Offset of the first command after the last ZPL field separator.
    let mut field_start: Option<usize> = None;
    for cmd in &stream.commands {
        if cmd.support == SupportLevel::Ignored {
            continue;
        }
        let start = *field_start.get_or_insert(cmd.offset);
        let split = if tspl {
            split_field_data(cmd).map(|(structure, data)| (structure, data, cmd.offset))
        } else if cmd.name == "^FD" {
            Some((String::new(), cmd.params.clone(), start))
        } else {
            None
        };
        if let Some((structure, data, start)) = split {
            key.push((cmd.name.clone(), structure));
            fields.push(DataField {
                start,
                offset: cmd.offset,
                line: cmd.line,
                command: cmd.name.clone(),
                data,
            });
        } else {
            key.push((cmd.name.clone(), cmd.params.clone()));
        }
        if tspl || matches!(cmd.name.as_str(), "^FS" | "^XA" | "^XZ") {
            field_start = None;
        }
    }
    Scan { key, fields }
}

/// Groups parsed streams by label structure and marks the fields whose data changes.
///
/// Groups come in the order their first stream appears in `streams`. A ZPL stream and a
/// TSPL stream never share a group. A command parameter that differs, however small,
/// gives two groups: only field data may differ inside a group.
///
/// # Examples
///
/// ```
/// use zetik_migrate::{group_by_structure, parse_zpl};
///
/// let streams = [
///     parse_zpl(b"^XA^PW400^LL100^FO20,10^A0N,30,30^FDJohn^FS^XZ"),
///     parse_zpl(b"^XA^PW400^LL100^FO20,10^A0N,30,30^FDMary^FS^XZ"),
///     parse_zpl(b"^XA^PW400^LL100^FO20,11^A0N,30,30^FDMary^FS^XZ"),
/// ];
/// let groups = group_by_structure(&streams);
/// assert_eq!(groups.len(), 2);
/// assert_eq!(groups[0].streams, [0, 1]);
/// assert!(groups[0].fields[0].varying);
/// assert!(!groups[1].fields[0].varying);
/// ```
#[must_use]
pub fn group_by_structure(streams: &[LegacyStream]) -> Vec<StructureGroup> {
    let mut by_key: BTreeMap<(bool, Vec<(String, String)>), usize> = BTreeMap::new();
    let mut groups: Vec<StructureGroup> = Vec::new();
    for (index, stream) in streams.iter().enumerate() {
        let Scan { key, fields } = scan(stream);
        let key = (stream.language == LegacyLanguage::Tspl, key);
        if let Some(group) = by_key.get(&key).and_then(|at| groups.get_mut(*at)) {
            group.streams.push(index);
            for (known, field) in group.fields.iter_mut().zip(&fields) {
                known.varying |= known.sample != field.data;
            }
            continue;
        }
        by_key.insert(key, groups.len());
        groups.push(StructureGroup {
            streams: vec![index],
            fields: (1_u32..)
                .zip(fields)
                .map(|(rank, field)| GroupField {
                    index: rank,
                    command: field.command,
                    line: field.line,
                    offset: field.offset,
                    varying: false,
                    sample: field.data,
                })
                .collect(),
        });
    }
    groups
}

/// Imports a batch of streams: one template per label structure, one report per stream.
///
/// The streams are grouped with [`group_by_structure`]. The template of a group is the
/// import of its first stream with every changing field declared as the string variable
/// `field_<rank>`; a field the stream already makes variable (`^FN`, `^SN`, `^SF`) keeps
/// its own variable. `next_id` gives the document identifier of each template and is
/// called once per group, in group order.
///
/// Each stream gets its own [`StreamReport`]. Its verdict compares the reference
/// rendering of the stream with the template rendered with the data of that stream, so it
/// tells whether the one template prints that label.
///
/// A stream that cannot be imported is listed in [`BatchImport::failures`] and does not
/// stop the batch. A group without any imported stream has no entry in
/// [`BatchImport::groups`].
///
/// # Examples
///
/// ```
/// use zetik_ir::DocumentId;
/// use zetik_migrate::{FieldRole, ImportOptions, import_batch, parse_zpl};
///
/// let streams = [
///     parse_zpl(b"^XA^PW400^LL100^FO20,10^A0N,30,30^FDJohn^FS^XZ"),
///     parse_zpl(b"^XA^PW400^LL100^FO20,10^A0N,30,30^FDMary^FS^XZ"),
/// ];
/// let options = ImportOptions::new(DocumentId::from_bytes([0; 16]));
/// let batch = import_batch(&streams, &options, || DocumentId::from_bytes([1; 16]));
/// let group = &batch.groups[0];
/// assert!(group.template.document.variables.contains_key("field_1"));
/// assert_eq!(group.report.fields[0].role, FieldRole::Variable);
/// assert_eq!(group.report.streams.len(), 2);
/// assert!(!group.report.variable_kinds_inferred);
/// ```
pub fn import_batch(
    streams: &[LegacyStream],
    options: &ImportOptions,
    mut next_id: impl FnMut() -> DocumentId,
) -> BatchImport {
    let mut batch = BatchImport {
        groups: Vec::new(),
        failures: Vec::new(),
    };
    for group in group_by_structure(streams) {
        let options = ImportOptions {
            document_id: next_id(),
            ..*options
        };
        let mut template: Option<(Import, Vec<DataField>)> = None;
        let mut reports = Vec::new();
        for &index in &group.streams {
            let Some(stream) = streams.get(index) else {
                continue;
            };
            let fields = scan(stream).fields;
            let known = template.as_ref().map(|(import, _)| import);
            match import_stream(stream, &options, &group, &fields, known) {
                Ok((import, matches_template)) => {
                    reports.push(StreamReport {
                        stream: index,
                        matches_template,
                        report: import.report.clone(),
                    });
                    if template.is_none() {
                        template = Some((import, fields));
                    }
                }
                Err(error) => batch.failures.push(StreamFailure {
                    stream: index,
                    error,
                }),
            }
        }
        if let Some((template, source_fields)) = template {
            let fields = field_reports(&group, &template, &source_fields);
            let notes = notes(&fields, reports.len());
            batch.groups.push(GroupImport {
                template,
                report: GroupReport {
                    streams: reports,
                    fields,
                    variable_kinds_inferred: false,
                    notes,
                },
            });
        }
    }
    batch.failures.sort_by_key(|failure| failure.stream);
    batch
}

/// Imports one stream of a group and judges it against the template when there is one.
///
/// Returns the import and whether its verdict compares the stream with the template.
fn import_stream(
    stream: &LegacyStream,
    options: &ImportOptions,
    group: &StructureGroup,
    fields: &[DataField],
    template: Option<&Import>,
) -> Result<(Import, bool), String> {
    let observed: BTreeMap<usize, u32> = group
        .fields
        .iter()
        .zip(fields)
        .filter(|(known, _)| known.varying)
        .map(|(known, field)| (field.offset, known.index))
        .collect();
    let own = decompile_observed(stream, options, &observed).map_err(|e| e.to_string())?;
    let (mut import, matches_template) = match template {
        Some(template) if same_layers(template, &own) => (
            Import {
                document: template.document.clone(),
                assets: template.assets.clone(),
                report: own.report,
            },
            true,
        ),
        Some(_) => (own, false),
        None => (own, true),
    };
    judge(&mut import, stream, options).map_err(|e| e.to_string())?;
    Ok((import, matches_template))
}

/// `true` when both imports have the same canvas, layers and variables.
///
/// Layer geometry is not compared: a variable barcode is sized by the data of its stream.
fn same_layers(template: &Import, other: &Import) -> bool {
    let shape = |import: &Import| {
        let report = &import.report;
        (
            (report.width_dots, report.height_dots),
            report
                .native_elements
                .iter()
                .map(|native| native.layer_ids.clone())
                .collect::<Vec<_>>(),
            report
                .raster_fallbacks
                .iter()
                .map(|fallback| fallback.layer_id.clone())
                .collect::<Vec<_>>(),
            report
                .variables
                .iter()
                .map(|variable| (variable.name.clone(), variable.layer_ids.clone()))
                .collect::<Vec<_>>(),
        )
    };
    shape(template) == shape(other)
}

/// Gives each data field of the group its role in the template.
///
/// `source_fields` are the data fields of the stream the template was imported from.
fn field_reports(
    group: &StructureGroup,
    template: &Import,
    source_fields: &[DataField],
) -> Vec<FieldReport> {
    let variables = &template.report.variables;
    group
        .fields
        .iter()
        .zip(source_fields)
        .map(|(field, source)| {
            let observed = format!("{OBSERVED_PREFIX}{}", field.index);
            let variable = variables
                .iter()
                .find(|variable| variable.name == observed)
                // A variable the stream declares itself sits in the same ZPL field.
                .or_else(|| {
                    variables.iter().find(|variable| {
                        !variable.name.starts_with(OBSERVED_PREFIX)
                            && (source.start..=source.offset).contains(&variable.offset)
                    })
                })
                .map(|variable| variable.name.clone());
            let role = match (&variable, field.varying) {
                (Some(_), _) => FieldRole::Variable,
                (None, true) => FieldRole::Unbound,
                (None, false) => FieldRole::Static,
            };
            FieldReport {
                index: field.index,
                command: field.command.clone(),
                line: field.line,
                offset: field.offset,
                sample: field.sample.clone(),
                role,
                variable,
            }
        })
        .collect()
}

/// Writes the review notes of a group of `stream_count` imported streams.
fn notes(fields: &[FieldReport], stream_count: usize) -> Vec<String> {
    let ranks = |role: FieldRole| {
        fields
            .iter()
            .filter(|field| field.role == role)
            .map(|field| field.index.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut notes = Vec::new();
    let fixed = ranks(FieldRole::Static);
    if stream_count < 2 {
        notes.push(
            "This group holds one stream, so no variable could be found by comparing streams. \
             Declare by hand the fields that change from label to label."
                .to_owned(),
        );
    } else if !fixed.is_empty() {
        notes.push(format!(
            "Fields {fixed} never changed across the {stream_count} streams of this group and \
             stay static in the template. Review them: a field that changes on labels outside \
             this batch must be declared as a variable by hand."
        ));
    }
    let unbound = ranks(FieldRole::Unbound);
    if !unbound.is_empty() {
        notes.push(format!(
            "Fields {unbound} change across the streams but are not variables of the template: \
             their elements could not be imported as native layers. See the skipped commands."
        ));
    }
    notes.push(
        "Variable kinds are not inferred: every variable found by comparing streams is a \
         string variable without a pattern or a length limit."
            .to_owned(),
    );
    notes
}
