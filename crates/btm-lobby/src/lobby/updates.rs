//! Newer versions of the installed mods, which the player is told of (docs/DESIGN.md 7.5).

use std::collections::{HashMap, HashSet};

use lobby_core::marks::ModKey;
use lobby_core::mods::{Digest, ModListing, ModVersion};
use lobby_core::text::clean_text;

use super::mods::{ModEffect, ModRow, Offer};
use super::{Connection, Effect, Lobby};
use crate::packs::{Credit, credit};

/// Seconds between two rounds of asking about every installed mod.
const AGAIN_EVERY: u64 = 60 * 60;
/// The same after no relay answered.
const RETRY_AFTER: u64 = 5 * 60;

/// An installed mod whose publisher has a newer version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModUpdate {
    /// What the installed version calls itself, as the player knows it by that.
    pub name: String,
    /// The newer version, as a list shows it.
    pub row: ModRow,
}

/// What the lobby knows about newer versions.
#[derive(Debug, Default)]
pub(super) struct Updates {
    /// The mods asked about in this round.
    asked: HashSet<ModKey>,
    /// Those whose publisher was asked for in this round.
    asked_who: HashSet<Digest>,
    /// When the next round starts; 0 before the first.
    again_at: u64,
    listings: Vec<ModListing>,
    pub(super) versions: Vec<ModVersion>,
    found: Vec<ModUpdate>,
    /// The update each mod had at the last answer about it, so that the desktop is told only of
    /// those that came out since. The window shows the others from its start.
    told: HashMap<ModKey, Option<Digest>>,
}

fn key_of(v: &ModVersion) -> Option<ModKey> {
    Some(ModKey {
        author: v.author,
        id: v.mod_id.clone()?,
    })
}

impl Lobby {
    /// The installed mods that have a newer version, by name.
    pub fn mod_updates(&self) -> &[ModUpdate] {
        &self.updates.found
    }

    /// The version an installed mod is, by the key that publishes it. Anyone can publish the mod
    /// of another, and then an "update" of it, so this is `None` when several strangers do, or
    /// may do.
    fn installed_as(&self, d: &Digest) -> Option<&ModVersion> {
        let same = self.known_versions().filter(|v| v.digest == *d);
        let same: Vec<ModVersion> = same.cloned().collect();
        let taken = self.packs.origins.get(d);
        let Credit::One(id) = credit(d, taken, &same, &self.me, |pk| self.is_following(pk)) else {
            return None;
        };
        let v = self.known_versions().find(|v| v.id == id)?;
        // a list may show one stranger's and lack the others'
        let is_all = taken == Some(&id) || self.mods.found.contains_key(d);
        (is_all || self.follows_author(&v.author)).then_some(v)
    }

    /// Lets every mod be asked about again.
    pub(super) fn restart_updates(&mut self) {
        self.updates.asked.clear();
        self.updates.asked_who.clear();
    }

    /// Asks for the newest version of the installed mods, and first for who publishes those it
    /// isn't known of. Each is asked about once in a round.
    pub(super) fn ask_updates(&mut self) -> Vec<Effect> {
        let online = matches!(self.connection, Connection::Online(_));
        // whose mod it is depends on whom the player follows
        if !online || !self.dms.follows_known || !self.has_scanned_mods() {
            return Vec::new();
        }
        if self.updates.again_at == 0 {
            self.updates.again_at = self.now + AGAIN_EVERY;
        }
        let (mut mods, mut unknown) = (Vec::new(), Vec::new());
        for d in self.installed_mods().into_iter().map(|l| l.digest) {
            match self.installed_as(&d) {
                Some(v) => mods.extend(key_of(v)),
                None if !self.mods.found.contains_key(&d) => unknown.push(d),
                None => {}
            }
        }
        mods.retain(|k| self.updates.asked.insert(k.clone()));
        unknown.retain(|d| self.updates.asked_who.insert(*d));
        let mut fx: Vec<Effect> = self.find(unknown).into_iter().collect();
        if !mods.is_empty() {
            fx.push(Effect::Mods(ModEffect::Updates(mods)));
        }
        fx
    }

    pub(super) fn tick_updates(&mut self) -> Vec<Effect> {
        if self.updates.again_at == 0 || self.now < self.updates.again_at {
            return Vec::new();
        }
        self.updates.again_at = self.now + AGAIN_EVERY;
        self.restart_updates();
        self.ask_updates()
    }

    pub(super) fn got_updates(
        &mut self,
        mods: Vec<ModKey>,
        result: Result<(Vec<ModListing>, Vec<ModVersion>), String>,
    ) -> Vec<Effect> {
        let u = &mut self.updates;
        let Ok((listings, versions)) = result else {
            u.asked.retain(|k| !mods.contains(k));
            u.again_at = u.again_at.min(self.now + RETRY_AFTER);
            return Vec::new();
        };
        // a relay that was behind doesn't take back what another said before
        let before = std::mem::take(&mut u.listings);
        u.listings = ModListing::newest(before.into_iter().chain(listings));
        let known: HashSet<_> = u.versions.iter().map(|v| v.id).collect();
        let new = versions.into_iter().filter(|v| !known.contains(&v.id));
        u.versions.extend(new);
        self.settle_updates();

        let mut came = Vec::new();
        for k in mods {
            let mut found = self.updates.found.iter();
            let update = found.find(|u| u.row.key.as_ref() == Some(&k));
            let now = update.map(|u| u.row.label.digest);
            let name = update.map(|u| u.name.clone());
            let before = self.updates.told.insert(k, now);
            if now.is_some() && before.is_some_and(|b| b != now) {
                came.extend(name);
            }
        }
        self.notify_updates(&came).into_iter().collect()
    }

    /// Works out again which installed mods have a newer version.
    pub(super) fn settle_updates(&mut self) {
        let mut installed: HashMap<ModKey, (u64, String)> = HashMap::new();
        for m in &self.mods.installed {
            if let Some(v) = self.installed_as(&m.digest)
                && let Some(key) = key_of(v)
                && installed.get(&key).is_none_or(|(at, _)| *at < v.created_at)
            {
                let name = clean_text(&m.manifest.name, 64);
                installed.insert(key, (v.created_at, name));
            }
        }
        let u = &self.updates;
        let rows = self.rows_of(&u.listings, &u.versions, |_| true).into_iter();
        let found = rows.filter(|r| r.offer == Offer::Update).filter_map(|row| {
            let (at, name) = installed.get(row.key.as_ref()?)?;
            let is_it = |v: &&ModVersion| {
                v.digest == row.label.digest && Some(v.author) == row.label.author
            };
            // a listing can be older than a version the player has from a room
            let newer = u.versions.iter().filter(is_it).any(|v| v.created_at > *at);
            newer.then(|| ModUpdate {
                name: name.clone(),
                row,
            })
        });
        let mut found: Vec<ModUpdate> = found.collect();
        found.sort_by_key(|u| u.name.to_lowercase());
        self.updates.found = found;
    }

    /// The row of an installed mod, or that of its newer version, to update to.
    pub(super) fn with_update(&self, row: ModRow) -> ModRow {
        let mut found = self.updates.found.iter();
        let update = found.find(|u| row.key.is_some() && u.row.key == row.key);
        update.map_or(row, |u| u.row.clone())
    }
}
