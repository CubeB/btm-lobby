//! Which files of the mod store had the right digest, kept from run to run so that the lobby
//! doesn't hash the whole store every time it starts (docs/DESIGN.md 7.1).
//!
//! The file only saves work. Losing it, or any doubt about it, means hashing again.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use lobby_core::mods::Digest;

/// In the store's folder; btm reads only `blobs/`.
pub(crate) const NAME: &str = "lobby-checked";
/// The first line. Another one, from a lobby that checks or writes otherwise, voids the file.
const HEADER: &str = "btm-lobby checked 1";
/// Far more than any store needs.
const MAX: u64 = 16 << 20;

/// What a file looked like when its digest was right. Compared for equality only, so a clock that
/// was moved can't make an old check count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    len: u64,
    /// Nanoseconds since 1970.
    modified: u128,
    /// When the file or its metadata last changed, which programs can't set as they can
    /// `modified`. Only Unix says; 0 elsewhere.
    changed: (i64, i64),
}

impl Stamp {
    /// Of a plain file; `None` for anything else, and for a time before 1970.
    pub fn of(path: &Path) -> Option<Self> {
        let m = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            (m.ctime(), m.ctime_nsec())
        };
        #[cfg(not(unix))]
        let changed = (0, 0);
        Some(Self {
            len: m.len(),
            modified: m
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos(),
            changed,
        })
    }

    fn parse(line: &str) -> Option<(Digest, Self)> {
        let mut words = line.split(' ');
        let digest = words.next()?.parse().ok()?;
        let stamp = Self {
            len: words.next()?.parse().ok()?,
            modified: words.next()?.parse().ok()?,
            changed: (words.next()?.parse().ok()?, words.next()?.parse().ok()?),
        };
        words.next().is_none().then_some((digest, stamp))
    }
}

#[derive(Debug, Default)]
struct Known {
    entries: HashMap<Digest, Stamp>,
    /// Differs from the file.
    unsaved: bool,
}

/// Cheap to clone; clones share the entries.
#[derive(Debug, Clone, Default)]
pub(crate) struct Checked(Arc<Mutex<Known>>);

impl Checked {
    /// What an earlier run left in the store at `root`: nothing when the file is missing, of
    /// another format or damaged.
    pub fn load(root: &Path) -> Self {
        let read = || -> Option<HashMap<Digest, Stamp>> {
            let mut text = String::new();
            let file = File::open(root.join(NAME)).ok()?;
            file.take(MAX + 1).read_to_string(&mut text).ok()?;
            // every line ends with a newline: without the last one the file was cut short
            let text = text
                .strip_suffix('\n')
                .filter(|_| text.len() as u64 <= MAX)?;
            let mut lines = text.split('\n');
            (lines.next()? == HEADER).then_some(())?;
            lines.map(Stamp::parse).collect()
        };
        Self(Arc::new(Mutex::new(Known {
            entries: read().unwrap_or_default(),
            unsaved: false,
        })))
    }

    pub fn is(&self, d: &Digest, now: Stamp) -> bool {
        self.0.lock().unwrap().entries.get(d) == Some(&now)
    }

    pub fn set(&self, d: Digest, stamp: Stamp) {
        let mut known = self.0.lock().unwrap();
        if known.entries.insert(d, stamp) != Some(stamp) {
            known.unsaved = true;
        }
    }

    pub fn remove(&self, d: &Digest) {
        let mut known = self.0.lock().unwrap();
        if known.entries.remove(d).is_some() {
            known.unsaved = true;
        }
    }

    /// Writes the entries for the next run, when they have changed. A failure only costs that run
    /// some hashing, so it isn't reported, and the next save tries again.
    ///
    /// The file is replaced as a whole, so a lobby that runs at the same time, or a crash, leaves
    /// one complete file. Of two lobbies the last to save wins, and what only the other had
    /// checked is hashed again.
    pub fn save(&self, root: &Path) {
        static ATTEMPT: AtomicU64 = AtomicU64::new(0);
        // held over the writing, so that an older list can't replace a newer one
        let mut known = self.0.lock().unwrap();
        if !known.unsaved {
            return;
        }
        let mut text = format!("{HEADER}\n");
        for (d, s) in &known.entries {
            let (len, modified, (secs, nanos)) = (s.len, s.modified, s.changed);
            text += &format!("{d} {len} {modified} {secs} {nanos}\n");
        }
        let n = ATTEMPT.fetch_add(1, Ordering::Relaxed);
        let dir = root.join("tmp");
        let tmp = dir.join(format!("{NAME}.{}-{n}", std::process::id()));
        let written = fs::create_dir_all(&dir)
            .and_then(|()| fs::write(&tmp, text))
            .and_then(|()| fs::rename(&tmp, root.join(NAME)));
        match written {
            Ok(()) => known.unsaved = false,
            Err(_) => drop(fs::remove_file(&tmp)),
        }
    }
}
