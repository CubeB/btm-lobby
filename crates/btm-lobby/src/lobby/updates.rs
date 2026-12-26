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
    /// The versions of it that are installed.
    installed: Vec<Digest>,
}

/// What the lobby knows about newer versions.
#[derive(Debug, Default)]
pub(super) struct Updates {
    /// The mods asked about in this round.
    asked: HashSet<ModKey>,
    /// Those whose publisher was asked for in this round.
    asked_who: HashSet<Digest>,
    /// Those of both that got no answer, or not a whole one, to ask about at `retry_at`.
    failed: HashSet<ModKey>,
    failed_who: HashSet<Digest>,
    retry_at: Option<u64>,
    /// How many times in a row something failed.
    tries: u32,
    /// When the next round starts; 0 before the first.
    again_at: u64,
    /// The mods whose publishers every connected relay has told, so that there are no others.
    all_known: HashSet<Digest>,
    listings: Vec<ModListing>,
    pub(super) versions: Vec<ModVersion>,
    found: Vec<ModUpdate>,
    /// The update each mod had at the last answer about it, so that the desktop is told only of
    /// those that came out since. The window shows the others from its start.
    told: HashMap<ModKey, Option<Digest>>,
}

impl Updates {
    /// Whether an answer about who publishes this mod is still to come.
    pub(super) fn is_asking(&self, d: &Digest) -> bool {
        self.asked_who.contains(d) && !self.failed_who.contains(d)
    }

    fn learn(&mut self, versions: Vec<ModVersion>) {
        let known: HashSet<_> = self.versions.iter().map(|v| v.id).collect();
        let new = versions.into_iter().filter(|v| !known.contains(&v.id));
        self.versions.extend(new);
    }

    /// Something failed: it is asked for again, each time after twice as long.
    fn retry(&mut self, now: u64) {
        let wait = RETRY_AFTER << self.tries.min(4);
        self.retry_at = Some(now + wait.min(AGAIN_EVERY));
        self.tries += 1;
    }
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
        let Credit::One(id) = credit(d, None, &same, &self.me, |pk| self.is_following(pk)) else {
            return None;
        };
        let v = self.known_versions().find(|v| v.id == id)?;
        (self.follows_author(&v.author) || self.updates.all_known.contains(d)).then_some(v)
    }

    /// Starts a round, in which every mod can be asked about again.
    pub(super) fn restart_updates(&mut self) {
        let u = &mut self.updates;
        u.asked.clear();
        u.asked_who.clear();
        u.failed.clear();
        u.failed_who.clear();
        u.retry_at = None;
        u.again_at = self.now + AGAIN_EVERY;
        if self.dms.follows_known {
            u.tries = 0;
        }
    }

    /// Asks for the newest version of the installed mods, and first for who publishes those it
    /// isn't known of. Each is asked about once in a round.
    pub(super) fn ask_updates(&mut self) -> Vec<Effect> {
        let online = matches!(self.connection, Connection::Online(_));
        // whose mod it is depends on whom the player follows
        if !online || !self.dms.follows_known || !self.has_scanned_mods() {
            return Vec::new();
        }
        let (mut mods, mut unknown) = (Vec::new(), Vec::new());
        for d in self.installed_mods().into_iter().map(|l| l.digest) {
            match self.installed_as(&d) {
                Some(v) => mods.extend(key_of(v)),
                None => unknown.push(d),
            }
        }
        mods.retain(|k| self.updates.asked.insert(k.clone()));
        unknown.retain(|d| self.updates.asked_who.insert(*d));
        let mut fx = Vec::new();
        if !unknown.is_empty() {
            fx.push(Effect::Mods(ModEffect::Publishers {
                digests: unknown,
                followed: self.followed_authors(),
            }));
        }
        if !mods.is_empty() {
            fx.push(Effect::Mods(ModEffect::Updates(mods)));
        }
        fx
    }

    pub(super) fn tick_updates(&mut self) -> Vec<Effect> {
        let u = &mut self.updates;
        if u.again_at == 0 {
            return Vec::new();
        }
        if self.now >= u.again_at {
            self.restart_updates();
        } else if u.retry_at.is_some_and(|at| self.now >= at) {
            u.retry_at = None;
            for k in u.failed.drain() {
                u.asked.remove(&k);
            }
            for d in u.failed_who.drain() {
                u.asked_who.remove(&d);
            }
        } else {
            return Vec::new();
        }
        if !matches!(self.connection, Connection::Online(_)) {
            Vec::new()
        } else if self.dms.follows_known {
            self.ask_updates()
        } else {
            vec![Effect::FetchFollows]
        }
    }

    /// The follow list, which all of this waits for, couldn't be read. The player is told the
    /// first time only.
    pub(super) fn follows_failed(&mut self, why: &str) -> Vec<Effect> {
        let is_first = self.dms.follows_known || self.updates.tries == 0;
        if !self.dms.follows_known {
            self.updates.retry(self.now);
        }
        if !is_first {
            return Vec::new();
        }
        self.fail(&format!("Could not read your follows: {why}"))
    }

    /// Who publishes these installed mods, and whether the relays told all they know.
    pub(super) fn got_publishers(
        &mut self,
        digests: Vec<Digest>,
        result: Result<(Vec<ModVersion>, bool), String>,
    ) -> Vec<Effect> {
        let Ok((versions, is_whole)) = result else {
            self.updates.failed_who.extend(digests);
            self.updates.retry(self.now);
            return Vec::new();
        };
        self.updates.learn(versions.clone());
        if is_whole {
            self.updates.all_known.extend(&digests);
        } else {
            self.updates.failed_who.extend(&digests);
            self.updates.retry(self.now);
        }
        // of the others a relay that didn't answer may know more
        let known = |d: &Digest| versions.iter().any(|v| v.digest == *d);
        let told = digests.into_iter().filter(|d| is_whole || known(d));
        let told = told.collect();
        self.found_versions(told, versions)
    }

    pub(super) fn got_updates(
        &mut self,
        mods: Vec<ModKey>,
        result: Result<(Vec<ModListing>, Vec<ModVersion>), String>,
    ) -> Vec<Effect> {
        let u = &mut self.updates;
        let Ok((listings, versions)) = result else {
            u.failed.extend(mods);
            u.retry(self.now);
            return Vec::new();
        };
        // a relay that was behind doesn't take back what another said before
        let before = std::mem::take(&mut u.listings);
        u.listings = ModListing::newest(before.into_iter().chain(listings));
        u.learn(versions);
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

    /// When a mod's author first published a version. The same files can be published again
    /// later, to correct the listing or to go back to them.
    fn first_published(&self, key: &ModKey, d: &Digest) -> Option<u64> {
        let of = |v: &&ModVersion| v.digest == *d && key_of(v).as_ref() == Some(key);
        self.known_versions().filter(of).map(|v| v.created_at).min()
    }

    /// Works out again which installed mods have a newer version.
    pub(super) fn settle_updates(&mut self) {
        // by mod, when the newest version here came out, its name and all versions here
        let mut installed: HashMap<ModKey, (u64, String, Vec<Digest>)> = HashMap::new();
        for m in &self.mods.installed {
            let Some(key) = self.installed_as(&m.digest).and_then(key_of) else {
                continue;
            };
            let at = self.first_published(&key, &m.digest).unwrap_or_default();
            let (newest, name, all) = installed.entry(key).or_default();
            all.push(m.digest);
            if name.is_empty() || at > *newest {
                (*newest, *name) = (at, clean_text(&m.manifest.name, 64));
            }
        }
        let u = &self.updates;
        let rows = self.rows_of(&u.listings, &u.versions, |_| true).into_iter();
        let found = rows.filter_map(|mut row| {
            let key = row.key.as_ref()?;
            let (at, name, all) = installed.get(key)?;
            // the author may have gone back to an older one, or the relays be behind
            let is_newer = self.first_published(key, &row.label.digest)? > *at;
            let is_here = self.installed_mod(&row.label.digest).is_some();
            (is_newer && !is_here).then(|| {
                row.offer = Offer::Update;
                ModUpdate {
                    name: name.clone(),
                    row,
                    installed: all.clone(),
                }
            })
        });
        let mut found: Vec<ModUpdate> = found.collect();
        found.sort_by_key(|u| u.name.to_lowercase());
        self.updates.found = found;
    }

    /// The rows of the installed mods, with the newer version, to update to, in place of each
    /// that has one, and those first.
    pub(super) fn with_updates(&self, mut rows: Vec<ModRow>) -> Vec<ModRow> {
        for u in &self.updates.found {
            let is_it = |r: &ModRow| r.key == u.row.key;
            // who published it first, which a row says, can be another than whose updates count
            let has_it = |r: &ModRow| r.copies.iter().any(|d| u.installed.contains(d));
            let at = rows.iter().position(is_it);
            match at.or_else(|| rows.iter().position(has_it)) {
                Some(at) => rows[at] = u.row.clone(),
                None => rows.push(u.row.clone()),
            }
        }
        rows.sort_by_key(|r| r.offer != Offer::Update);
        rows
    }
}
