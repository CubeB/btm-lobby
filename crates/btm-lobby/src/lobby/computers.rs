//! Which AI plays a computer's seat: btm's own, or one that a mod of the room offers
//! (docs/DESIGN.md 7.15).

use std::collections::HashMap;
use std::fmt;

use lobby_core::mods::{Digest, RoomMod};
use lobby_core::protocol::SeatComputer;
use lobby_core::text::clean_text;

use super::{Effect, HostPhase, Lobby, Session};

/// btm's own AI, without and with a mod that changes it.
const OWN_LABELS: [&str; 2] = ["Computer", "Computer (mod)"];
/// The mod's name, its version, its digest.
const MOST_DETAILS: u8 = 3;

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
        let Some(computer) = computer else {
            return self.own_label().into();
        };
        let mut labels = self.computer_labels().into_iter();
        let label = labels.find(|(c, _)| c == computer).map(|(_, l)| l);
        label.unwrap_or_else(|| computer.name.clone())
    }

    fn own_label(&self) -> &'static str {
        if self.has_modded_computers() {
            OWN_LABELS[1]
        } else {
            OWN_LABELS[0]
        }
    }

    /// The offered AIs, then those of seats whose mod isn't installed, each with a label that no
    /// other has.
    fn computer_labels(&self) -> Vec<(SeatComputer, String)> {
        let mut all = self.offered_computers();
        for c in self.seats().iter().filter_map(|s| s.computer.as_ref()) {
            if !all.iter().any(|(o, _)| o == c) {
                all.push((c.clone(), c.name.clone()));
            }
        }
        // a title can be made to look like the longer label of another AI, so all are compared
        // again after each change
        let mut details = vec![0; all.len()];
        loop {
            let labels: Vec<String> = all
                .iter()
                .zip(&details)
                .map(|((c, title), n)| self.detailed_label(c, title, *n))
                .collect();
            let mut uses: HashMap<String, usize> =
                OWN_LABELS.map(|l| (l.to_ascii_lowercase(), 1)).into();
            for l in &labels {
                *uses.entry(l.to_ascii_lowercase()).or_default() += 1;
            }
            let mut is_done = true;
            for (n, l) in details.iter_mut().zip(&labels) {
                if *n < MOST_DETAILS && uses[&l.to_ascii_lowercase()] > 1 {
                    *n += 1;
                    is_done = false;
                }
            }
            if is_done {
                return all.into_iter().map(|(c, _)| c).zip(labels).collect();
            }
        }
    }

    fn detailed_label(&self, c: &SeatComputer, title: &str, details: u8) -> String {
        if details == 0 {
            return title.into();
        }
        let of = self.mod_label(&c.digest);
        let mut words = vec![of.name];
        if details > 1 && !of.version.is_empty() {
            words.push(of.version);
        }
        if details == MOST_DETAILS {
            // first, as the host's list cuts off the end of a long label
            words.insert(0, c.digest.short());
        }
        format!("{title} ({}: {})", words.join(" "), c.name)
    }

    /// The AIs the host can choose from for a computer's seat; none when there is only btm's own.
    pub fn computer_choices(&self) -> Vec<ComputerChoice> {
        let Session::Host(h) = &self.session else {
            return Vec::new();
        };
        let takes = self.mod_support().is_some_and(|btm| btm.takes_computers());
        let offered = self.offered_computers().len();
        if h.phase != HostPhase::Open || !takes || offered == 0 {
            return Vec::new();
        }
        let own = ComputerChoice {
            computer: None,
            label: self.own_label().into(),
        };
        let of_mods = self.computer_labels().into_iter().take(offered);
        std::iter::once(own)
            .chain(of_mods.map(|(c, label)| ComputerChoice {
                computer: Some(c),
                label,
            }))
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
