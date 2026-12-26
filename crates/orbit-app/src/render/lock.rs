//! Work package: Renderer and CLI. Implements the viewer lock: one viewer per file (11.2).
//!
//! The lock is a file beside the model that holds the process id of its viewer. A new viewer overwrites it; the old one
//! sees another id at its next poll and closes itself. Nothing is ever killed.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{fs, io};

pub struct ViewerLock {
    path: PathBuf,
    id: String,
}

impl ViewerLock {
    /// Takes the lock of `model` for this process, from whoever holds it.
    pub fn take(model: &Path) -> io::Result<ViewerLock> {
        ViewerLock::take_as(model, std::process::id())
    }

    pub(crate) fn take_as(model: &Path, id: u32) -> io::Result<ViewerLock> {
        let mut name = OsString::from(".");
        name.push(model.file_name().ok_or(io::ErrorKind::InvalidInput)?);
        name.push(".viewer");
        let lock = ViewerLock {
            path: model.with_file_name(name),
            id: id.to_string(),
        };
        fs::write(&lock.path, &lock.id)?;
        Ok(lock)
    }

    /// Whether no other viewer has taken the file. A lock that cannot be read was not taken by anyone.
    pub fn is_held(&self) -> bool {
        match fs::read_to_string(&self.path) {
            // Empty: another viewer is writing its id at this moment, and the next poll reads it.
            Ok(id) => id.is_empty() || id.trim() == self.id,
            Err(_) => true,
        }
    }
}

impl Drop for ViewerLock {
    fn drop(&mut self) {
        if fs::read_to_string(&self.path).is_ok_and(|id| id.trim() == self.id) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_viewer_takes_over_and_the_old_one_leaves_its_lock_alone() {
        let model = crate::test_dir("viewer_lock").join("house.oil");
        let file = model.with_file_name(".house.oil.viewer");
        let old = ViewerLock::take_as(&model, 1).unwrap();
        assert!(old.is_held());
        let new = ViewerLock::take_as(&model, 2).unwrap();
        assert!(!old.is_held() && new.is_held());
        drop(old);
        assert!(new.is_held() && file.exists());
        drop(new);
        assert!(!file.exists());
    }

    #[test]
    fn viewers_of_two_files_do_not_meet() {
        let dir = crate::test_dir("viewer_lock_two");
        let a = ViewerLock::take_as(&dir.join("a.oil"), 1).unwrap();
        let _b = ViewerLock::take_as(&dir.join("b.oil"), 2).unwrap();
        assert!(a.is_held());
    }

    #[test]
    fn a_path_without_a_file_name_is_refused() {
        assert!(ViewerLock::take(Path::new("/")).is_err());
    }
}
