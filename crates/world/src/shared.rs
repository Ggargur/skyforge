//! The indexes of opened plugin files that someone still holds, so that
//! opening the same files again shares one instead of building it anew.
//! Only weak handles are kept: nothing stays once the last world over an
//! index is gone.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::SystemTime;

use crate::Result;
use crate::index::Index;

/// The files of an index, in the order asked for: each one's name, path,
/// size and time of its last change.
pub(crate) type Key = Vec<(String, PathBuf, u64, SystemTime)>;

/// One set of files' index. Locked while it is built, so that two threads
/// asking at once build it once.
type Slot = Arc<Mutex<Weak<Index<'static>>>>;

static OPENED: Mutex<Vec<(Key, Slot)>> = Mutex::new(Vec::new());

/// The key of `files`; `None` when one of them cannot be looked at (opening
/// it then says what is wrong).
pub(crate) fn key<N: AsRef<str>, P: AsRef<Path>>(files: &[(N, P)]) -> Option<Key> {
    files
        .iter()
        .map(|(name, path)| {
            let path = std::fs::canonicalize(path).ok()?;
            let meta = std::fs::metadata(&path).ok()?;
            let name = name.as_ref().to_owned();
            Some((name, path, meta.len(), meta.modified().ok()?))
        })
        .collect()
}

/// The index of `key` that someone holds, or else the one `build` makes.
pub(crate) fn index_of(
    key: Key,
    build: impl FnOnce() -> Result<Index<'static>>,
) -> Result<Arc<Index<'static>>> {
    let slot = slot_of(key);
    let mut held = lock(&slot);
    if let Some(index) = held.upgrade() {
        return Ok(index);
    }
    let index = Arc::new(build()?);
    *held = Arc::downgrade(&index);
    Ok(index)
}

fn slot_of(key: Key) -> Slot {
    let mut all = lock(&OPENED);
    // Forget what nobody holds or is building. A slot with no other handle
    // is not locked, so this does not wait.
    all.retain(|(_, s)| Arc::strong_count(s) > 1 || lock(s).strong_count() > 0);
    if let Some((_, slot)) = all.iter().find(|(k, _)| *k == key) {
        return Arc::clone(slot);
    }
    let slot = Slot::default();
    all.push((key, Arc::clone(&slot)));
    slot
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use sky_esp::testutil::{group, record, tes4};

    use super::{OPENED, key, lock};
    use crate::World;

    fn plugin(records: u32) -> Vec<u8> {
        let mut out = tes4(1, 0, &[], None);
        let all: Vec<u8> = (0..records)
            .flat_map(|i| record(b"STAT", 0, 0x800 + i, &[]))
            .collect();
        out.extend(group(*b"STAT", 0, &all));
        out
    }

    fn write(dir: &Path, name: &str, records: u32) -> (String, PathBuf) {
        let path = dir.join(name);
        std::fs::write(&path, plugin(records)).expect("plugin");
        (name.to_owned(), path)
    }

    fn open(files: &[(String, PathBuf)]) -> World<'static> {
        World::open_files(files).expect("world")
    }

    #[test]
    fn the_same_files_share_an_index_while_someone_holds_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = [write(dir.path(), "A.esm", 1), write(dir.path(), "B.esm", 1)];
        let one = open(&files);
        let two = open(&files).with_asset_probe(Arc::new(|_| false));
        assert!(Arc::ptr_eq(&one.index, &two.index));
        // What hangs on a world stays with it.
        assert!(one.asset_probe.is_none());

        // Nothing keeps the index once the last world is gone.
        let held = Arc::downgrade(&one.index);
        drop(one);
        assert!(held.upgrade().is_some());
        drop(two);
        assert!(held.upgrade().is_none());
        assert_eq!(open(&files).stats().records, 2);

        // Nor does the table keep its files past the next open.
        open(&[write(dir.path(), "C.esm", 1)]);
        let key = key(&files).expect("key");
        assert!(lock(&OPENED).iter().all(|(k, _)| *k != key));
    }

    #[test]
    fn threads_asking_at_once_get_one_index() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = [write(dir.path(), "A.esm", 1)];
        for _ in 0..20 {
            let all: Vec<World<'static>> = std::thread::scope(|s| {
                let asking: Vec<_> = (0..8).map(|_| s.spawn(|| open(&files))).collect();
                asking.into_iter().filter_map(|t| t.join().ok()).collect()
            });
            assert_eq!(all.len(), 8);
            assert!(all.iter().all(|w| Arc::ptr_eq(&w.index, &all[0].index)));
        }
    }

    /// Gives the file `time` as that of its last change.
    fn touch(path: &Path, time: SystemTime) {
        let file = std::fs::File::options().append(true).open(path);
        file.and_then(|f| f.set_modified(time)).expect("touch");
    }

    #[test]
    fn another_order_name_file_time_or_size_is_another_index() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = [write(dir.path(), "A.esm", 1), write(dir.path(), "B.esm", 1)];
        let a = &files[0].1;
        let time = std::fs::metadata(a)
            .and_then(|m| m.modified())
            .expect("time");
        let one = open(&files);
        let other = |w: &World<'static>| assert!(!Arc::ptr_eq(&one.index, &w.index));

        other(&open(&[files[1].clone(), files[0].clone()]));
        other(&open(&files[..1]));

        // From here on a single thing is another each time.
        other(&open(&[("C.esm".to_owned(), a.clone()), files[1].clone()]));
        let elsewhere = tempfile::tempdir().expect("temp dir");
        let copy = write(elsewhere.path(), "A.esm", 1);
        touch(&copy.1, time);
        other(&open(&[copy, files[1].clone()]));
        touch(a, time + Duration::from_secs(5));
        other(&open(&files));
        // Replaced, not rewritten: `one` maps the old file.
        std::fs::remove_file(a).expect("remove");
        write(dir.path(), "A.esm", 2);
        touch(a, time);
        let new = open(&files);
        other(&new);
        assert_eq!((one.stats().records, new.stats().records), (2, 3));
    }

    #[test]
    fn a_failed_open_is_tried_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = [("A.esm".to_owned(), dir.path().join("A.esm"))];
        assert!(World::open_files(&files).is_err());
        std::fs::write(&files[0].1, b"not a plugin").expect("write");
        assert!(World::open_files(&files).is_err());
        assert!(World::open_files(&files).is_err());
        write(dir.path(), "A.esm", 1);
        assert_eq!(open(&files).stats().records, 1);
    }
}
