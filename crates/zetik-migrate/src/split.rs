//! Splits a parsed stream that prints several labels into one stream per printed label.
//!
//! The import resolves one label: a ZPL II stream up to its first `^XZ`, a TSPL stream up
//! to its first `PRINT`. A print job often holds many labels, so a captured stream is cut
//! at each of these commands. A printer keeps part of its state between labels; the
//! commands that set this state are repeated ahead of each later label, so every label
//! stream can be imported alone.

// Rust guideline compliant 2026-12-09

use crate::language::LegacyLanguage;
use crate::parser::{LegacyCommand, LegacyStream, SupportLevel};

/// ZPL II command that ends a label format and prints it.
const ZPL_FORMAT_END: &str = "^XZ";
/// ZPL II commands whose effect lasts beyond the label format that holds them.
const ZPL_STATE_COMMANDS: [&str; 8] = ["^PW", "^LL", "^LH", "^CF", "^BY", "~DG", "^PO", "^LR"];
/// TSPL command that prints the image buffer.
const TSPL_PRINT: &str = "PRINT";
/// TSPL command that clears the image buffer.
const TSPL_CLEAR: &str = "CLS";
/// TSPL command that sets the label size; with one length it keeps the stored height.
const TSPL_SIZE: &str = "SIZE";
/// TSPL commands that set printer state and draw nothing.
const TSPL_STATE_COMMANDS: [&str; 3] = [TSPL_SIZE, "REFERENCE", "DIRECTION"];

/// Iterator over the labels a legacy stream prints, created by [`split_labels`].
#[derive(Debug, Clone)]
pub struct LabelStreams<'a> {
    stream: &'a LegacyStream,
    /// Index of the first command not yet part of a returned label.
    next: usize,
    /// State commands of the labels already returned, in source order.
    state: Vec<LegacyCommand>,
    /// TSPL commands since the last `CLS` of the labels already returned.
    buffer: Vec<LegacyCommand>,
    returned_any: bool,
}

/// Splits a parsed stream into one stream per label it prints.
///
/// A ZPL II stream prints a label at each `^XZ`; a TSPL stream prints one at each
/// `PRINT`. Each returned stream ends with that command and imports alone: it starts with
/// the earlier commands whose effect the printer keeps. For ZPL II these are `^PW`, `^LL`,
/// `^LH`, `^CF`, `^BY` and `~DG`. For TSPL these are `SIZE`, `REFERENCE` and `DIRECTION`,
/// and every command since the last `CLS`, because `PRINT` does not clear the image
/// buffer. Commands keep the byte offset and line of the source stream.
///
/// Commands left after the last label form a final stream when they hold more than
/// ignored commands and printer state, so a stream cut in the middle of a label is not
/// lost. A stream without `^XZ` or `PRINT` is returned whole.
///
/// # Examples
///
/// ```
/// use zetik_migrate::{parse_zpl, split_labels};
///
/// let stream = parse_zpl(b"^XA^PW400^FO5,4^GB10,6,3^FS^XZ^XA^FO9,4^GB10,6,3^FS^XZ");
/// let labels: Vec<_> = split_labels(&stream).collect();
/// assert_eq!(labels.len(), 2);
/// // The print width set by the first format still applies to the second one.
/// assert_eq!(labels[1].commands[0].name, "^PW");
/// ```
#[must_use]
pub fn split_labels(stream: &LegacyStream) -> LabelStreams<'_> {
    LabelStreams {
        stream,
        next: 0,
        state: Vec::new(),
        buffer: Vec::new(),
        returned_any: false,
    }
}

impl LabelStreams<'_> {
    fn terminator(&self) -> &'static str {
        match self.stream.language {
            LegacyLanguage::Zpl => ZPL_FORMAT_END,
            LegacyLanguage::Tspl => TSPL_PRINT,
        }
    }

    /// True when commands without a print command are still worth a label of their own.
    fn is_unfinished_label(&self, segment: &[LegacyCommand]) -> bool {
        if !self.returned_any {
            return true;
        }
        let language = self.stream.language;
        segment.iter().any(|cmd| {
            cmd.support != SupportLevel::Ignored
                && !is_state(language, cmd)
                && !(language == LegacyLanguage::Tspl && cmd.name == TSPL_CLEAR)
        })
    }

    /// Builds the stream of the label that `segment` prints.
    fn label(&self, segment: &[LegacyCommand]) -> LegacyStream {
        let language = self.stream.language;
        let clears =
            language == LegacyLanguage::Tspl && segment.iter().any(|cmd| cmd.name == TSPL_CLEAR);
        let mut commands = self.state.clone();
        if clears {
            // The buffer is cleared before the label prints: only its state matters.
            for cmd in self.buffer.iter().filter(|cmd| is_state(language, cmd)) {
                carry(&mut commands, cmd);
            }
        } else {
            commands.extend(self.buffer.iter().cloned());
        }
        commands.extend(segment.iter().cloned());
        LegacyStream {
            language: self.stream.language,
            commands,
        }
    }

    /// Records the state that the label printed by `segment` leaves in the printer.
    fn remember(&mut self, segment: &[LegacyCommand]) {
        let language = self.stream.language;
        if language == LegacyLanguage::Zpl {
            for cmd in segment.iter().filter(|cmd| is_state(language, cmd)) {
                carry(&mut self.state, cmd);
            }
            return;
        }
        let kept =
            |cmd: &&LegacyCommand| cmd.name != TSPL_PRINT && cmd.support != SupportLevel::Ignored;
        match segment.iter().rposition(|cmd| cmd.name == TSPL_CLEAR) {
            Some(clear) => {
                let before_clear = self
                    .buffer
                    .iter()
                    .chain(&segment[..clear])
                    .filter(|cmd| is_state(language, cmd));
                for cmd in before_clear {
                    carry(&mut self.state, cmd);
                }
                self.buffer = segment[clear..].iter().filter(kept).cloned().collect();
            }
            None => self.buffer.extend(segment.iter().filter(kept).cloned()),
        }
    }
}

impl Iterator for LabelStreams<'_> {
    type Item = LegacyStream;

    fn next(&mut self) -> Option<LegacyStream> {
        let rest = &self.stream.commands[self.next..];
        if rest.is_empty() {
            return None;
        }
        let terminator = self.terminator();
        let end = rest.iter().position(|cmd| cmd.name == terminator);
        let segment = match end {
            Some(end) => &rest[..=end],
            None => rest,
        };
        self.next += segment.len();
        if end.is_none() && !self.is_unfinished_label(segment) {
            return None;
        }
        let label = self.label(segment);
        self.remember(segment);
        self.returned_any = true;
        Some(label)
    }
}

/// True when `cmd` sets printer state that outlives the label.
fn is_state(language: LegacyLanguage, cmd: &LegacyCommand) -> bool {
    match language {
        LegacyLanguage::Zpl => ZPL_STATE_COMMANDS.contains(&cmd.name.as_str()),
        LegacyLanguage::Tspl => TSPL_STATE_COMMANDS.contains(&cmd.name.as_str()),
    }
}

/// Adds a state command to the carried ones, replacing the commands it makes useless.
///
/// A command that repeats an earlier one, name and parameters, replaces it. A TSPL
/// `SIZE` with both lengths replaces every earlier `SIZE`.
fn carry(carried: &mut Vec<LegacyCommand>, cmd: &LegacyCommand) {
    let full_size = cmd.name == TSPL_SIZE && cmd.params.contains(',');
    carried.retain(|earlier| {
        let repeated = earlier.name == cmd.name && earlier.params == cmd.params;
        !(repeated || (full_size && earlier.name == TSPL_SIZE))
    });
    carried.push(cmd.clone());
}
