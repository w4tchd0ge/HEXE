//! The project lock: one hexe process per project directory.
//!
//! # Design: an `flock(2)` guard, not a pid file
//!
//! `<project>/project.lock` is opened (created 0600 if missing) and locked
//! with `flock(LOCK_EX | LOCK_NB)`. The kernel drops the lock when the
//! descriptor closes, which includes the process dying in any way (crash,
//! `kill -9`, power loss). So there are **no stale locks to detect**: a lock
//! file left behind by a dead process is simply lockable again. The pid
//! written into the file is informational only (it names the holder in the
//! error); it is never used to decide anything, so pid reuse cannot fool
//! it. The file is never deleted (deleting would let a third process lock a
//! fresh inode while a second still holds the old one).
//!
//! `flock` locks belong to the open file description, so a second `open`
//! of the same project in the *same* process is refused too (tests rely on
//! that). The lock is released with an explicit `LOCK_UN` on drop rather
//! than by closing alone: a child forked by any other thread (a tool run,
//! an editor) holds a copy of the descriptor until it execs, and the flock
//! lives as long as any copy of the open file description does (QA-431).
//! Caveat: on some network file systems `flock` is local to the
//! client; two machines sharing one project over NFS are not kept apart.
//!
//! Elsewhere than unix the lock is the file's existence (`create_new`),
//! removed on drop; a crash there leaves a lock the user has to delete (the
//! error says so).

use std::fs;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};

/// The lock file's name inside a project directory.
pub const LOCK_FILE: &str = "project.lock";

/// Why the lock could not be taken.
#[derive(Debug)]
pub enum LockError {
    /// Another process (or another open in this one) holds it; the pid it
    /// wrote, if readable.
    Held(Option<u32>),
    /// The lock file could not be opened or locked.
    Io(io::Error),
}

/// A held project lock; dropping it releases the lock.
#[derive(Debug)]
pub struct ProjectLock {
    path: PathBuf,
    // Kept open, the lock lives on it (unix also unlocks it on drop).
    #[cfg_attr(not(unix), allow(dead_code))]
    file: fs::File,
}

impl ProjectLock {
    /// Takes the lock of the project in `dir` without waiting.
    pub fn acquire(dir: &Path) -> Result<Self, LockError> {
        let path = dir.join(LOCK_FILE);
        acquire_at(&path, true).map(|file| Self { path, file })
    }

    /// The lock file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// True if the project in `dir` is locked by someone else right now
    /// (taking and releasing the lock at once). A missing project or lock
    /// file is not locked.
    pub fn is_held(dir: &Path) -> Result<Option<Option<u32>>, io::Error> {
        let path = dir.join(LOCK_FILE);
        if !path.exists() {
            return Ok(None);
        }
        // Probing never rewrites the holder's pid.
        match acquire_at(&path, false) {
            Ok(file) => {
                drop(ProjectLock { path, file });
                Ok(None)
            }
            Err(LockError::Held(pid)) => Ok(Some(pid)),
            Err(LockError::Io(e)) => Err(e),
        }
    }
}

/// The pid recorded in a lock file, if it reads as one.
fn holder(path: &Path) -> Option<u32> {
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(32)
        .read_to_string(&mut text)
        .ok()?;
    text.trim().parse().ok()
}

fn open_lock_file(path: &Path) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
        // Never through a symlink (checked by the kernel at open, so a
        // symlink swapped in after any check is refused too), and never
        // hang on a FIFO. The descriptor is close-on-exec (std's default),
        // so a restart (`exec`) cannot carry the lock into the new image.
        o.custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32);
    }
    o.open(path)
}

#[cfg(unix)]
fn acquire_at(path: &Path, write_pid: bool) -> Result<fs::File, LockError> {
    use rustix::fs::{flock, FlockOperation};
    // A symlink here would make two paths share one lock target (or lock
    // something else entirely): refuse it. The check here only gives the
    // clearer message; `O_NOFOLLOW` is what enforces it.
    let symlink = || {
        LockError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the project lock file is a symlink",
        ))
    };
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(symlink());
    }
    let mut file = match open_lock_file(path) {
        Ok(f) => f,
        Err(e) if e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => {
            return Err(symlink())
        }
        Err(e) => return Err(LockError::Io(e)),
    };
    if !file.metadata().map_err(LockError::Io)?.is_file() {
        return Err(LockError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the project lock file is not a regular file",
        )));
    }
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {}
        Err(e) if e == rustix::io::Errno::WOULDBLOCK || e == rustix::io::Errno::AGAIN => {
            return Err(LockError::Held(holder(path)));
        }
        Err(e) => return Err(LockError::Io(e.into())),
    }
    if !write_pid {
        return Ok(file);
    }
    // Informational: who holds it. Failing to write it is harmless.
    let _ = file
        .set_len(0)
        .and_then(|()| file.rewind())
        .and_then(|()| writeln!(file, "{}", std::process::id()))
        .and_then(|()| file.flush());
    Ok(file)
}

#[cfg(not(unix))]
fn acquire_at(path: &Path, _write_pid: bool) -> Result<fs::File, LockError> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    match o.open(path) {
        Ok(mut file) => {
            let _ = writeln!(file, "{}", std::process::id());
            Ok(file)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(LockError::Held(holder(path))),
        Err(e) => Err(LockError::Io(e)),
    }
}

#[cfg(unix)]
impl Drop for ProjectLock {
    fn drop(&mut self) {
        // Unlock the open file description itself: a forked child's copy
        // of the descriptor (closed only at its exec) would otherwise keep
        // the lock after ours closes. Failure leaves the close to do it.
        let _ = rustix::fs::flock(&self.file, rustix::fs::FlockOperation::Unlock);
    }
}

#[cfg(not(unix))]
impl Drop for ProjectLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_lock_is_refused_until_the_first_is_dropped() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let first = ProjectLock::acquire(dir.path()).map_err(|_| io::Error::other("lock"))?;
        match ProjectLock::acquire(dir.path()) {
            Err(LockError::Held(pid)) => assert_eq!(pid, Some(std::process::id())),
            other => panic!("expected Held, got {other:?}"),
        }
        assert_eq!(
            ProjectLock::is_held(dir.path())?,
            Some(Some(std::process::id()))
        );
        drop(first);
        assert_eq!(ProjectLock::is_held(dir.path())?, None);
        let again = ProjectLock::acquire(dir.path());
        assert!(again.is_ok());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_leftover_lock_file_of_a_dead_process_is_not_stale() -> io::Result<()> {
        // A file with some pid but no flock on it: lockable at once.
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join(LOCK_FILE), "999999\n")?;
        let lock = ProjectLock::acquire(dir.path());
        assert!(lock.is_ok());
        assert_eq!(
            fs::read_to_string(dir.path().join(LOCK_FILE))?.trim(),
            std::process::id().to_string()
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_lock_file_is_refused() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let other = dir.path().join("elsewhere");
        fs::write(&other, "")?;
        std::os::unix::fs::symlink(&other, dir.path().join(LOCK_FILE))?;
        assert!(matches!(
            ProjectLock::acquire(dir.path()),
            Err(LockError::Io(_))
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_swapped_in_after_the_check_is_refused_at_open() -> io::Result<()> {
        // Regression (V0 review): the symlink check ran on the path before
        // `open`, which then followed a symlink planted in between.
        let dir = tempfile::tempdir()?;
        let other = dir.path().join("elsewhere");
        fs::write(&other, "keep")?;
        let path = dir.path().join(LOCK_FILE);
        std::os::unix::fs::symlink(&other, &path)?;
        let err = open_lock_file(&path).err();
        assert_eq!(
            err.and_then(|e| e.raw_os_error()),
            Some(rustix::io::Errno::LOOP.raw_os_error())
        );
        assert_eq!(fs::read_to_string(&other)?, "keep");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_lock_file_is_refused_without_hanging() -> io::Result<()> {
        use rustix::fs::{mkfifoat, Mode, CWD};
        let dir = tempfile::tempdir()?;
        mkfifoat(CWD, dir.path().join(LOCK_FILE), Mode::RUSR | Mode::WUSR)?;
        assert!(matches!(
            ProjectLock::acquire(dir.path()),
            Err(LockError::Io(_))
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_lock_descriptor_is_close_on_exec() -> io::Result<()> {
        // Switching projects execs hexe: an inherited lock descriptor
        // would be a second open file description holding the flock, and
        // the new image would find its own project "open in another hexe".
        let dir = tempfile::tempdir()?;
        let lock = ProjectLock::acquire(dir.path()).map_err(|_| io::Error::other("lock"))?;
        let flags = rustix::io::fcntl_getfd(&lock.file)?;
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn dropping_releases_the_lock_while_a_forked_copy_lives() -> io::Result<()> {
        // Regression (QA-431, QA-440): a child forked by another thread
        // (any `Command::spawn` in the process) holds a copy of the lock
        // descriptor until it execs. The flock belongs to the open file
        // description, so closing ours alone left the project "open in
        // another hexe (pid <our own>)" for a moment. `try_clone` makes
        // the same shared description the fork does, deterministically.
        let dir = tempfile::tempdir()?;
        let lock = ProjectLock::acquire(dir.path()).map_err(|_| io::Error::other("lock"))?;
        let forked_copy = lock.file.try_clone()?;
        drop(lock);
        assert_eq!(ProjectLock::is_held(dir.path())?, None);
        let again = ProjectLock::acquire(dir.path());
        assert!(again.is_ok(), "{again:?}");
        drop(forked_copy);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_lock_file_is_owner_only() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let lock = ProjectLock::acquire(dir.path()).map_err(|_| io::Error::other("lock"))?;
        assert_eq!(
            fs::metadata(lock.path())?.permissions().mode() & 0o777,
            0o600
        );
        Ok(())
    }
}
