//! Versioned JSON lines. The footer distinguishes an intentional end from a
//! file truncated at a complete batch boundary.

use std::collections::HashMap;
use std::io::{self, Write};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{RecordingLimits, ReplayError};
use crate::lifecycle::Cancellation;
use crate::style::ThemeSnapshot;
use crate::{Buffer, InputEvent, KeyCode, OutputCommand, ResolvedAttributes, TerminalCapabilities};

pub(super) const VERSION: u16 = 1;
pub(super) const WIDTH: &str = "unicode-width 0.2.2 non-CJK; unicode-segmentation 1.13.3";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Header {
    pub version: u16,
    pub build: String,
    pub engine: String,
    pub width_policy: String,
    pub fixture: Vec<u8>,
    pub capabilities: TerminalCapabilities,
    pub size: (u16, u16),
    pub theme: ThemeSnapshot,
    pub deadline: Option<Duration>,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Action {
    Start,
    Input(InputEvent),
    Pending { woke: bool, messages: Vec<Vec<u8>> },
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Input(InputEvent::Key(_)) => "key",
            Self::Input(InputEvent::Mouse(_)) => "mouse",
            Self::Input(InputEvent::Paste(_)) => "paste",
            Self::Input(InputEvent::Focus(_)) => "focus",
            Self::Input(InputEvent::Resize { .. }) => "resize",
            Self::Pending { woke: true, .. } => "wakeup",
            Self::Pending { .. } => "messages",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Step {
    pub now: Duration,
    pub action: Action,
    pub cancellation: Cancellation,
    pub commands: Vec<OutputCommand>,
    pub frame: Frame,
    pub deadline: Option<Duration>,
    pub finished: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct End {
    pub steps: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
    size: (u16, u16),
    styles: Vec<ResolvedAttributes>,
    runs: Vec<Run>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    count: u32,
    symbol: String,
    width: u8,
    style: usize,
}

impl Frame {
    pub fn capture(screen: &Buffer) -> Self {
        // Assign indices in first-use order, independent of hash iteration.
        let mut palette = HashMap::new();
        let mut styles = Vec::new();
        let mut runs: Vec<Run> = Vec::new();
        for y in 0..screen.height() {
            for cell in screen.row(y).expect("row in bounds") {
                let style = *palette.entry(*cell.attrs()).or_insert_with(|| {
                    let index = styles.len();
                    styles.push(*cell.attrs());
                    index
                });
                if let Some(last) = runs.last_mut()
                    && last.symbol == cell.symbol()
                    && last.width == cell.width()
                    && last.style == style
                {
                    last.count += 1;
                } else {
                    runs.push(Run {
                        count: 1,
                        symbol: cell.symbol().to_owned(),
                        width: cell.width(),
                        style,
                    });
                }
            }
        }
        Self {
            size: (screen.width(), screen.height()),
            styles,
            runs,
        }
    }

    pub fn first_difference(&self, screen: &Buffer) -> Option<((u16, u16), String)> {
        if self.size != (screen.width(), screen.height()) {
            return Some(((0, 0), "frame size differed".into()));
        }
        let mut index = 0;
        let width = usize::from(self.size.0);
        for run in &self.runs {
            for _ in 0..run.count {
                let xy = ((index % width) as u16, (index / width) as u16);
                let cell = screen.get(xy.0, xy.1)?;
                if run.symbol != cell.symbol()
                    || run.width != cell.width()
                    || self.styles[run.style] != *cell.attrs()
                {
                    let detail = if run.symbol != cell.symbol() {
                        format!("expected {:?}, got {:?}", run.symbol, cell.symbol())
                    } else if run.width != cell.width() {
                        format!("expected cell width {}, got {}", run.width, cell.width())
                    } else {
                        "cell attributes differed".into()
                    };
                    return Some((xy, detail));
                }
                index += 1;
            }
        }
        None
    }

    fn validate(&self, size: (u16, u16)) -> Result<(), ReplayError> {
        let mut remaining = usize::from(size.0) * usize::from(size.1);
        if self.size != size {
            return Err(ReplayError::invalid("unexpected frame dimensions"));
        }
        for run in &self.runs {
            if run.count == 0
                || run.style >= self.styles.len()
                || run.width > 2
                || run.symbol.chars().any(char::is_control)
            {
                return Err(ReplayError::invalid("invalid cell run"));
            }
            remaining = remaining
                .checked_sub(run.count as usize)
                .ok_or_else(|| ReplayError::invalid("too many frame cells"))?;
        }
        if remaining != 0 {
            return Err(ReplayError::invalid("incomplete frame"));
        }
        Ok(())
    }
}

pub(super) fn check_size(size: (u16, u16), limits: RecordingLimits) -> Result<(), ReplayError> {
    if size.0 == 0 || size.1 == 0 {
        return Err(ReplayError::invalid("empty screen"));
    }
    if usize::from(size.0) * usize::from(size.1) > limits.max_cells {
        return Err(ReplayError::Limit("screen cells"));
    }
    Ok(())
}

// Avoid allocating an unbounded intermediate JSON string on the recording path.
struct Bounded<'a> {
    bytes: &'a mut Vec<u8>,
    max: usize,
}

impl Write for Bounded<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > self.max.saturating_sub(self.bytes.len()) {
            return Err(io::Error::other("recording limit"));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn append(
    bytes: &mut Vec<u8>,
    value: &impl Serialize,
    limits: RecordingLimits,
) -> Result<(), ReplayError> {
    let mut writer = Bounded {
        bytes,
        max: limits.max_bytes,
    };
    serde_json::to_writer(&mut writer, value).map_err(|error| {
        if error.is_io() {
            ReplayError::Limit("bytes")
        } else {
            ReplayError::invalid(error.to_string())
        }
    })?;
    writer
        .write_all(b"\n")
        .map_err(|_| ReplayError::Limit("bytes"))
}

pub(super) fn parse<T: serde::de::DeserializeOwned>(line: &[u8]) -> Result<T, ReplayError> {
    serde_json::from_slice(line).map_err(|err| ReplayError::invalid(err.to_string()))
}

pub(super) fn validate(bytes: &[u8], limits: RecordingLimits) -> Result<usize, ReplayError> {
    if bytes.len() > limits.max_bytes {
        return Err(ReplayError::Limit("bytes"));
    }
    let body = bytes
        .strip_suffix(b"\n")
        .ok_or_else(|| ReplayError::invalid("truncated recording"))?;
    let mut lines = body.split(|&byte| byte == b'\n');
    let header: Header = parse(
        lines
            .next()
            .ok_or_else(|| ReplayError::invalid("missing header"))?,
    )?;
    if header.version != VERSION
        || header.engine != env!("CARGO_PKG_VERSION")
        || header.width_policy != WIDTH
    {
        return Err(ReplayError::invalid(
            "unsupported recording version, engine or width policy",
        ));
    }
    if header.build.is_empty() {
        return Err(ReplayError::invalid("missing build identity"));
    }
    let mut size = header.size;
    check_size(size, limits)?;
    if let Some(geometry) = header.capabilities.screen.geometry {
        check_size(geometry, limits)?;
    }
    let end: End = parse(
        lines
            .next_back()
            .ok_or_else(|| ReplayError::invalid("missing footer"))?,
    )?;
    if end.steps == 0 {
        return Err(ReplayError::invalid("missing start"));
    }
    if end.steps > limits.max_steps {
        return Err(ReplayError::Limit("steps"));
    }
    let mut previous = Duration::ZERO;
    let mut finished = false;
    let mut count = 0;
    for line in lines {
        if count >= end.steps || finished {
            return Err(ReplayError::invalid("unexpected batch after end"));
        }
        let step: Step = parse(line)?;
        if step.now < previous || matches!(step.action, Action::Start) != (count == 0) {
            return Err(ReplayError::invalid("invalid start or time order"));
        }
        if step.cancellation != Cancellation::None && (!step.finished || count == 0) {
            return Err(ReplayError::invalid("invalid cancellation"));
        }
        match &step.action {
            Action::Input(InputEvent::Resize { cols, rows })
                if step.cancellation != Cancellation::Before =>
            {
                size = (*cols, *rows);
                check_size(size, limits)?;
            }
            Action::Input(InputEvent::Key(key)) => {
                if let KeyCode::Text(text) = &key.code
                    && (text.is_empty() || text.chars().any(char::is_control))
                {
                    return Err(ReplayError::invalid("invalid key text"));
                }
            }
            Action::Pending { messages, woke }
                if messages.len() > crate::lifecycle::INGRESS_BATCH_LIMIT
                    || (step.cancellation == Cancellation::Before
                        && (*woke || !messages.is_empty())) =>
            {
                return Err(ReplayError::invalid("invalid pending batch"));
            }
            _ => {}
        }
        step.frame.validate(size)?;
        for command in &step.commands {
            command
                .validate_for_size(size.0, size.1)
                .map_err(|err| ReplayError::invalid(err.to_string()))?;
        }
        previous = step.now;
        finished = step.finished;
        count += 1;
    }
    if count != end.steps {
        return Err(ReplayError::invalid("batch count mismatch"));
    }
    Ok(count)
}
