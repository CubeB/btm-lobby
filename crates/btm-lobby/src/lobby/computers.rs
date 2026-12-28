//! Which AI plays a computer's seat: btm's own, or one that a mod of the room offers
//! (docs/DESIGN.md 7.15).

use std::collections::HashMap;
use std::fmt;

use lobby_core::mods::{Digest, RoomMod};
use lobby_core::protocol::SeatComputer;
use lobby_core::text::clean_text;

use super::{Effect, HostPhase, Lobby, Session};

/// An AI to choose for a computer's seat, and how it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerChoice {
    /// `None` is btm's own.
    pub computer: Option<SeatComputer>,
    pub label: String,
}

impl fmt::Display for ComputerChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

impl Lobby {
    /// The AIs of the room's mods, in load order, with their titles. Only a mod's manifest names
    /// them, so those of a mod that isn't installed are left out.
    fn offered_computers(&self) -> Vec<(SeatComputer, String)> {
        let mods = self.room_mods().unwrap_or_default().iter();
        let installed = mods.filter_map(|m| self.installed_mod(&m.digest));
        installed
            .flat_map(|m| {
                m.manifest.computers.iter().map(|c| {
                    let computer = SeatComputer {
                        digest: m.digest,
                        name: c.name.clone(),
                    };
                    let title = clean_text(&c.title, 64);
                    let title = if title.is_empty() {
                        c.name.clone()
                    } else {
                        title
                    };
                    (computer, title)
                })
            })
            .collect()
    }

    /// How a computer's seat is shown.
    pub(super) fn computer_label(&self, computer: Option<&SeatComputer>) -> String {
        self.label_among(&self.offered_computers(), computer)
    }

    fn label_among(
        &self,
        offered: &[(SeatComputer, String)],
        computer: Option<&SeatComputer>,
    ) -> String {
        let Some(computer) = computer else {
            let own = if self.has_modded_computers() {
                "Computer (mod)"
            } else {
                "Computer"
            };
            return own.into();
        };
        let Some((_, title)) = offered.iter().find(|(c, _)| c == computer) else {
            return computer.name.clone();
        };
        let is_same = |t: &str| t.eq_ignore_ascii_case(title);
        let is_repeated = offered.iter().filter(|(_, t)| is_same(t)).count() > 1;
        if is_repeated || is_same("Computer") || is_same("Computer (mod)") {
            let of = self.mod_label(&computer.digest).name;
            return format!("{title} ({of}: {})", computer.name);
        }
        title.clone()
    }

    /// The AIs the host can choose from for a computer's seat; none when there is only btm's own.
    pub fn computer_choices(&self) -> Vec<ComputerChoice> {
        let Session::Host(h) = &self.session else {
            return Vec::new();
        };
        let takes = self.mod_support().is_some_and(|btm| btm.takes_computers());
        let offered = self.offered_computers();
        if h.phase != HostPhase::Open || !takes || offered.is_empty() {
            return Vec::new();
        }
        std::iter::once(None)
            .chain(offered.iter().map(|(c, _)| Some(c)))
            .map(|computer| ComputerChoice {
                computer: computer.cloned(),
                label: self.label_among(&offered, computer),
            })
            .collect()
    }

    pub(super) fn set_computer(&mut self, slot: u8, computer: Option<SeatComputer>) -> Vec<Effect> {
        if !self
            .computer_choices()
            .iter()
            .any(|c| c.computer == computer)
        {
            return Vec::new();
        }
        self.with_room(|r| r.set_computer(slot, computer))
    }

    /// For the AIs of seats whose mod isn't in `mods`, the version of it that is there and has an
    /// AI of the same name.
    pub(super) fn newer_computers(&self, mods: &[RoomMod]) -> HashMap<SeatComputer, Digest> {
        let chosen = self.seats().iter().filter_map(|s| s.computer.as_ref());
        chosen
            .filter(|c| !mods.iter().any(|m| m.digest == c.digest))
            .filter_map(|c| {
                let versions = self.with_versions(&c.digest);
                let has_it = |m: &&RoomMod| {
                    versions.contains(&m.digest)
                        && self
                            .installed_mod(&m.digest)
                            .is_some_and(|i| i.manifest.computers.iter().any(|o| o.name == c.name))
                };
                let new = mods.iter().find(has_it)?;
                Some((c.clone(), new.digest))
            })
            .collect()
    }
}
