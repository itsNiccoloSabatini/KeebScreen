// SPDX-License-Identifier: GPL-2.0-or-later

//! The keyboard definition Vial firmware carries: an xz-compressed JSON
//! (vial-qmk's `util/vial_generate_definition.py`) with the matrix size and
//! the physical layout as a KLE (keyboard-layout-editor) array.
//!
//! The KLE rules follow `kle-serial` (`index.ts`, the reference parser) and
//! what vial-gui reads from it (`protocol/keyboard_comm.py`,
//! `widgets/keyboard_widget.py`, `editor/layout_editor.py`):
//!
//! - a key's legends are split on `\n` and reordered by the alignment
//!   (`a`, default 4) with kle-serial's `labelMap`;
//! - label 0 is the matrix position `"row,col"`;
//! - label 4 = `"e"` marks a rotary encoder (label 0 is then
//!   `"index,direction"`): not part of the keymap, skipped here;
//! - label 8 is a layout option `"option,choice"`; keys without it are
//!   shown for every choice;
//! - `layouts.labels` lists the options: a string is an on/off option
//!   (1 bit), `[title, choice…]` a choice of `(n − 1).bit_length()` bits;
//!   the keyboard's 32-bit layout options value holds them with the **last**
//!   option in the least significant bits;
//! - keys of a selected choice are shifted so that their top-left corner
//!   lines up with choice 0's.

use std::collections::HashMap;
use std::io::Cursor;

use serde::Deserialize;
use serde_json::Value;

use crate::{Error, Result};

/// Largest decompressed definition accepted (Vial's own are a few KiB).
const MAX_JSON: u64 = 1 << 20;

/// kle-serial's `labelMap`: serialized legend position → normalized
/// position, for each alignment value 0..=7 (-1: dropped).
const LABEL_MAP: [[i8; 12]; 8] = [
    [0, 6, 2, 8, 9, 11, 3, 5, 1, 4, 7, 10],
    [1, 7, -1, -1, 9, 11, 4, -1, -1, -1, -1, 10],
    [3, -1, 5, -1, 9, 11, -1, -1, 4, -1, -1, 10],
    [4, -1, -1, -1, 9, 11, -1, -1, -1, -1, -1, 10],
    [0, 6, 2, 8, 10, -1, 3, 5, 1, 4, 7, -1],
    [1, 7, -1, -1, 10, -1, 4, -1, -1, -1, -1, -1],
    [3, -1, 5, -1, 10, -1, -1, -1, 4, -1, -1, -1],
    [4, -1, -1, -1, 10, -1, -1, -1, -1, -1, -1, -1],
];

/// One key of the physical layout, in key units (1 u = a standard key).
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub row: u8,
    pub col: u8,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Rotation in degrees (clockwise) around (`rx`, `ry`).
    pub r: f32,
    pub rx: f32,
    pub ry: f32,
    /// Layout option `(option, choice)` the key belongs to, if any.
    pub option: Option<(u8, u8)>,
}

/// A layout option from `layouts.labels`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutOption {
    pub title: String,
    /// Choice names; an on/off option has `["off", "on"]`.
    pub choices: Vec<String>,
    /// `true` for a plain string entry (an on/off option).
    pub boolean: bool,
}

impl LayoutOption {
    /// Bits the option takes in the layout options value.
    #[must_use]
    pub fn bits(&self) -> u32 {
        if self.boolean {
            1
        } else {
            let n = u32::try_from(self.choices.len()).unwrap_or(u32::MAX);
            n.saturating_sub(1).bit_width()
        }
    }
}

/// A keyboard definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    pub name: Option<String>,
    pub rows: u8,
    pub cols: u8,
    /// Every key of every layout option.
    pub keys: Vec<Key>,
    pub options: Vec<LayoutOption>,
    /// The JSON text as stored on the keyboard.
    pub json: String,
}

#[derive(Deserialize)]
struct RawDefinition {
    name: Option<String>,
    matrix: RawMatrix,
    layouts: RawLayouts,
}

#[derive(Deserialize)]
struct RawMatrix {
    rows: u8,
    cols: u8,
}

#[derive(Deserialize)]
struct RawLayouts {
    keymap: Vec<Value>,
    #[serde(default)]
    labels: Vec<Value>,
}

fn bad(why: impl Into<String>) -> Error {
    Error::Definition(why.into())
}

/// Collects decompressed bytes, refusing more than [`MAX_JSON`] so that a
/// corrupt stream can't make us allocate without limit.
struct Limited(Vec<u8>);

impl std::io::Write for Limited {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if (self.0.len() + buf.len()) as u64 > MAX_JSON {
            return Err(std::io::Error::other("definition larger than 1 MiB"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Decompresses the xz stream read from a Vial keyboard.
pub fn decompress(xz: &[u8]) -> Result<Vec<u8>> {
    let mut out = Limited(Vec::new());
    lzma_rs::xz_decompress(&mut Cursor::new(xz), &mut out).map_err(|e| bad(format!("xz: {e}")))?;
    Ok(out.0)
}

impl Definition {
    /// Parses the xz-compressed definition of a Vial keyboard.
    pub fn from_xz(xz: &[u8]) -> Result<Self> {
        let json = decompress(xz)?;
        let json = String::from_utf8(json).map_err(|_| bad("definition is not UTF-8"))?;
        Self::from_json(&json)
    }

    /// Parses a definition JSON (Vial `vial.json`, VIA-style layouts).
    pub fn from_json(json: &str) -> Result<Self> {
        let raw: RawDefinition =
            serde_json::from_str(json).map_err(|e| bad(format!("JSON: {e}")))?;
        let (rows, cols) = (raw.matrix.rows, raw.matrix.cols);
        if rows == 0 || cols == 0 {
            return Err(bad("matrix has no rows or columns"));
        }
        let keys = parse_kle(&raw.layouts.keymap)?;
        if let Some(k) = keys.iter().find(|k| k.row >= rows || k.col >= cols) {
            return Err(bad(format!(
                "key {},{} outside the {rows}×{cols} matrix",
                k.row, k.col
            )));
        }
        let options = raw
            .layouts
            .labels
            .iter()
            .map(parse_option)
            .collect::<Result<_>>()?;
        Ok(Self {
            name: raw.name,
            rows,
            cols,
            keys,
            options,
            json: json.to_owned(),
        })
    }

    /// The choice of each option for a layout options `value` (read from
    /// the keyboard): the last option sits in the least significant bits.
    #[must_use]
    pub fn choices(&self, value: u32) -> Vec<u8> {
        let mut value = u64::from(value);
        let mut out = vec![0; self.options.len()];
        for (i, opt) in self.options.iter().enumerate().rev() {
            let bits = opt.bits();
            let mask = (1u64 << bits) - 1;
            out[i] = u8::try_from(value & mask).unwrap_or(0);
            value >>= bits;
        }
        out
    }

    /// The keys shown for these choices, with choice groups moved onto
    /// choice 0's position (as Vial draws them).
    #[must_use]
    pub fn visible_keys(&self, choices: &[u8]) -> Vec<Key> {
        // Top-left corner of every (option, choice) group.
        let mut corner: HashMap<(u8, u8), (f32, f32)> = HashMap::new();
        for k in &self.keys {
            if let Some(oc) = k.option {
                let (x, y) = k.top_left();
                let c = corner.entry(oc).or_insert((f32::MAX, f32::MAX));
                *c = (c.0.min(x), c.1.min(y));
            }
        }
        self.keys
            .iter()
            .filter_map(|k| {
                let Some((opt, choice)) = k.option else {
                    return Some(k.clone());
                };
                let selected = choices.get(usize::from(opt)).copied().unwrap_or(0);
                if choice != selected {
                    return None;
                }
                let mut k = k.clone();
                if let (Some(from), Some(to)) = (corner.get(&(opt, choice)), corner.get(&(opt, 0)))
                {
                    let (dx, dy) = (from.0 - to.0, from.1 - to.1);
                    k.x -= dx;
                    k.y -= dy;
                    k.rx -= dx;
                    k.ry -= dy;
                }
                Some(k)
            })
            .collect()
    }
}

impl Key {
    /// Corners in key units, rotation applied, clockwise from the top left.
    #[must_use]
    pub fn corners(&self) -> [(f32, f32); 4] {
        let pts = [
            (self.x, self.y),
            (self.x + self.w, self.y),
            (self.x + self.w, self.y + self.h),
            (self.x, self.y + self.h),
        ];
        if self.r == 0.0 {
            return pts;
        }
        let (sin, cos) = self.r.to_radians().sin_cos();
        pts.map(|(x, y)| {
            let (dx, dy) = (x - self.rx, y - self.ry);
            (self.rx + dx * cos - dy * sin, self.ry + dx * sin + dy * cos)
        })
    }

    /// Centre in key units, rotation applied.
    #[must_use]
    pub fn center(&self) -> (f32, f32) {
        let c = self.corners();
        (c[0].0.midpoint(c[2].0), c[0].1.midpoint(c[2].1))
    }

    fn top_left(&self) -> (f32, f32) {
        self.corners()
            .iter()
            .fold((f32::MAX, f32::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)))
    }
}

/// Bounding box (min x, min y, max x, max y) of `keys`, in key units.
#[must_use]
pub fn bounds(keys: &[Key]) -> (f32, f32, f32, f32) {
    keys.iter()
        .flat_map(Key::corners)
        .fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, (x, y)| {
            (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))
        })
}

fn parse_option(v: &Value) -> Result<LayoutOption> {
    match v {
        Value::String(title) => Ok(LayoutOption {
            title: title.clone(),
            choices: vec!["off".into(), "on".into()],
            boolean: true,
        }),
        Value::Array(items) if items.len() >= 2 => {
            let text = |v: &Value| v.as_str().map(str::to_owned);
            let title = text(&items[0]).ok_or_else(|| bad("layout option title"))?;
            let choices = items[1..]
                .iter()
                .map(|c| text(c).ok_or_else(|| bad("layout option choice")))
                .collect::<Result<_>>()?;
            Ok(LayoutOption {
                title,
                choices,
                boolean: false,
            })
        }
        _ => Err(bad("layout option must be a string or [title, choices…]")),
    }
}

/// Placement state while walking the KLE rows (kle-serial's `current`).
struct Cursor2 {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    rx: f32,
    ry: f32,
    align: usize,
    decal: bool,
}

fn num(obj: &serde_json::Map<String, Value>, key: &str) -> Option<f32> {
    #[expect(clippy::cast_possible_truncation, reason = "key units")]
    obj.get(key).and_then(Value::as_f64).map(|v| v as f32)
}

/// Parses a KLE keymap (`layouts.keymap`) into matrix keys.
fn parse_kle(rows: &[Value]) -> Result<Vec<Key>> {
    let mut keys = Vec::new();
    let mut c = Cursor2 {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
        r: 0.0,
        rx: 0.0,
        ry: 0.0,
        align: 4,
        decal: false,
    };
    for (r, row) in rows.iter().enumerate() {
        let Value::Array(items) = row else {
            // An object first is keyboard metadata; anything else is invalid.
            if r == 0 && row.is_object() {
                continue;
            }
            return Err(bad("KLE rows must be arrays"));
        };
        for (k, item) in items.iter().enumerate() {
            match item {
                Value::String(legend) => {
                    if let Some(key) = make_key(&c, legend)? {
                        keys.push(key);
                    }
                    c.x += c.w;
                    c.w = 1.0;
                    c.h = 1.0;
                    c.decal = false;
                }
                Value::Object(o) => {
                    let rotates =
                        o.contains_key("r") || o.contains_key("rx") || o.contains_key("ry");
                    if k != 0 && rotates {
                        return Err(bad("KLE: rotation only on the first key of a row"));
                    }
                    if let Some(v) = num(o, "r") {
                        c.r = v;
                    }
                    // vial-gui's port: rx/ry also move the cursor to the new
                    // rotation origin.
                    if let Some(v) = num(o, "rx") {
                        c.rx = v;
                        c.x = c.rx;
                        c.y = c.ry;
                    }
                    if let Some(v) = num(o, "ry") {
                        c.ry = v;
                        c.x = c.rx;
                        c.y = c.ry;
                    }
                    if let Some(a) = o.get("a").and_then(Value::as_u64) {
                        c.align = usize::try_from(a).unwrap_or(0).min(7);
                    }
                    c.x += num(o, "x").unwrap_or(0.0);
                    c.y += num(o, "y").unwrap_or(0.0);
                    if let Some(w) = num(o, "w").filter(|&w| w != 0.0) {
                        c.w = w;
                    }
                    if let Some(h) = num(o, "h").filter(|&h| h != 0.0) {
                        c.h = h;
                    }
                    if o.get("d").and_then(Value::as_bool) == Some(true) {
                        c.decal = true;
                    }
                }
                _ => return Err(bad("KLE: unexpected item in a row")),
            }
        }
        c.y += 1.0;
        c.x = c.rx;
    }
    Ok(keys)
}

/// The key a legend describes, `None` for decals, encoders and legends
/// without a matrix position.
fn make_key(c: &Cursor2, legend: &str) -> Result<Option<Key>> {
    let mut labels: [Option<&str>; 12] = [None; 12];
    for (i, part) in legend.split('\n').take(12).enumerate() {
        if let Ok(to) = usize::try_from(LABEL_MAP[c.align][i])
            && !part.is_empty()
        {
            labels[to] = Some(part);
        }
    }
    if c.decal || labels[4] == Some("e") {
        return Ok(None);
    }
    let pair = |s: &str| -> Result<(u8, u8)> {
        let (a, b) = s
            .split_once(',')
            .ok_or_else(|| bad(format!("KLE: expected \"a,b\", got {s:?}")))?;
        let n = |t: &str| {
            t.trim()
                .parse::<u8>()
                .map_err(|_| bad(format!("KLE: bad number in {s:?}")))
        };
        Ok((n(a)?, n(b)?))
    };
    let Some((row, col)) = labels[0]
        .filter(|s| s.contains(','))
        .map(pair)
        .transpose()?
    else {
        return Ok(None);
    };
    let option = labels[8]
        .filter(|s| s.contains(','))
        .map(pair)
        .transpose()?;
    Ok(Some(Key {
        row,
        col,
        x: c.x,
        y: c.y,
        w: c.w,
        h: c.h,
        r: c.r,
        rx: c.rx,
        ry: c.ry,
        option,
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `boards/khor_mtt/keymaps/vial/vial.json` (our own, written from scratch).
    pub const KHOR_JSON: &str = include_str!("../../../../boards/khor_mtt/keymaps/vial/vial.json");

    /// Compresses like vial-qmk's `util/vial_generate_definition.py`
    /// (minified JSON, Python's `lzma.compress`: xz, CRC-64), using a
    /// fixture produced by that very code path.
    pub fn khor_xz() -> Vec<u8> {
        include_bytes!("testdata/khor_mtt_vial.json.xz").to_vec()
    }

    #[test]
    fn parses_the_khor_definition() {
        let def = Definition::from_xz(&khor_xz()).unwrap();
        assert_eq!(def.name.as_deref(), Some("MTT Macropad"));
        assert_eq!((def.rows, def.cols), (3, 4));
        assert_eq!(def.keys.len(), 12);
        let k = &def.keys[6];
        assert_eq!(
            (k.row, k.col, k.x, k.y, k.w, k.h),
            (1, 2, 2.0, 1.0, 1.0, 1.0)
        );
        assert_eq!(def.options, []);
        assert_eq!(def.visible_keys(&[]).len(), 12);
        assert_eq!(bounds(&def.keys), (0.0, 0.0, 4.0, 3.0));
        assert_eq!(Definition::from_json(KHOR_JSON).unwrap().keys, def.keys);
    }

    #[test]
    fn kle_properties() {
        let json = r#"{"matrix":{"rows":2,"cols":4},"layouts":{"keymap":[
            {"name":"meta"},
            [{"w":1.5},"0,0",{"x":0.25},"0,1",{"a":7},"0,2",{"d":true},"decal"],
            [{"a":4,"y":0.5,"h":2},"1,0","1,1\n\n\n\n\n\n\n\n\ne",""],
            [{"r":15,"rx":3,"ry":1},"1,3"]
        ]}}"#;
        let def = Definition::from_json(json).unwrap();
        let pos: Vec<_> = def
            .keys
            .iter()
            .map(|k| (k.row, k.col, k.x, k.y, k.w, k.h))
            .collect();
        assert_eq!(
            pos,
            vec![
                (0, 0, 0.0, 0.0, 1.5, 1.0),
                (0, 1, 1.75, 0.0, 1.0, 1.0),
                (1, 0, 0.0, 1.5, 1.0, 2.0),
                (1, 3, 3.0, 1.0, 1.0, 1.0),
            ]
        );
        // a=7 moved "0,2" to the centre legend: no matrix position, skipped;
        // the encoder (label 4 = "e"), the empty legend and the decal too.
        // rx/ry restart the rows at the rotation origin.
        assert_eq!(def.keys[3].r, 15.0);
        let (cx, cy) = def.keys[3].center();
        assert!((cx - 3.36).abs() < 0.01 && (cy - 1.61).abs() < 0.01);
    }

    #[test]
    fn layout_options() {
        // Option 0: split backspace (bool); option 1: bottom row, 3 choices.
        let json = r#"{"matrix":{"rows":2,"cols":3},"layouts":{
            "labels":["Split Backspace",["Bottom row","ANSI","Tsangan","WKL"]],
            "keymap":[
                ["0,0","0,1\n\n\n0,0",{"x":1},"0,1\n\n\n0,1","0,2\n\n\n0,1"],
                ["1,0\n\n\n1,0",{"x":2},"1,1\n\n\n1,1",{"x":2},"1,2\n\n\n1,2"]
            ]}}"#;
        let def = Definition::from_json(json).unwrap();
        assert_eq!(def.options.len(), 2);
        assert_eq!((def.options[0].bits(), def.options[1].bits()), (1, 2));
        // Last option in the low bits: 0b1_10 = split on, WKL.
        assert_eq!(def.choices(0b110), vec![1, 2]);
        assert_eq!(def.choices(0), vec![0, 0]);
        let keys = def.visible_keys(&def.choices(0b110));
        let pos: Vec<_> = keys.iter().map(|k| (k.row, k.col, k.x, k.y)).collect();
        // Split backspace (x 2..4) moves onto the plain one (x 1);
        // WKL (x 6) moves onto ANSI (x 0).
        assert_eq!(
            pos,
            vec![
                (0, 0, 0.0, 0.0),
                (0, 1, 1.0, 0.0),
                (0, 2, 2.0, 0.0),
                (1, 2, 0.0, 1.0)
            ]
        );
        assert_eq!(def.visible_keys(&[0, 0]).len(), 3);
    }

    #[test]
    fn rejects_bad_definitions() {
        assert!(Definition::from_json("{}").is_err());
        let outside = r#"{"matrix":{"rows":1,"cols":1},"layouts":{"keymap":[["0,1"]]}}"#;
        assert!(Definition::from_json(outside).is_err());
        let bad_pos = r#"{"matrix":{"rows":1,"cols":1},"layouts":{"keymap":[["a,b"]]}}"#;
        assert!(Definition::from_json(bad_pos).is_err());
        assert!(Definition::from_xz(b"not xz").is_err());
    }
}
