//! Newer releases of btm, which the player is told of (docs/DESIGN.md 6).

use std::sync::Arc;

use super::{BtmState, Effect, Lobby, ReleaseOption};
use crate::builds::{Release, is_older_tag};

/// Seconds between two looks at btm's releases page.
const AGAIN_EVERY: u64 = 60 * 60;
/// The same after GitHub couldn't be asked.
const RETRY_AFTER: u64 = 10 * 60;

/// What the lobby knows about newer releases of btm.
#[derive(Debug, Default)]
pub(super) struct BtmNews {
    /// GitHub's last answer. Apart from `Lobby::releases`, so that a look nobody asked for
    /// doesn't disturb an open form.
    listed: Option<Arc<Vec<Release>>>,
    again_at: u64,
    /// The release last told of, or the newest one at the first answer.
    told: Option<String>,
}

impl Lobby {
    /// Whether the lobby would pick this release by itself.
    fn is_shown(&self, is_prerelease: bool) -> bool {
        !is_prerelease || self.settings.show_prereleases
    }

    /// The release to tell the player of, and the newest one they have: it is newer than all they
    /// keep, and one the lobby would pick by itself.
    pub fn newer_btm(&self) -> Option<(&Release, &str)> {
        if !self.settings.check_btm {
            return None;
        }
        let listed = self.btm_news.listed.as_ref()?;
        let options = self.options_among(listed);
        let mine = options.iter().position(|o| o.installed)?;
        // a fix of an older line can come out after the one kept
        let is_older = |id: &str| self.installed.iter().any(|i| is_older_tag(id, &i.id));
        let picked = |o: &&ReleaseOption| self.is_shown(o.prerelease) && !is_older(&o.id);
        let newest = options[..mine].iter().find(picked)?;
        let release = listed.iter().find(|r| r.id == newest.id)?;
        let mine = self.installed.iter().find(|i| i.id == options[mine].id)?;
        Some((release, &mine.id))
    }

    pub(super) fn tick_btm_news(&mut self) -> Option<Effect> {
        let is_due = self.now >= self.btm_news.again_at;
        // with none kept, hosting or joining gets the right one anyway
        let is_wanted = self.settings.check_btm && !self.installed.is_empty();
        if !is_due || !is_wanted || self.btm != BtmState::Idle {
            return None;
        }
        self.btm_news.again_at = self.now + AGAIN_EVERY;
        Some(Effect::LookForBtm)
    }

    /// GitHub listed btm's releases, whoever asked. Tells the player of one that came out since
    /// the first time; the window shows what was out before.
    pub(super) fn learn_btm(&mut self, list: Arc<Vec<Release>>) -> Option<Effect> {
        self.btm_news.again_at = self.now + AGAIN_EVERY;
        let is_first = self.btm_news.listed.is_none();
        self.btm_news.listed = Some(list.clone());
        if is_first {
            let mut out = list.iter().filter(|r| r.asset.is_some());
            let newest = out.find(|r| self.is_shown(r.prerelease));
            self.btm_news.told = newest.map(|r| r.id.clone());
            return None;
        }
        let id = self.newer_btm()?.0.id.clone();
        // who is playing is told at the first answer after the match
        if self.btm != BtmState::Idle || self.btm_news.told.as_ref() == Some(&id) {
            return None;
        }
        let says = self.notify_btm(&id);
        self.btm_news.told = Some(id);
        says
    }

    pub(super) fn looked_for_btm(
        &mut self,
        result: Result<Arc<Vec<Release>>, String>,
    ) -> Option<Effect> {
        match result {
            Ok(list) => self.learn_btm(list),
            Err(_) => {
                self.btm_news.again_at = self.now + RETRY_AFTER;
                None
            }
        }
    }
}
