// SPDX-License-Identifier: GPL-2.0-or-later

//! Capability detection: the app shows only the sections a device supports.
//!
//! - VIA/Vial present → Keymap section;
//! - `keebscreen` firmware module present → Display section.
//!
//! A Vial keyboard without a display is a fully supported device.
//!
//! The probe is **read-only** and sans-IO: [`probe_requests`] lists what to
//! send, each backend (hidapi, WebHID) sends it and waits for a report that
//! [`ProbeRequest::matches`], then feeds it to [`Capabilities::record`].

use crate::display::{self, DisplayInfo, InfoResponse};
use crate::transport::Report;
use crate::via::{self, VialKeyboardId};

/// Which question a probe request asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeKind {
    ViaProtocol,
    VialKeyboardId,
    LayerCount,
    DisplayInfo,
}

/// One read-only request of the capability probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeRequest {
    pub kind: ProbeKind,
    pub report: Report,
}

impl ProbeRequest {
    /// Whether `resp` is the answer to this request (other programs may
    /// share the interface, and stale reports may be queued).
    #[must_use]
    pub fn matches(&self, resp: &Report) -> bool {
        match self.kind {
            ProbeKind::ViaProtocol => via::is_protocol_version_response(resp),
            // Vial overwrites the whole report, nothing to match on.
            ProbeKind::VialKeyboardId => true,
            ProbeKind::LayerCount => {
                resp[0] == via::keymap::via_id::GET_LAYER_COUNT
                    || resp[0] == via::command::UNHANDLED
            }
            ProbeKind::DisplayInfo => display::is_get_info_response(
                resp,
                self.report[display::offset::CHANNEL],
                self.report[display::offset::SEQ],
            ),
        }
    }
}

/// The requests of a capability probe, in the order to send them.
#[must_use]
pub fn probe_requests(display_channel: u8, seq: u8) -> Vec<ProbeRequest> {
    vec![
        ProbeRequest {
            kind: ProbeKind::ViaProtocol,
            report: via::protocol_version_request(),
        },
        ProbeRequest {
            kind: ProbeKind::VialKeyboardId,
            report: via::vial_keyboard_id_request(),
        },
        ProbeRequest {
            kind: ProbeKind::LayerCount,
            report: via::keymap::layer_count_request(),
        },
        ProbeRequest {
            kind: ProbeKind::DisplayInfo,
            report: display::get_info_request(display_channel, seq),
        },
    ]
}

/// State of the `keebscreen` firmware module.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DisplayStatus {
    /// Not probed yet, or the device didn't answer in time.
    #[default]
    Unknown,
    NotInstalled,
    Installed(DisplayInfo),
    /// The module answered `GET_INFO` with this error status.
    Error(u8),
}

/// What a connected keyboard can do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// VIA protocol version, if the device answered `GET_PROTOCOL_VERSION`.
    pub via_protocol: Option<u16>,
    /// Vial protocol version and UID, if the device answered `FE 00`.
    pub vial: Option<VialKeyboardId>,
    /// The USB serial is vial-qmk's `vial:f64c2b3c` (native only; WebHID
    /// doesn't expose serial numbers).
    pub vial_serial: bool,
    /// Dynamic keymap layers (VIA `get_layer_count`).
    pub layer_count: Option<u8>,
    pub display: DisplayStatus,
}

impl Capabilities {
    /// Records the answer to `kind`; `None` means no answer before the timeout.
    pub fn record(&mut self, kind: ProbeKind, resp: Option<&Report>) {
        let Some(resp) = resp else { return };
        match kind {
            ProbeKind::ViaProtocol => self.via_protocol = via::parse_protocol_version(resp),
            ProbeKind::VialKeyboardId => self.vial = via::parse_vial_keyboard_id(resp),
            ProbeKind::LayerCount => {
                self.layer_count = (resp[0] == via::keymap::via_id::GET_LAYER_COUNT && resp[1] > 0)
                    .then_some(resp[1]);
            }
            ProbeKind::DisplayInfo => {
                self.display = match display::parse_get_info(resp) {
                    InfoResponse::Info(info) => DisplayStatus::Installed(info),
                    InfoResponse::Error(code) => DisplayStatus::Error(code),
                    InfoResponse::NotInstalled => DisplayStatus::NotInstalled,
                }
            }
        }
    }

    /// Notes whether the USB serial number is the Vial magic.
    pub fn record_serial(&mut self, serial: Option<&str>) {
        self.vial_serial = serial == Some(via::VIAL_SERIAL_MAGIC);
    }

    /// Whether the Keymap section can read this keyboard: VIA answers and
    /// Vial carries the definition (a plain VIA keyboard doesn't).
    #[must_use]
    pub fn has_keymap(&self) -> bool {
        self.via_protocol.is_some() && self.vial.is_some()
    }

    /// Whether the Display section is available.
    #[must_use]
    pub fn has_display(&self) -> bool {
        matches!(self.display, DisplayStatus::Installed(_))
    }
}

/// Runs the whole probe over a blocking [`Transport`](crate::transport::Transport).
#[cfg(not(target_arch = "wasm32"))]
pub fn probe_blocking(
    transport: &mut impl crate::transport::Transport,
    timeout: std::time::Duration,
) -> crate::Result<Capabilities> {
    use std::time::Instant;

    let mut caps = Capabilities::default();
    for req in probe_requests(display::DEFAULT_CHANNEL, 1) {
        transport.write(&req.report)?;
        let deadline = Instant::now() + timeout;
        let mut answer = None;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match transport.read(left)? {
                Some(resp) if req.matches(&resp) => {
                    answer = Some(resp);
                    break;
                }
                Some(_) => {}
                None => break,
            }
        }
        caps.record(req.kind, answer.as_ref());
    }
    Ok(caps)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::time::Duration;

    use super::*;
    use crate::transport::{REPORT_SIZE, Transport};

    /// Fake vial-qmk `khor_mtt`: VIA 9, Vial 6, no display module.
    struct FakeVial {
        pending: VecDeque<Report>,
    }

    impl Transport for FakeVial {
        fn write(&mut self, report: &Report) -> crate::Result<()> {
            let mut resp = *report;
            match report[0] {
                0x01 => resp[1..3].copy_from_slice(&[0x00, 0x09]),
                0x11 => resp[1] = 4,
                0xFE => {
                    resp = [0; REPORT_SIZE];
                    resp[0] = 6;
                    resp[4..12].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
                }
                _ => resp[0] = 0xFF,
            }
            self.pending.push_back(resp);
            Ok(())
        }

        fn read(&mut self, _timeout: Duration) -> crate::Result<Option<Report>> {
            Ok(self.pending.pop_front())
        }
    }

    #[test]
    fn probes_a_vial_board_without_display() {
        let mut dev = FakeVial {
            pending: VecDeque::new(),
        };
        let mut caps = probe_blocking(&mut dev, Duration::from_millis(10)).unwrap();
        caps.record_serial(Some("vial:f64c2b3c"));
        assert_eq!(caps.via_protocol, Some(9));
        assert_eq!(caps.vial.map(|v| v.protocol), Some(6));
        assert!(caps.vial_serial);
        assert_eq!(caps.layer_count, Some(4));
        assert_eq!(caps.display, DisplayStatus::NotInstalled);
        assert!(caps.has_keymap());
        assert!(!caps.has_display());
    }

    #[test]
    fn silent_device_stays_unknown() {
        let mut caps = Capabilities::default();
        for req in probe_requests(display::DEFAULT_CHANNEL, 1) {
            caps.record(req.kind, None);
        }
        assert_eq!(caps, Capabilities::default());
    }
}
