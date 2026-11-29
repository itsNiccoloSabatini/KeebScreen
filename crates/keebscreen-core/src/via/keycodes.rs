// SPDX-License-Identifier: GPL-2.0-or-later

//! QMK keycodes → names and key-cap labels.
//!
//! Plain keycodes come from [`keycodes_table`](super::keycodes_table),
//! generated from the vial-qmk submodule by `tools/gen_keycodes.py` (QMK
//! keycodes 0.0.7, what Vial protocol 6 firmware uses). Composite keycodes
//! (modifiers, mod-tap, layer keys, tap dance) are decoded from the ranges in
//! vial-qmk's `quantum/keycodes.h` and the bit layouts of
//! `quantum/quantum_keycodes.h` (`LT(layer, kc)`, `MT(mod, kc)`, …).
//! Anything else is shown as its hexadecimal value.
//!
//! Firmware with Vial protocol < 6 numbers keycodes differently; the names
//! are only right for protocol 6.

use super::keycodes_table::KEYCODES;

pub use super::keycodes_table::QMK_KEYCODES_VERSION;

/// `quantum/keycodes.h` ranges used here.
mod range {
    pub const MODS: u16 = 0x0100;
    pub const MODS_MAX: u16 = 0x1FFF;
    pub const MOD_TAP: u16 = 0x2000;
    pub const MOD_TAP_MAX: u16 = 0x3FFF;
    pub const LAYER_TAP: u16 = 0x4000;
    pub const LAYER_TAP_MAX: u16 = 0x4FFF;
    pub const LAYER_MOD: u16 = 0x5000;
    pub const LAYER_MOD_MAX: u16 = 0x51FF;
    pub const TO: u16 = 0x5200;
    pub const MOMENTARY: u16 = 0x5220;
    pub const DEF_LAYER: u16 = 0x5240;
    pub const TOGGLE_LAYER: u16 = 0x5260;
    pub const ONE_SHOT_LAYER: u16 = 0x5280;
    pub const ONE_SHOT_MOD: u16 = 0x52A0;
    pub const LAYER_TAP_TOGGLE: u16 = 0x52C0;
    pub const PERSISTENT_DEF_LAYER: u16 = 0x52E0;
    pub const PERSISTENT_DEF_LAYER_MAX: u16 = 0x52FF;
    pub const TAP_DANCE: u16 = 0x5700;
    pub const TAP_DANCE_MAX: u16 = 0x57FF;
}

/// `KC_NO`.
pub const KC_NO: u16 = 0x0000;
/// `KC_TRNS`: falls through to the next active layer below.
pub const KC_TRNS: u16 = 0x0001;

/// What kind of key a keycode is, e.g. to colour key caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `KC_NO`.
    None,
    /// `KC_TRNS`.
    Transparent,
    /// A plain key from the table (letters, media, QMK functions…).
    Basic,
    /// A key with modifiers held (`LCTL(KC_A)`), mod-tap or one-shot mod.
    Modified,
    /// Changes layers (`MO`, `TG`, `TO`, `LT`, …).
    Layer,
    /// Tap dance.
    TapDance,
    /// Not decoded: only the hexadecimal value is known.
    Unknown,
}

/// A decoded keycode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keycode {
    pub code: u16,
    /// QMK name or expression, as in a `keymap.c`: `KC_A`, `LT(1, KC_SPC)`,
    /// `0x7E45` when unknown.
    pub name: String,
    /// Short key-cap label, lines separated by `\n`: `A`, `SPC\nLT 1`.
    pub label: String,
    pub kind: Kind,
    /// Layer this key switches to, for layer keys.
    pub layer: Option<u8>,
}

impl Keycode {
    /// `0x0004`.
    #[must_use]
    pub fn hex(&self) -> String {
        format!("0x{:04X}", self.code)
    }
}

/// Table entry of a plain keycode: `(code, name, shortest alias, label)`.
#[must_use]
pub fn lookup(code: u16) -> Option<(u16, &'static str, &'static str, &'static str)> {
    KEYCODES
        .binary_search_by_key(&code, |e| e.0)
        .ok()
        .map(|i| KEYCODES[i])
}

/// The code of a QMK name or alias (`KC_A`, `KC_TRNS`), table entries only.
#[must_use]
pub fn from_name(name: &str) -> Option<u16> {
    KEYCODES
        .iter()
        .find(|e| e.1 == name || e.2 == name)
        .map(|e| e.0)
}

/// Short label of a table entry: QMK's own label when it is short, else the
/// shortest alias without its `KC_`/`QK_` prefix.
fn short_label(entry: (u16, &str, &str, &str)) -> String {
    let (_, _, short, label) = entry;
    if !label.is_empty() && label.chars().count() <= 5 {
        return label.to_owned();
    }
    short
        .strip_prefix("KC_")
        .or_else(|| short.strip_prefix("QK_"))
        .unwrap_or(short)
        .to_owned()
}

fn basic(code: u16) -> (String, String) {
    match lookup(code) {
        Some(e) => (e.2.to_owned(), short_label(e)),
        None => (format!("0x{code:04X}"), format!("{code:04X}")),
    }
}

/// QMK names of the 5-bit modifier field (bit 4: right hand).
fn mod_names(mods: u16) -> Vec<&'static str> {
    let right = mods & 0x10 != 0;
    let names = if right {
        ["RCTL", "RSFT", "RALT", "RGUI"]
    } else {
        ["LCTL", "LSFT", "LALT", "LGUI"]
    };
    (0..4)
        .filter(|i| mods & (1 << i) != 0)
        .map(|i| names[i])
        .collect()
}

/// `MOD_LCTL | MOD_LSFT`.
fn mod_mask(mods: u16) -> String {
    let names = mod_names(mods);
    if names.is_empty() {
        return "0".into();
    }
    names
        .iter()
        .map(|n| format!("MOD_{n}"))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Short modifier label: `LCtl+LSft`.
fn mod_label(mods: u16) -> String {
    let names = mod_names(mods);
    if names.is_empty() {
        return "-".into();
    }
    names
        .iter()
        .map(|n| {
            let (side, m) = n.split_at(1);
            let m = match m {
                "CTL" => "Ctl",
                "SFT" => "Sft",
                "ALT" => "Alt",
                _ => "Gui",
            };
            format!("{side}{m}")
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn layer_key(code: u16, base: u16, func: &str) -> Keycode {
    let layer = u8::try_from((code - base) & 0x1F).unwrap_or(0);
    Keycode {
        code,
        name: format!("{func}({layer})"),
        label: format!("{func} {layer}"),
        kind: Kind::Layer,
        layer: Some(layer),
    }
}

/// Decodes a keycode read from the keymap.
#[must_use]
pub fn decode(code: u16) -> Keycode {
    let k = |name: String, label: String, kind: Kind| Keycode {
        code,
        name,
        label,
        kind,
        layer: None,
    };
    if code == KC_NO {
        return k("KC_NO".into(), String::new(), Kind::None);
    }
    if code == KC_TRNS {
        return k("KC_TRNS".into(), "\u{25BD}".into(), Kind::Transparent);
    }
    // Exact table entries win (QK_BOOT, magic keys… live inside ranges).
    if let Some(e) = lookup(code) {
        return k(e.2.to_owned(), short_label(e), Kind::Basic);
    }
    match code {
        range::MODS..=range::MODS_MAX => {
            let mods = (code >> 8) & 0x1F;
            let (key, label) = basic(code & 0xFF);
            // Nested from the outside in: LCTL(LSFT(KC_A)).
            let names = mod_names(mods);
            let mut name: String = names.iter().flat_map(|m| [*m, "("]).collect();
            name += &key;
            name += &")".repeat(names.len());
            k(
                name,
                format!("{label}\n{}", mod_label(mods)),
                Kind::Modified,
            )
        }
        range::MOD_TAP..=range::MOD_TAP_MAX => {
            let mods = (code >> 8) & 0x1F;
            let (key, label) = basic(code & 0xFF);
            let names = mod_names(mods);
            let name = if names.len() == 1 {
                format!("{}_T({key})", names[0])
            } else {
                format!("MT({}, {key})", mod_mask(mods))
            };
            k(
                name,
                format!("{label}\n{}_T", mod_label(mods)),
                Kind::Modified,
            )
        }
        range::LAYER_TAP..=range::LAYER_TAP_MAX => {
            let layer = ((code >> 8) & 0x0F) as u8;
            let (key, label) = basic(code & 0xFF);
            Keycode {
                code,
                name: format!("LT({layer}, {key})"),
                label: format!("{label}\nLT {layer}"),
                kind: Kind::Layer,
                layer: Some(layer),
            }
        }
        range::LAYER_MOD..=range::LAYER_MOD_MAX => {
            let layer = ((code >> 5) & 0x0F) as u8;
            let mods = code & 0x1F;
            Keycode {
                code,
                name: format!("LM({layer}, {})", mod_mask(mods)),
                label: format!("LM {layer}\n{}", mod_label(mods)),
                kind: Kind::Layer,
                layer: Some(layer),
            }
        }
        0x5200..=0x521F => layer_key(code, range::TO, "TO"),
        0x5220..=0x523F => layer_key(code, range::MOMENTARY, "MO"),
        0x5240..=0x525F => layer_key(code, range::DEF_LAYER, "DF"),
        0x5260..=0x527F => layer_key(code, range::TOGGLE_LAYER, "TG"),
        0x5280..=0x529F => layer_key(code, range::ONE_SHOT_LAYER, "OSL"),
        range::ONE_SHOT_MOD..=0x52BF => {
            let mods = code & 0x1F;
            k(
                format!("OSM({})", mod_mask(mods)),
                format!("OSM\n{}", mod_label(mods)),
                Kind::Modified,
            )
        }
        0x52C0..=0x52DF => layer_key(code, range::LAYER_TAP_TOGGLE, "TT"),
        range::PERSISTENT_DEF_LAYER..=range::PERSISTENT_DEF_LAYER_MAX => {
            layer_key(code, range::PERSISTENT_DEF_LAYER, "PDF")
        }
        range::TAP_DANCE..=range::TAP_DANCE_MAX => {
            let n = code & 0xFF;
            k(format!("TD({n})"), format!("TD {n}"), Kind::TapDance)
        }
        _ => k(
            format!("0x{code:04X}"),
            format!("{code:04X}"),
            Kind::Unknown,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_complete() {
        assert!(KEYCODES.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(QMK_KEYCODES_VERSION, "0.0.7");
        assert_eq!(from_name("KC_A"), Some(0x0004));
        assert_eq!(from_name("KC_TRNS"), Some(KC_TRNS));
        assert_eq!(from_name("QK_BOOT"), Some(0x7C00));
    }

    #[test]
    fn plain_keys() {
        let a = decode(0x0004);
        assert_eq!(
            (a.name.as_str(), a.label.as_str(), a.kind),
            ("KC_A", "A", Kind::Basic)
        );
        assert_eq!(decode(0x001E).label, "1");
        // Long QMK labels fall back to the short alias.
        assert_eq!(decode(0x004C).name, "KC_DEL");
        assert_eq!(decode(0x004C).label, "DEL");
        assert_eq!(decode(0x0052).label, "Up");
        assert_eq!(decode(0x7C00).name, "QK_BOOT");
        assert_eq!(decode(KC_NO).kind, Kind::None);
        assert_eq!(decode(KC_NO).label, "");
        assert_eq!(decode(KC_TRNS).name, "KC_TRNS");
        assert_eq!(decode(KC_TRNS).kind, Kind::Transparent);
    }

    #[test]
    fn layer_keys() {
        // quantum_keycodes.h: MO(layer) = QK_MOMENTARY | (layer & 0x1F).
        let mo = decode(0x5221);
        assert_eq!((mo.name.as_str(), mo.label.as_str()), ("MO(1)", "MO 1"));
        assert_eq!((mo.kind, mo.layer), (Kind::Layer, Some(1)));
        assert_eq!(decode(0x5262).name, "TG(2)");
        assert_eq!(decode(0x5203).name, "TO(3)");
        assert_eq!(decode(0x5240).name, "DF(0)");
        assert_eq!(decode(0x5281).name, "OSL(1)");
        assert_eq!(decode(0x52C1).name, "TT(1)");
        assert_eq!(decode(0x52E1).name, "PDF(1)");
        // LT(layer, kc) = QK_LAYER_TAP | ((layer & 0xF) << 8) | (kc & 0xFF).
        let lt = decode(0x412C);
        assert_eq!(lt.name, "LT(1, KC_SPC)");
        assert_eq!(lt.label, "SPC\nLT 1");
        assert_eq!(lt.layer, Some(1));
        // LM(layer, mod) = QK_LAYER_MOD | ((layer & 0xF) << 5) | (mod & 0x1F).
        let lm = decode(0x5000 | (2 << 5) | 0x02);
        assert_eq!(lm.name, "LM(2, MOD_LSFT)");
        assert_eq!(lm.layer, Some(2));
    }

    #[test]
    fn modifiers() {
        // LCTL(kc) = QK_LCTL (0x0100) | kc.
        let c = decode(0x0104);
        assert_eq!(c.name, "LCTL(KC_A)");
        assert_eq!(c.label, "A\nLCtl");
        assert_eq!(c.kind, Kind::Modified);
        // LCTL | LSFT.
        assert_eq!(decode(0x0304).name, "LCTL(LSFT(KC_A))");
        // Right Alt: 0x10 | 0x04.
        assert_eq!(decode(0x1404).name, "RALT(KC_A)");
        // MT(mod, kc) = QK_MOD_TAP | ((mod & 0x1F) << 8) | (kc & 0xFF).
        assert_eq!(decode(0x2129).name, "LCTL_T(KC_ESC)");
        assert_eq!(decode(0x2329).name, "MT(MOD_LCTL | MOD_LSFT, KC_ESC)");
        assert_eq!(decode(0x52A2).name, "OSM(MOD_LSFT)");
    }

    #[test]
    fn tap_dance_and_unknown() {
        assert_eq!(decode(0x5703).name, "TD(3)");
        let u = decode(0x9ABC);
        assert_eq!((u.name.as_str(), u.kind), ("0x9ABC", Kind::Unknown));
        assert_eq!(u.hex(), "0x9ABC");
        assert_eq!(decode(0x0104).hex(), "0x0104");
    }
}
