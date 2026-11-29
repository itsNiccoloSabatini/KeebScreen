// SPDX-License-Identifier: GPL-2.0-or-later

//! Reading the keymap over VIA protocol 9 and Vial protocol 6 — **read-only**:
//! nothing here changes the keyboard.
//!
//! Commands, as handled in vial-qmk `dd43959a` (`quantum/via.c`,
//! `quantum/vial.c`):
//!
//! | Request                    | Answer                                                          |
//! | -------------------------- | --------------------------------------------------------------- |
//! | `FE 05` unlock status      | byte 0 unlocked, 1 unlock in progress, then unlock keys / `FF`  |
//! | `FE 01` definition size    | bytes 0–3: size, `u32` little-endian; the rest as sent          |
//! | `FE 02 lo hi` page         | 32 bytes of the xz definition at `page × 32` (last page: fewer) |
//! | `11` layer count           | byte 1                                                          |
//! | `12 hi lo n` keymap buffer | bytes 4..4+n (n ≤ 28) at that offset, keycodes `u16` big-endian |
//! | `02 02` layout options     | bytes 2–5, `u32` big-endian                                     |
//! | `02 03` matrix state       | from byte 2, per row `ceil(cols / 8)` bytes big-endian          |
//!
//! The keymap buffer is `layers × rows × cols` keycodes in that order.
//! Vial answers overwrite the report, so they can't be matched to their
//! request; VIA ones echo the command bytes. While a Vial unlock is in
//! progress, VIA commands come back unchanged: an unchanged echo is retried.
//! The matrix state is only answered while the keyboard is unlocked
//! (vial-qmk calls it a "wannabe keylogger"); locked, the report comes back
//! unchanged, indistinguishable from "no key pressed", so the unlock status
//! is checked first.

use super::command;
use super::definition::Definition;
use super::keycodes::{self, Keycode};
use crate::transport::{Operation, REPORT_SIZE, Report, Step};
use crate::{Error, Result};

/// VIA command IDs used here (`quantum/via.h`).
pub mod via_id {
    pub const GET_KEYBOARD_VALUE: u8 = 0x02;
    pub const GET_LAYER_COUNT: u8 = 0x11;
    pub const GET_BUFFER: u8 = 0x12;
    /// `id_get_keyboard_value` sub-commands.
    pub const LAYOUT_OPTIONS: u8 = 0x02;
    pub const SWITCH_MATRIX_STATE: u8 = 0x03;
}

/// Vial sub-commands used here (`quantum/vial.h`).
pub mod vial_id {
    pub const GET_SIZE: u8 = 0x01;
    pub const GET_DEFINITION: u8 = 0x02;
    pub const GET_UNLOCK_STATUS: u8 = 0x05;
}

/// Bytes of one Vial definition page (`VIAL_RAW_EPSIZE`).
pub const PAGE_SIZE: usize = 32;
/// Keymap bytes per `GET_BUFFER` (`size <= 28` in via.c).
pub const BUFFER_CHUNK: usize = 28;
/// Wait for each answer.
pub const TIMEOUT_MS: u32 = 500;
/// Attempts per request.
pub const MAX_ATTEMPTS: u8 = 5;
/// Largest compressed definition accepted (page numbers are 16 bits).
pub const MAX_DEFINITION: u32 = 0x1_0000 * 32;

fn report(prefix: &[u8]) -> Report {
    let mut r = [0; REPORT_SIZE];
    r[..prefix.len()].copy_from_slice(prefix);
    r
}

/// `FE 05`: Vial unlock status (read-only).
#[must_use]
pub fn unlock_status_request() -> Report {
    report(&[command::VIAL_PREFIX, vial_id::GET_UNLOCK_STATUS])
}

/// `FE 01`: size of the compressed definition.
#[must_use]
pub fn definition_size_request() -> Report {
    report(&[command::VIAL_PREFIX, vial_id::GET_SIZE])
}

/// `FE 02 lo hi`: one 32-byte page of the compressed definition.
#[must_use]
pub fn definition_page_request(page: u16) -> Report {
    let [lo, hi] = page.to_le_bytes();
    report(&[command::VIAL_PREFIX, vial_id::GET_DEFINITION, lo, hi])
}

/// `11`: number of dynamic keymap layers.
#[must_use]
pub fn layer_count_request() -> Report {
    report(&[via_id::GET_LAYER_COUNT])
}

/// `12 hi lo n`: `len` (≤ 28) bytes of the keymap buffer at `offset`.
#[must_use]
pub fn buffer_request(offset: u16, len: u8) -> Report {
    let [hi, lo] = offset.to_be_bytes();
    report(&[via_id::GET_BUFFER, hi, lo, len.min(28)])
}

/// `02 02`: layout options value.
#[must_use]
pub fn layout_options_request() -> Report {
    report(&[via_id::GET_KEYBOARD_VALUE, via_id::LAYOUT_OPTIONS])
}

/// `02 03`: which keys are pressed right now.
#[must_use]
pub fn matrix_state_request() -> Report {
    report(&[via_id::GET_KEYBOARD_VALUE, via_id::SWITCH_MATRIX_STATE])
}

/// Vial's unlock state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnlockStatus {
    pub unlocked: bool,
    pub in_progress: bool,
}

/// Parses an unlock status answer (`None` if it isn't one).
#[must_use]
pub fn parse_unlock_status(resp: &Report) -> Option<UnlockStatus> {
    (resp[0] <= 1 && resp[1] <= 1).then_some(UnlockStatus {
        unlocked: resp[0] == 1,
        in_progress: resp[1] == 1,
    })
}

/// Whether vial-qmk answers the matrix state for this size:
/// `(MATRIX_COLS / 8 + 1) * MATRIX_ROWS <= 28` in via.c.
#[must_use]
pub fn matrix_state_fits(rows: u8, cols: u8) -> bool {
    (usize::from(cols) / 8 + 1) * usize::from(rows) <= 28
}

/// Parses a matrix state answer: `pressed[row][col]`.
#[must_use]
pub fn parse_matrix_state(resp: &Report, rows: u8, cols: u8) -> Option<Vec<Vec<bool>>> {
    if resp[..2] != matrix_state_request()[..2] || !matrix_state_fits(rows, cols) {
        return None;
    }
    let per_row = usize::from(cols).div_ceil(8);
    Some(
        (0..usize::from(rows))
            .map(|r| {
                let bytes = &resp[2 + r * per_row..2 + (r + 1) * per_row];
                let value = bytes.iter().fold(0u32, |v, &b| v << 8 | u32::from(b));
                (0..cols).map(|c| value & (1 << c) != 0).collect()
            })
            .collect(),
    )
}

/// A whole keymap: `layers × rows × cols` keycodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    pub layers: u8,
    pub rows: u8,
    pub cols: u8,
    codes: Vec<u16>,
}

impl Keymap {
    /// From the raw buffer (`u16` big-endian keycodes).
    pub fn from_buffer(layers: u8, rows: u8, cols: u8, buffer: &[u8]) -> Result<Self> {
        let n = usize::from(layers) * usize::from(rows) * usize::from(cols);
        if buffer.len() < n * 2 {
            return Err(Error::Via("keymap buffer too short".into()));
        }
        let codes = buffer[..n * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| u16::from_be_bytes(b))
            .collect();
        Ok(Self {
            layers,
            rows,
            cols,
            codes,
        })
    }

    /// Keycode at `layer`, `row`, `col` (`KC_NO` outside the keymap).
    #[must_use]
    pub fn code(&self, layer: u8, row: u8, col: u8) -> u16 {
        if layer >= self.layers || row >= self.rows || col >= self.cols {
            return keycodes::KC_NO;
        }
        let i = (usize::from(layer) * usize::from(self.rows) + usize::from(row))
            * usize::from(self.cols)
            + usize::from(col);
        self.codes[i]
    }

    #[must_use]
    pub fn key(&self, layer: u8, row: u8, col: u8) -> Keycode {
        keycodes::decode(self.code(layer, row, col))
    }
}

/// Everything read from the keyboard by [`KeymapRead`].
#[derive(Debug, Clone, PartialEq)]
pub struct KeymapSnapshot {
    pub definition: Definition,
    pub keymap: Keymap,
    /// Layout options value (0 when the definition has no options).
    pub layout_options: u32,
    /// Vial unlock status (`None`: not a Vial keyboard).
    pub unlock: Option<UnlockStatus>,
}

impl KeymapSnapshot {
    /// The keys shown with the keyboard's layout options.
    #[must_use]
    pub fn visible_keys(&self) -> Vec<super::definition::Key> {
        self.definition
            .visible_keys(&self.definition.choices(self.layout_options))
    }

    /// Whether the key tester can read pressed keys.
    #[must_use]
    pub fn key_tester_available(&self) -> bool {
        matrix_state_fits(self.keymap.rows, self.keymap.cols)
            && self.unlock.is_none_or(|u| u.unlocked)
    }

    /// Exports the keymap as JSON (format `keebscreen-keymap`, version 1):
    /// QMK names and raw values per layer, row and column.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let k = &self.keymap;
        let layers = |raw: bool| -> Vec<serde_json::Value> {
            (0..k.layers)
                .map(|l| {
                    serde_json::Value::Array(
                        (0..k.rows)
                            .map(|r| {
                                serde_json::Value::Array(
                                    (0..k.cols)
                                        .map(|c| {
                                            if raw {
                                                k.code(l, r, c).into()
                                            } else {
                                                k.key(l, r, c).name.into()
                                            }
                                        })
                                        .collect(),
                                )
                            })
                            .collect(),
                    )
                })
                .collect()
        };
        serde_json::json!({
            "format": "keebscreen-keymap",
            "version": 1,
            "name": self.definition.name,
            "qmk_keycodes": keycodes::QMK_KEYCODES_VERSION,
            "matrix": { "rows": k.rows, "cols": k.cols },
            "layer_count": k.layers,
            "layout_options": self.layout_options,
            "layers": layers(false),
            "layers_raw": layers(true),
        })
    }
}

/// What [`KeymapRead`] is asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    UnlockStatus,
    DefinitionSize,
    DefinitionPage(u16),
    LayerCount,
    LayoutOptions,
    Buffer(u16),
    Done,
}

/// Reads the definition, the layer count, the layout options and the whole
/// keymap (sans-IO, see [`Operation`]).
#[derive(Debug, Clone)]
pub struct KeymapRead {
    stage: Stage,
    req: Report,
    attempts: u8,
    vial: bool,
    unlock: Option<UnlockStatus>,
    def_size: usize,
    def_bytes: Vec<u8>,
    definition: Option<Definition>,
    layers: u8,
    layout_options: u32,
    buffer: Vec<u8>,
    done: usize,
}

impl KeymapRead {
    /// Reads everything from a Vial keyboard (definition included).
    #[must_use]
    pub fn vial() -> Self {
        Self::start(None)
    }

    /// Reads the keymap of a keyboard whose definition is already known
    /// (e.g. a plain VIA keyboard and its VIA JSON).
    #[must_use]
    pub fn with_definition(definition: Definition) -> Self {
        Self::start(Some(definition))
    }

    fn start(definition: Option<Definition>) -> Self {
        let vial = definition.is_none();
        let mut s = Self {
            stage: Stage::Done,
            req: [0; REPORT_SIZE],
            attempts: 0,
            vial,
            unlock: None,
            def_size: 0,
            def_bytes: Vec::new(),
            definition,
            layers: 0,
            layout_options: 0,
            buffer: Vec::new(),
            done: 0,
        };
        s.go(if vial {
            Stage::UnlockStatus
        } else {
            Stage::LayerCount
        });
        s
    }

    fn go(&mut self, stage: Stage) {
        self.stage = stage;
        self.attempts = 0;
        self.req = match stage {
            Stage::UnlockStatus => unlock_status_request(),
            Stage::DefinitionSize => definition_size_request(),
            Stage::DefinitionPage(p) => definition_page_request(p),
            Stage::LayerCount => layer_count_request(),
            Stage::LayoutOptions => layout_options_request(),
            Stage::Buffer(off) => {
                let left = self.buffer_size() - usize::from(off);
                buffer_request(off, u8::try_from(left.min(BUFFER_CHUNK)).unwrap_or(0))
            }
            Stage::Done => [0; REPORT_SIZE],
        };
    }

    fn buffer_size(&self) -> usize {
        self.definition.as_ref().map_or(0, |d| {
            usize::from(self.layers) * usize::from(d.rows) * usize::from(d.cols) * 2
        })
    }

    fn pages(&self) -> usize {
        self.def_size.div_ceil(PAGE_SIZE)
    }

    /// The finished result.
    pub fn snapshot(&self) -> Result<KeymapSnapshot> {
        let Some(definition) = self.definition.clone() else {
            return Err(Error::Timeout);
        };
        if self.stage != Stage::Done {
            return Err(Error::Timeout);
        }
        let keymap =
            Keymap::from_buffer(self.layers, definition.rows, definition.cols, &self.buffer)?;
        Ok(KeymapSnapshot {
            definition,
            keymap,
            layout_options: self.layout_options,
            unlock: self.unlock,
        })
    }

    fn retry(&mut self, give_up: Error) -> Result<Step> {
        self.attempts += 1;
        if self.attempts >= MAX_ATTEMPTS {
            Err(give_up)
        } else {
            Ok(Step::Retry)
        }
    }

    fn after_definition(&mut self) -> Result<()> {
        let def = Definition::from_xz(&self.def_bytes)?;
        self.definition = Some(def);
        self.go(Stage::LayerCount);
        Ok(())
    }

    fn after_layers(&mut self) {
        let has_options = self
            .definition
            .as_ref()
            .is_some_and(|d| !d.options.is_empty());
        if has_options {
            self.go(Stage::LayoutOptions);
        } else {
            self.after_options();
        }
    }

    fn after_options(&mut self) {
        if self.buffer_size() == 0 {
            self.go(Stage::Done);
        } else {
            self.go(Stage::Buffer(0));
        }
    }
}

impl Operation for KeymapRead {
    fn request(&self) -> Option<&Report> {
        (self.stage != Stage::Done).then_some(&self.req)
    }

    fn matches(&self, resp: &Report) -> bool {
        match self.stage {
            Stage::UnlockStatus => parse_unlock_status(resp).is_some(),
            // Only bytes 0–3 are overwritten: the rest stays as sent (zero).
            Stage::DefinitionSize => resp[4..].iter().all(|&b| b == 0) && *resp != self.req,
            // A page overwrites everything: nothing to match on.
            Stage::DefinitionPage(_) => true,
            Stage::LayerCount => {
                resp[0] == via_id::GET_LAYER_COUNT || resp[0] == command::UNHANDLED
            }
            Stage::LayoutOptions => resp[..2] == self.req[..2] || resp[0] == command::UNHANDLED,
            Stage::Buffer(_) => resp[..4] == self.req[..4] || resp[0] == command::UNHANDLED,
            Stage::Done => false,
        }
    }

    fn timeout_ms(&self) -> u32 {
        TIMEOUT_MS
    }

    fn handle(&mut self, resp: Option<&Report>) -> Result<Step> {
        let Some(resp) = resp else {
            return self.retry(Error::Timeout);
        };
        let vial_cmd = self.req[0] == command::VIAL_PREFIX;
        if !vial_cmd && resp[0] == command::UNHANDLED {
            return Err(Error::Via(format!(
                "the keyboard doesn't handle VIA command 0x{:02X}",
                self.req[0]
            )));
        }
        // An unchanged echo (Vial unlock in progress) only shows on the layer
        // count: a zero options value or a chunk of KC_NO echo as well.
        if self.stage == Stage::LayerCount && resp[1] == 0 {
            return self.retry(Error::Via(
                "the keyboard reports 0 layers (Vial unlock in progress?)".into(),
            ));
        }
        self.done += 1;
        match self.stage {
            Stage::UnlockStatus => {
                let status = parse_unlock_status(resp);
                if status.is_some_and(|s| s.in_progress) {
                    return Err(Error::Via(
                        "a Vial unlock is in progress: finish or cancel it in Vial, then retry"
                            .into(),
                    ));
                }
                self.unlock = status;
                self.go(Stage::DefinitionSize);
            }
            Stage::DefinitionSize => {
                let size = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]);
                if size == 0 || size > MAX_DEFINITION {
                    return Err(Error::Definition(format!(
                        "the keyboard reports a definition of {size} bytes"
                    )));
                }
                self.def_size = size as usize;
                self.go(Stage::DefinitionPage(0));
            }
            Stage::DefinitionPage(p) => {
                let n = (self.def_size - self.def_bytes.len()).min(PAGE_SIZE);
                self.def_bytes.extend_from_slice(&resp[..n]);
                if self.def_bytes.len() < self.def_size {
                    self.go(Stage::DefinitionPage(p + 1));
                } else {
                    self.after_definition()?;
                }
            }
            Stage::LayerCount => {
                self.layers = resp[1];
                self.after_layers();
            }
            Stage::LayoutOptions => {
                self.layout_options = u32::from_be_bytes([resp[2], resp[3], resp[4], resp[5]]);
                self.after_options();
            }
            Stage::Buffer(off) => {
                let len = usize::from(self.req[3]);
                self.buffer.extend_from_slice(&resp[4..4 + len]);
                let next = usize::from(off) + len;
                if next >= self.buffer_size() {
                    self.go(Stage::Done);
                } else {
                    let next = u16::try_from(next)
                        .map_err(|_| Error::Via("keymap larger than 64 KiB".into()))?;
                    self.go(Stage::Buffer(next));
                }
            }
            Stage::Done => {}
        }
        Ok(Step::Next)
    }

    fn progress(&self) -> (usize, usize) {
        let pages = if self.vial {
            2 + self.pages().max(8)
        } else {
            0
        };
        let chunks = if self.layers == 0 {
            8
        } else {
            self.buffer_size().div_ceil(BUFFER_CHUNK)
        };
        let total = pages + 2 + chunks;
        let done = if self.stage == Stage::Done {
            total
        } else {
            self.done.min(total - 1)
        };
        (done, total)
    }
}

/// One read-only query (matrix state, unlock status), as an [`Operation`].
#[derive(Debug, Clone)]
pub struct Query {
    req: Report,
    answer: Option<Report>,
    attempts: u8,
}

impl Query {
    /// Which keys are pressed (only answered while unlocked).
    #[must_use]
    pub fn matrix_state() -> Self {
        Self::new(matrix_state_request())
    }

    /// Vial unlock status.
    #[must_use]
    pub fn unlock_status() -> Self {
        Self::new(unlock_status_request())
    }

    fn new(req: Report) -> Self {
        Self {
            req,
            answer: None,
            attempts: 0,
        }
    }

    /// The answer, once done.
    #[must_use]
    pub fn answer(&self) -> Option<&Report> {
        self.answer.as_ref()
    }
}

impl Operation for Query {
    fn request(&self) -> Option<&Report> {
        self.answer.is_none().then_some(&self.req)
    }

    fn matches(&self, resp: &Report) -> bool {
        if self.req[0] == command::VIAL_PREFIX {
            parse_unlock_status(resp).is_some()
        } else {
            resp[..2] == self.req[..2] || resp[0] == command::UNHANDLED
        }
    }

    fn timeout_ms(&self) -> u32 {
        TIMEOUT_MS
    }

    fn handle(&mut self, resp: Option<&Report>) -> Result<Step> {
        match resp {
            Some(r) if r[0] == command::UNHANDLED && self.req[0] != command::VIAL_PREFIX => Err(
                Error::Via(format!("the keyboard doesn't handle 0x{:02X}", self.req[0])),
            ),
            Some(r) => {
                self.answer = Some(*r);
                Ok(Step::Next)
            }
            None => {
                self.attempts += 1;
                if self.attempts >= MAX_ATTEMPTS {
                    Err(Error::Timeout)
                } else {
                    Ok(Step::Retry)
                }
            }
        }
    }

    fn progress(&self) -> (usize, usize) {
        (usize::from(self.answer.is_some()), 1)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::VecDeque;
    use std::time::Duration;

    use super::*;
    use crate::transport::{Transport, run_blocking};
    use crate::via::definition::tests::khor_xz;

    /// A fake vial-qmk keyboard (VIA 9, Vial 6) answering like via.c and
    /// vial.c, with fault knobs.
    pub struct FakeVial {
        pub definition: Vec<u8>,
        pub layers: u8,
        pub rows: u8,
        pub cols: u8,
        /// `layers × rows × cols` keycodes.
        pub keymap: Vec<u16>,
        pub layout_options: u32,
        pub unlocked: bool,
        pub unlock_in_progress: bool,
        pub pressed: Vec<(u8, u8)>,
        /// Swallow this many answers.
        pub drop_answers: u32,
        /// Echo this many VIA requests unprocessed.
        pub echoes: u32,
        pending: VecDeque<Report>,
    }

    impl FakeVial {
        /// The `khor_mtt` parity firmware: 4 layers, layer 0 as stock.
        pub fn khor() -> Self {
            let mut keymap = vec![keycodes::KC_TRNS; 4 * 12];
            let layer0 = [
                0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x52, 0x51,
            ];
            keymap[..12].copy_from_slice(&layer0);
            Self {
                definition: khor_xz(),
                layers: 4,
                rows: 3,
                cols: 4,
                keymap,
                layout_options: 0,
                unlocked: true,
                unlock_in_progress: false,
                pressed: Vec::new(),
                drop_answers: 0,
                echoes: 0,
                pending: VecDeque::new(),
            }
        }

        fn buffer(&self) -> Vec<u8> {
            self.keymap.iter().flat_map(|c| c.to_be_bytes()).collect()
        }

        fn answer(&self, r: &mut Report) {
            match r[0] {
                command::VIAL_PREFIX => match r[1] {
                    vial_id::GET_SIZE => {
                        let size = u32::try_from(self.definition.len()).unwrap();
                        r[..4].copy_from_slice(&size.to_le_bytes());
                    }
                    vial_id::GET_DEFINITION => {
                        let start = usize::from(u16::from_le_bytes([r[2], r[3]])) * PAGE_SIZE;
                        if start < self.definition.len() {
                            let end = (start + PAGE_SIZE).min(self.definition.len());
                            r[..end - start].copy_from_slice(&self.definition[start..end]);
                        }
                    }
                    vial_id::GET_UNLOCK_STATUS => {
                        r.fill(0xFF);
                        r[0] = u8::from(self.unlocked);
                        r[1] = u8::from(self.unlock_in_progress);
                    }
                    _ => {}
                },
                via_id::GET_LAYER_COUNT => r[1] = self.layers,
                via_id::GET_BUFFER => {
                    let off = usize::from(u16::from_be_bytes([r[1], r[2]]));
                    let n = usize::from(r[3]);
                    let buf = self.buffer();
                    for i in 0..n {
                        r[4 + i] = buf.get(off + i).copied().unwrap_or(0);
                    }
                }
                via_id::GET_KEYBOARD_VALUE => match r[1] {
                    via_id::LAYOUT_OPTIONS => {
                        r[2..6].copy_from_slice(&self.layout_options.to_be_bytes());
                    }
                    via_id::SWITCH_MATRIX_STATE if self.unlocked => {
                        let per_row = usize::from(self.cols).div_ceil(8);
                        for &(row, col) in &self.pressed {
                            let i =
                                2 + usize::from(row) * per_row + per_row - 1 - usize::from(col) / 8;
                            r[i] |= 1 << (col % 8);
                        }
                    }
                    via_id::SWITCH_MATRIX_STATE => {} // locked: echoed
                    _ => r[0] = command::UNHANDLED,
                },
                _ => r[0] = command::UNHANDLED,
            }
        }
    }

    impl Transport for FakeVial {
        fn write(&mut self, report: &Report) -> Result<()> {
            let mut r = *report;
            let echo = self.echoes > 0 && r[0] != command::VIAL_PREFIX;
            if echo {
                self.echoes -= 1;
            } else {
                self.answer(&mut r);
            }
            if self.drop_answers > 0 {
                self.drop_answers -= 1;
            } else {
                self.pending.push_back(r);
            }
            Ok(())
        }

        fn read(&mut self, _timeout: Duration) -> Result<Option<Report>> {
            Ok(self.pending.pop_front())
        }
    }

    pub fn run(dev: &mut FakeVial, op: &mut impl Operation) -> Result<()> {
        run_blocking(dev, op, |_| Duration::from_millis(1), |_, _| {})
    }

    #[test]
    fn reads_the_khor_keymap() {
        let mut dev = FakeVial::khor();
        let mut op = KeymapRead::vial();
        let mut steps = Vec::new();
        run_blocking(
            &mut dev,
            &mut op,
            |_| Duration::from_millis(1),
            |d, t| steps.push((d, t)),
        )
        .unwrap();
        assert!(steps.windows(2).all(|w| w[0].0 <= w[1].0));
        assert_eq!(steps.last().map(|s| s.0 == s.1), Some(true));
        let snap = op.snapshot().unwrap();
        assert_eq!(snap.definition.name.as_deref(), Some("MTT Macropad"));
        assert_eq!(snap.keymap.layers, 4);
        assert_eq!(snap.keymap.key(0, 0, 0).name, "KC_1");
        assert_eq!(snap.keymap.key(0, 2, 2).name, "KC_UP");
        assert_eq!(snap.keymap.key(0, 2, 3).name, "KC_DOWN");
        assert_eq!(snap.keymap.key(3, 2, 3).name, "KC_TRNS");
        assert_eq!(snap.keymap.code(9, 0, 0), keycodes::KC_NO);
        assert_eq!(snap.unlock.map(|u| u.unlocked), Some(true));
        assert!(snap.key_tester_available());
        assert_eq!(snap.visible_keys().len(), 12);
        // 1 unlock + 1 size + 7 pages (200 bytes) + 1 layers + 4 chunks (96 bytes).
        assert_eq!(steps.len(), 14);
    }

    #[test]
    fn decodes_composite_keycodes() {
        let mut dev = FakeVial::khor();
        dev.keymap[0] = 0x5221; // MO(1)
        dev.keymap[1] = 0x412C; // LT(1, KC_SPC)
        dev.keymap[2] = 0x2129; // LCTL_T(KC_ESC)
        dev.keymap[3] = 0x0104; // LCTL(KC_A)
        dev.keymap[12 + 5] = 0x5260; // TG(0) on layer 1
        dev.keymap[12 + 6] = 0x5400; // between ranges: unknown
        dev.keymap[12 + 7] = keycodes::KC_NO;
        let mut op = KeymapRead::vial();
        run(&mut dev, &mut op).unwrap();
        let k = op.snapshot().unwrap().keymap;
        let names: Vec<String> = (0..4).map(|c| k.key(0, 0, c).name).collect();
        assert_eq!(
            names,
            ["MO(1)", "LT(1, KC_SPC)", "LCTL_T(KC_ESC)", "LCTL(KC_A)"]
        );
        assert_eq!(k.key(1, 1, 1).name, "TG(0)");
        assert_eq!(k.key(1, 1, 2).name, "0x5400");
        assert_eq!(k.key(1, 1, 3).kind, keycodes::Kind::None);
    }

    #[test]
    fn survives_lost_answers_and_unlock_echoes() {
        let mut dev = FakeVial::khor();
        dev.drop_answers = 2;
        dev.echoes = 2;
        let mut op = KeymapRead::vial();
        run(&mut dev, &mut op).unwrap();
        assert_eq!(op.snapshot().unwrap().keymap.key(0, 1, 0).name, "KC_5");
    }

    #[test]
    fn refuses_while_unlocking_and_reports_lock() {
        let mut dev = FakeVial::khor();
        dev.unlock_in_progress = true;
        let mut op = KeymapRead::vial();
        assert!(matches!(run(&mut dev, &mut op), Err(Error::Via(_))));

        let mut dev = FakeVial::khor();
        dev.unlocked = false;
        let mut op = KeymapRead::vial();
        run(&mut dev, &mut op).unwrap();
        let snap = op.snapshot().unwrap();
        assert!(!snap.key_tester_available());
    }

    #[test]
    fn reads_layout_options() {
        let json = r#"{"matrix":{"rows":1,"cols":2},"layouts":{"labels":["Split"],
            "keymap":[["0,0\n\n\n0,0",{"x":1},"0,0\n\n\n0,1","0,1\n\n\n0,1"]]}}"#;
        let mut dev = FakeVial::khor();
        dev.definition = xz(json);
        dev.rows = 1;
        dev.cols = 2;
        dev.layers = 2;
        dev.keymap = vec![4, 5, 6, 7];
        dev.layout_options = 1;
        let mut op = KeymapRead::vial();
        run(&mut dev, &mut op).unwrap();
        let snap = op.snapshot().unwrap();
        assert_eq!(snap.layout_options, 1);
        let keys = snap.visible_keys();
        assert_eq!(keys.len(), 2);
        assert_eq!(snap.keymap.key(1, 0, 1).name, "KC_D");
        assert_eq!(snap.to_json()["layers"][1][0][1], "KC_D");
        assert_eq!(snap.to_json()["layers_raw"][0][0][0], 4);
    }

    /// An xz stream (made by lzma-rs) for test definitions.
    fn xz(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        lzma_rs::xz_compress(&mut text.as_bytes(), &mut out).unwrap();
        out
    }

    #[test]
    fn matrix_state() {
        let mut dev = FakeVial::khor();
        dev.pressed = vec![(0, 1), (2, 3)];
        let mut q = Query::matrix_state();
        run(&mut dev, &mut q).unwrap();
        let m = parse_matrix_state(q.answer().unwrap(), 3, 4).unwrap();
        assert_eq!(m[0], [false, true, false, false]);
        assert_eq!(m[2], [false, false, false, true]);
        // 10 columns: two bytes per row, big-endian.
        let mut r = matrix_state_request();
        r[2] = 0x02; // row 0, cols 8..15: col 9
        r[3] = 0x01; // row 0, cols 0..7: col 0
        let m = parse_matrix_state(&r, 1, 10).unwrap();
        assert!(m[0][0] && m[0][9] && !m[0][1]);
        assert!(matrix_state_fits(3, 4));
        assert!(!matrix_state_fits(15, 8)); // (8 / 8 + 1) * 15 = 30 > 28

        let mut q = Query::unlock_status();
        run(&mut dev, &mut q).unwrap();
        assert_eq!(
            parse_unlock_status(q.answer().unwrap()),
            Some(UnlockStatus {
                unlocked: true,
                in_progress: false
            })
        );
    }

    #[test]
    fn request_layouts() {
        assert_eq!(
            &definition_page_request(0x0102)[..4],
            &[0xFE, 0x02, 0x02, 0x01]
        );
        assert_eq!(&buffer_request(0x0102, 28)[..4], &[0x12, 0x01, 0x02, 28]);
        assert_eq!(buffer_request(0, 40)[3], 28);
        assert_eq!(&layout_options_request()[..2], &[0x02, 0x02]);
        assert_eq!(&matrix_state_request()[..2], &[0x02, 0x03]);
        assert_eq!(&unlock_status_request()[..2], &[0xFE, 0x05]);
    }
}
