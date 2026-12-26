//! Work package: Renderer and CLI. Implements hot reload: what the window's poll does (10.4, 11.2). How a file becomes a
//! scene is a function given to it, which waits for the engine and the store (`Engine::reset`), as does the
//! `PRAGMA data_version` of an `.orb`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use orbit_core::scene::Scene;

use crate::render::lock::ViewerLock;
use crate::window::Update;

/// One viewer of a model: it closes when another takes the model, and loads it again when one of its files changes.
pub struct Reload<F> {
    lock: ViewerLock,
    watches: Vec<FileWatch>,
    load: F,
}

impl<F: FnMut() -> anyhow::Result<Scene>> Reload<F> {
    /// Watches the files, the model and perhaps its attached text, from now on: load the first scene after this.
    pub fn new(lock: ViewerLock, files: &[&Path], load: F) -> Reload<F> {
        Reload {
            lock,
            watches: files.iter().map(|f| FileWatch::new(f)).collect(),
            load,
        }
    }

    /// What `window::run` asks every 250 ms. A model that cannot be loaded is reported and the last one stays.
    pub fn poll(&mut self) -> Update {
        if !self.lock.is_held() {
            return Update::Close;
        }
        // Every watch is asked, so that two files written together are one change.
        let mut changed = false;
        for watch in &mut self.watches {
            changed |= watch.changed();
        }
        if !changed {
            return Update::None;
        }
        match (self.load)() {
            Ok(scene) => Update::Scene(Box::new(scene)),
            Err(e) => {
                eprintln!("orbit view: {e:#}");
                Update::None
            }
        }
    }
}

/// Watches the modification time of one file.
pub struct FileWatch {
    path: PathBuf,
    seen: Option<SystemTime>,
}

impl FileWatch {
    pub fn new(path: &Path) -> FileWatch {
        FileWatch {
            path: path.to_path_buf(),
            seen: modified(path),
        }
    }

    /// Whether the file has been written since the last call. A file that is missing, as it is for a moment when an
    /// editor replaces it, has not.
    pub fn changed(&mut self) -> bool {
        let now = modified(&self.path);
        if now.is_none() || now == self.seen {
            return false;
        }
        self.seen = now;
        true
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn write(path: &Path, text: &str, seconds: u64) {
        fs::write(path, text).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }

    #[test]
    fn a_viewer_reloads_keeps_the_last_good_model_and_gives_way() {
        let dir = crate::test_dir("reload");
        let (model, text) = (dir.join("a.orb"), dir.join("a.oil"));
        write(&model, "house", 100);
        write(&text, "house", 100);
        let lock = ViewerLock::take_as(&model, 1).unwrap();
        let loads = std::cell::Cell::new(0);
        let mut reload = Reload::new(lock, &[&model, &text], || {
            loads.set(loads.get() + 1);
            anyhow::ensure!(fs::read_to_string(&text)? == "house", "it does not parse");
            Ok(crate::render::fixtures::house()?)
        });
        assert!(matches!(reload.poll(), Update::None));
        assert_eq!(loads.get(), 0, "nothing has changed");
        write(&model, "house", 200);
        write(&text, "house", 200);
        assert!(matches!(reload.poll(), Update::Scene(s) if s.items.len() == 9));
        assert!(matches!(reload.poll(), Update::None));
        assert_eq!(loads.get(), 1, "two files, one change");
        write(&text, "hou", 300);
        assert!(
            matches!(reload.poll(), Update::None),
            "the last good model stays"
        );
        write(&text, "house", 400);
        assert!(matches!(reload.poll(), Update::Scene(_)));
        let _new = ViewerLock::take_as(&model, 2).unwrap();
        write(&model, "house", 500);
        assert!(matches!(reload.poll(), Update::Close));
        assert_eq!(loads.get(), 3, "a viewer that closes loads nothing");
    }

    #[test]
    fn a_write_is_seen_once_and_a_missing_file_is_no_change() {
        let path = crate::test_dir("file_watch").join("a.oil");
        let write = |seconds| {
            let file = fs::File::create(&path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
                .unwrap();
        };
        write(100);
        let mut watch = FileWatch::new(&path);
        assert!(!watch.changed());
        write(200);
        assert!(watch.changed() && !watch.changed());
        fs::remove_file(&path).unwrap();
        assert!(!watch.changed());
        write(200);
        assert!(!watch.changed(), "back unchanged");
        write(50);
        assert!(watch.changed(), "an older file is a change too");
    }
}
