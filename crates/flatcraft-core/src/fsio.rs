//! Crash-safe file writes, shared by project files, the preset store, the
//! preferences and the engine's file-writing commands.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Writes `bytes` to `path` so a crash or power loss leaves either the old
/// file or the new one, never a half-written one: write a temp file next
/// to it, `sync_all` it, rename it over `path`, then sync the folder (on
/// unix) so the rename itself is on disk.
///
/// The temp file has a name of its own (`.<name>.<pid>.<n>.tmp`) and is
/// created new (which never follows a symlink), so a link planted next to
/// the file cannot redirect the write and two writers never share a temp
/// file. Only the temp file this call created is removed when a step
/// fails. Leftovers of crashed writes of other processes, older than
/// [`STALE_TEMP`], are cleaned up first; nothing else is touched.
///
/// A file that exists keeps its permissions (unix mode). When `path` is a
/// symbolic link, the file it points to is replaced and the link stays.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_at(&resolve_links(path)?, bytes)
}

/// Like [`write_atomic`], for a `target` the caller has already resolved
/// (see [`resolve_links`]): links at `target` are not followed again. A
/// link that appears there later is replaced by the file, never written
/// through, because the rename replaces the name itself. The folder is
/// opened once (see [`Dir::open`]) and every step goes through it.
pub fn write_atomic_at(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let (folder, name) = split(target)?;
    Dir::open(&folder.canonicalize()?)?.write_atomic(name, bytes)
}

/// The folder and the file name of `target` (an empty folder is `.`).
fn split(target: &Path) -> io::Result<(&Path, &OsStr)> {
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path has no file name"))?;
    let folder = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    Ok((folder, name))
}

/// A folder opened once, so the writes into it go to exactly that folder
/// even when its path changes meanwhile: a real folder on the path that is
/// swapped for a link to somewhere else after a check does not redirect a
/// write made through the `Dir`.
///
/// - On unix every component of the canonical path is opened without
///   following links (`openat` with `O_NOFOLLOW`, starting at `/`), with
///   search permission only (`O_PATH` on Linux, `O_SEARCH` on macOS), and
///   every later step (create, rename, remove, sync) is relative to the
///   folder's handle (`openat`, `renameat`, `unlinkat`).
/// - On Windows std has no handle-relative file calls. Every component is
///   opened without following links and held open without delete sharing,
///   so none of them can be renamed, removed or replaced by a link while
///   the `Dir` lives; a component that is a link is refused. The writes
///   themselves go by path below the held folders. Limit: this relies on
///   the sharing rules, and a process that already holds a component with
///   delete access makes the open fail (an error, never a write elsewhere).
#[derive(Debug)]
pub struct Dir {
    path: PathBuf,
    #[cfg(unix)]
    fd: std::os::fd::OwnedFd,
    /// The held components, the folder itself last.
    #[cfg(windows)]
    _held: Vec<File>,
}

impl Dir {
    /// Opens the folder at `path`, which must be absolute and canonical (no
    /// links, no `.` or `..`, see [`Path::canonicalize`]). A link anywhere
    /// on it is an error, so the folder opened is the folder the path names
    /// now, never one a link points to.
    pub fn open(path: &Path) -> io::Result<Dir> {
        let (dir, missing) = Dir::open_deepest(path)?;
        match missing.first() {
            None => Ok(dir),
            Some(name) => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "the folder {} does not exist",
                    dir.path.join(name).display()
                ),
            )),
        }
    }

    /// Opens the deepest folder of the canonical `path` that exists (as
    /// [`Dir::open`] does) and returns it with the names below it that do
    /// not exist yet, in order. [`Dir::create_dirs`] makes them.
    pub fn open_deepest(path: &Path) -> io::Result<(Dir, Vec<OsString>)> {
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is not an absolute path", path.display()),
            ));
        }
        let mut names = Vec::new();
        let mut root = PathBuf::new();
        for c in path.components() {
            match c {
                Component::Prefix(_) | Component::RootDir => root.push(c),
                Component::Normal(name) => names.push(name.to_os_string()),
                Component::CurDir | Component::ParentDir => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("{} is not a canonical path", path.display()),
                    ));
                }
            }
        }
        let mut dir = Dir::open_root(root)?;
        let mut rest = names.into_iter();
        while let Some(name) = rest.next() {
            match dir.child(&name) {
                Ok(child) => dir = child,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let mut missing = vec![name];
                    missing.extend(rest);
                    return Ok((dir, missing));
                }
                Err(e) => return Err(e),
            }
        }
        Ok((dir, Vec::new()))
    }

    /// The path the folder had when it was opened.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Creates the folders `names` below this one, each inside the one
    /// before (a folder that exists is used), and opens the last one (this
    /// folder again when `names` is empty).
    pub fn create_dirs(&self, names: &[OsString]) -> io::Result<Dir> {
        let mut dir = self.try_clone()?;
        for name in names {
            check_name(name)?;
            dir.make_dir(name)?;
            dir = dir.child(name)?;
        }
        Ok(dir)
    }

    /// Creates the file `name` in this folder, new and empty, for writing.
    /// A file, folder or link (also a dangling one) of that name is an
    /// error ([`io::ErrorKind::AlreadyExists`]).
    pub fn create_new(&self, name: &OsStr) -> io::Result<File> {
        check_name(name)?;
        self.create_new_unchecked(name)
    }

    /// Renames `from` to `to`, both in this folder. `to` is replaced when
    /// it exists (a link at `to` is replaced, never followed).
    pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        check_name(from)?;
        check_name(to)?;
        self.rename_unchecked(from, to)
    }

    /// Removes the file (or link) `name` in this folder.
    pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
        check_name(name)?;
        self.remove_unchecked(name)
    }

    /// Writes `bytes` to the file `name` in this folder crash-safely, as
    /// [`write_atomic`] does: a new temp file next to it, synced, renamed
    /// over `name`, then the folder synced. A link at `name` is replaced,
    /// never followed. A plain file at `name` keeps its permissions.
    pub fn write_atomic(&self, name: &OsStr, bytes: &[u8]) -> io::Result<()> {
        check_name(name)?;
        let keep = self.permissions_of(name);
        let tmp = self.write_temp(name, bytes, keep)?;
        if let Err(e) = self.rename_unchecked(&tmp, name) {
            let _ = self.remove_unchecked(&tmp);
            return Err(e);
        }
        self.sync();
        Ok(())
    }

    /// Writes `bytes` to a new temp file for `name` in this folder
    /// (`.<name>.<pid>.<n>.tmp`, created new, synced) and returns its name,
    /// for a caller that renames it into place itself
    /// ([`Dir::rename`]). Old leftovers of crashed writers are cleaned up
    /// first (see [`write_atomic`]). The file is removed again when writing
    /// fails. `keep`, when given, are the permissions the temp file gets.
    pub fn write_temp(
        &self,
        name: &OsStr,
        bytes: &[u8],
        keep: Option<Permissions>,
    ) -> io::Result<OsString> {
        check_name(name)?;
        self.clean_stale_temps(name);
        let (tmp, mut f) = self.create_temp(name)?;
        let written = (|| {
            f.write_all(bytes)?;
            if let Some(p) = keep {
                p.apply(&f)?;
            }
            f.sync_all()
        })();
        drop(f);
        if let Err(e) = written {
            let _ = self.remove_unchecked(&tmp);
            return Err(e);
        }
        Ok(tmp)
    }

    /// Creates a new temp file for `name` with a name no other writer
    /// uses: the process id and a counter.
    fn create_temp(&self, name: &OsStr) -> io::Result<(OsString, File)> {
        let pid = std::process::id();
        let mut last = None;
        for _ in 0..100 {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let tmp = temp_name(name, pid, n);
            match self.create_new_unchecked(&tmp) {
                Ok(f) => return Ok((tmp, f)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| io::Error::other("no free temp file name")))
    }

    /// Removes leftovers of crashed writes for `name` in this folder: files
    /// named exactly `.<name>.<pid>.<n>.tmp` (digits only) of another
    /// process, older than [`STALE_TEMP`]. Best effort; anything else is
    /// never touched.
    fn clean_stale_temps(&self, name: &OsStr) {
        let Some(name) = name.to_str() else {
            return;
        };
        let prefix = format!(".{name}.");
        let own = std::process::id();
        for file in self.names() {
            let Some(rest) = file
                .to_str()
                .and_then(|f| f.strip_prefix(&prefix))
                .and_then(|r| r.strip_suffix(".tmp"))
            else {
                continue;
            };
            let Some((pid, n)) = rest.split_once('.') else {
                continue;
            };
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            if !digits(pid) || !digits(n) || pid.parse::<u32>().ok() == Some(own) {
                continue;
            }
            // Only plain files, never a link or a folder.
            if self.is_old_plain_file(&file) {
                let _ = self.remove_unchecked(&file);
            }
        }
    }
}

/// The permissions a replaced file keeps (see [`Dir::write_atomic`]).
#[derive(Debug, Clone, Copy)]
pub struct Permissions {
    #[cfg(unix)]
    mode: rustix::fs::Mode,
}

impl Permissions {
    #[cfg(unix)]
    fn apply(self, f: &File) -> io::Result<()> {
        rustix::fs::fchmod(f, self.mode).map_err(io::Error::from)
    }

    #[cfg(not(unix))]
    fn apply(self, _f: &File) -> io::Result<()> {
        Ok(())
    }
}

/// `name` must be one plain file name: not empty, no separator, not `.`
/// or `..`.
fn check_name(name: &OsStr) -> io::Result<()> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(n)), None) if n == name => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("'{}' is not a plain file name", Path::new(name).display()),
        )),
    }
}

#[cfg(unix)]
mod sys {
    use super::{Dir, Permissions, STALE_TEMP};
    use rustix::fs::{AtFlags, FileType, Mode, OFlags};
    use std::ffi::{OsStr, OsString};
    use std::fs::File;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    /// Opens a folder with search permission only where the system has a
    /// flag for it (`O_PATH` on Linux, `O_SEARCH` on macOS), so a folder one
    /// may pass through but not list (mode 0311, a drop box) still works.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const SEARCH: OFlags = OFlags::PATH;
    /// `O_EXEC` (0x4000_0000 in the macOS headers); with `O_DIRECTORY` it
    /// is `O_SEARCH`. rustix has no name for it on Apple targets.
    #[cfg(target_vendor = "apple")]
    const SEARCH: OFlags = OFlags::from_bits_retain(0x4000_0000);
    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    const SEARCH: OFlags = OFlags::RDONLY;

    /// Opening a folder: never through a link at its name, never a file.
    const DIR_FLAGS: OFlags = SEARCH
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    /// The folder `fd` opened for reading, for listing and syncing: a
    /// search-only handle can do neither. Fails without read permission.
    fn readable(fd: &std::os::fd::OwnedFd) -> io::Result<std::os::fd::OwnedFd> {
        rustix::fs::openat(
            fd,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)
    }

    /// A folder handle must be a folder: `O_PATH` with `O_NOFOLLOW` could
    /// otherwise hand back the link itself.
    fn folder(
        fd: std::os::fd::OwnedFd,
        path: &std::path::Path,
    ) -> io::Result<std::os::fd::OwnedFd> {
        let st = rustix::fs::fstat(&fd).map_err(io::Error::from)?;
        if FileType::from_raw_mode(st.st_mode) == FileType::Directory {
            Ok(fd)
        } else {
            Err(io::Error::other(format!(
                "{} is not a folder (it may have changed into a link after it was checked)",
                path.display()
            )))
        }
    }

    /// A link at the name fails with `ELOOP` (or `ENOTDIR`); both say the
    /// same to a person.
    fn link_error(e: rustix::io::Errno, path: &std::path::Path) -> io::Error {
        if e == rustix::io::Errno::LOOP {
            io::Error::other(format!(
                "{} changed into a link after it was checked",
                path.display()
            ))
        } else {
            io::Error::from(e)
        }
    }

    impl Dir {
        pub(super) fn open_root(root: PathBuf) -> io::Result<Dir> {
            let fd = rustix::fs::open(&root, DIR_FLAGS, Mode::empty()).map_err(io::Error::from)?;
            let fd = folder(fd, &root)?;
            Ok(Dir { path: root, fd })
        }

        pub(super) fn try_clone(&self) -> io::Result<Dir> {
            Ok(Dir {
                path: self.path.clone(),
                fd: self.fd.try_clone()?,
            })
        }

        /// Opens the folder `name` in this one, not through a link.
        pub(super) fn child(&self, name: &OsStr) -> io::Result<Dir> {
            let path = self.path.join(name);
            let fd = rustix::fs::openat(&self.fd, name, DIR_FLAGS, Mode::empty())
                .map_err(|e| link_error(e, &path))?;
            let fd = folder(fd, &path)?;
            Ok(Dir { path, fd })
        }

        pub(super) fn make_dir(&self, name: &OsStr) -> io::Result<()> {
            match rustix::fs::mkdirat(&self.fd, name, Mode::from_raw_mode(0o777)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => Ok(()),
                Err(e) => Err(e.into()),
            }
        }

        pub(super) fn create_new_unchecked(&self, name: &OsStr) -> io::Result<File> {
            let flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let fd = rustix::fs::openat(&self.fd, name, flags, Mode::from_raw_mode(0o666))
                .map_err(io::Error::from)?;
            Ok(File::from(fd))
        }

        pub(super) fn rename_unchecked(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            rustix::fs::renameat(&self.fd, from, &self.fd, to).map_err(io::Error::from)
        }

        pub(super) fn remove_unchecked(&self, name: &OsStr) -> io::Result<()> {
            rustix::fs::unlinkat(&self.fd, name, AtFlags::empty()).map_err(io::Error::from)
        }

        /// Best effort: some file systems refuse to sync a folder, and a
        /// folder without read permission cannot be opened for it. The
        /// files are already synced, so a failure is not reported.
        pub(super) fn sync(&self) {
            if let Ok(fd) = readable(&self.fd) {
                let _ = rustix::fs::fsync(&fd);
            }
        }

        /// The mode of the plain file `name`, not through a link: a link
        /// planted at a checked target lends nothing.
        pub(super) fn permissions_of(&self, name: &OsStr) -> Option<Permissions> {
            let st = rustix::fs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
            (FileType::from_raw_mode(st.st_mode) == FileType::RegularFile).then(|| Permissions {
                mode: Mode::from_raw_mode(st.st_mode),
            })
        }

        /// The names in this folder (read through the handle). Empty when
        /// the folder cannot be listed (no read permission): best effort.
        pub(super) fn names(&self) -> Vec<OsString> {
            let Ok(dir) = readable(&self.fd)
                .and_then(|fd| rustix::fs::Dir::read_from(&fd).map_err(io::Error::from))
            else {
                return Vec::new();
            };
            dir.filter_map(Result::ok)
                .map(|e| OsStr::from_bytes(e.file_name().to_bytes()).to_os_string())
                .filter(|n| n != "." && n != "..")
                .collect()
        }

        pub(super) fn is_old_plain_file(&self, name: &OsStr) -> bool {
            let Ok(st) = rustix::fs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW) else {
                return false;
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let now = i64::try_from(now).unwrap_or(i64::MAX);
            // `st_mtime` is a 64-bit time on every target FlatCraft builds for.
            let age = now.saturating_sub(st.st_mtime);
            let stale = i64::try_from(STALE_TEMP.as_secs()).unwrap_or(i64::MAX);
            FileType::from_raw_mode(st.st_mode) == FileType::RegularFile && age > stale
        }
    }
}

#[cfg(not(unix))]
mod sys {
    use super::{Dir, Permissions, STALE_TEMP};
    use std::ffi::{OsStr, OsString};
    use std::fs::{self, File};
    use std::io;
    use std::path::PathBuf;

    /// Opens one component without following a link at it and holds it
    /// without delete sharing, so it cannot be renamed or removed while
    /// held.
    #[cfg(windows)]
    fn hold(path: &std::path::Path) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_WRITE: u32 = 0x2;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let f = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let meta = f.metadata()?;
        if meta.file_type().is_symlink() {
            return Err(io::Error::other(format!(
                "{} changed into a link after it was checked",
                path.display()
            )));
        }
        if !meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a folder", path.display()),
            ));
        }
        Ok(f)
    }

    impl Dir {
        pub(super) fn open_root(root: PathBuf) -> io::Result<Dir> {
            #[cfg(windows)]
            let held = vec![hold(&root)?];
            Ok(Dir {
                path: root,
                #[cfg(windows)]
                _held: held,
            })
        }

        pub(super) fn try_clone(&self) -> io::Result<Dir> {
            Ok(Dir {
                path: self.path.clone(),
                #[cfg(windows)]
                _held: self
                    ._held
                    .iter()
                    .map(File::try_clone)
                    .collect::<io::Result<_>>()?,
            })
        }

        pub(super) fn child(&self, name: &OsStr) -> io::Result<Dir> {
            let path = self.path.join(name);
            #[cfg(windows)]
            let held = {
                let mut held: Vec<File> = self
                    ._held
                    .iter()
                    .map(File::try_clone)
                    .collect::<io::Result<_>>()?;
                held.push(hold(&path)?);
                held
            };
            #[cfg(not(windows))]
            if !fs::symlink_metadata(&path)?.is_dir() {
                return Err(io::Error::other(format!(
                    "{} is not a folder",
                    path.display()
                )));
            }
            Ok(Dir {
                path,
                #[cfg(windows)]
                _held: held,
            })
        }

        pub(super) fn make_dir(&self, name: &OsStr) -> io::Result<()> {
            match fs::create_dir(self.path.join(name)) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
                _ => Ok(()),
            }
        }

        pub(super) fn create_new_unchecked(&self, name: &OsStr) -> io::Result<File> {
            File::options()
                .write(true)
                .create_new(true)
                .open(self.path.join(name))
        }

        pub(super) fn rename_unchecked(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            fs::rename(self.path.join(from), self.path.join(to))
        }

        pub(super) fn remove_unchecked(&self, name: &OsStr) -> io::Result<()> {
            fs::remove_file(self.path.join(name))
        }

        pub(super) fn sync(&self) {}

        pub(super) fn permissions_of(&self, _name: &OsStr) -> Option<Permissions> {
            None
        }

        pub(super) fn names(&self) -> Vec<OsString> {
            fs::read_dir(&self.path)
                .map(|it| it.flatten().map(|e| e.file_name()).collect())
                .unwrap_or_default()
        }

        pub(super) fn is_old_plain_file(&self, name: &OsStr) -> bool {
            fs::symlink_metadata(self.path.join(name)).is_ok_and(|m| {
                m.is_file()
                    && m.modified()
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > STALE_TEMP)
            })
        }
    }
}

/// Follows symbolic links at `path` (also a dangling one) to the file they
/// name, so a write replaces that file and keeps the link. Links in the
/// folders above are left to the file system. Path checks that guard a
/// write (like the agent limits) must look at this path, because it is the
/// file [`write_atomic`] replaces.
pub fn resolve_links(path: &Path) -> io::Result<PathBuf> {
    let mut p = path.to_path_buf();
    for _ in 0..40 {
        match fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => {
                let next = fs::read_link(&p)?;
                p = match p.parent() {
                    Some(dir) if next.is_relative() => dir.join(next),
                    _ => next,
                };
            }
            _ => return Ok(p),
        }
    }
    Err(io::Error::other(format!(
        "too many symbolic links at {}",
        path.display()
    )))
}

/// A temp file of another process older than this is a leftover of a
/// crash and is removed.
pub const STALE_TEMP: Duration = Duration::from_secs(3600);

/// Counts the temp files of this process.
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// The temp file name `.<name>.<pid>.<n>.tmp`.
fn temp_name(name: &OsStr, pid: u32, n: u64) -> OsString {
    let mut t = OsString::from(".");
    t.push(name);
    t.push(format!(".{pid}.{n}.tmp"));
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::SystemTime;

    /// The tests look at the shared counter, so they run one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[cfg(unix)]
    #[test]
    fn never_follows_a_link_planted_at_the_next_temp_names() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let d = tempfile::tempdir().unwrap();
        let victim = d.path().join("victim.txt");
        fs::write(&victim, "keep me").unwrap();
        let path = d.path().join("a.toml");
        let next = COUNTER.load(Ordering::SeqCst);
        let pid = std::process::id();
        for n in next..next + 5 {
            let link = d.path().join(temp_name(OsStr::new("a.toml"), pid, n));
            std::os::unix::fs::symlink(&victim, link).unwrap();
        }
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "keep me");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    }

    fn age(path: &Path, secs: u64) {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(secs))
            .unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.toml");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_file_is_written_through_the_link() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let d = tempfile::tempdir().unwrap();
        let real_dir = d.path().join("real");
        fs::create_dir(&real_dir).unwrap();
        let real = real_dir.join("prefs.toml");
        fs::write(&real, "old").unwrap();
        let link = d.path().join("a.toml");
        std::os::unix::fs::symlink("real/prefs.toml", &link).unwrap();
        write_atomic(&link, b"new").unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the link stays a link"
        );
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(fs::read_to_string(&link).unwrap(), "new");
    }

    #[cfg(unix)]
    #[test]
    fn a_checked_target_replaces_a_link_instead_of_following_it() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let d = tempfile::tempdir().unwrap();
        let victim = d.path().join("victim.txt");
        fs::write(&victim, "keep me").unwrap();
        let target = d.path().join("a.toml");
        std::os::unix::fs::symlink(&victim, &target).unwrap();
        write_atomic_at(&target, b"new").unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "keep me");
        assert!(fs::symlink_metadata(&target).unwrap().is_file());
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
    }

    /// The folder of `d` as the file system names it (macOS: /private/var).
    #[cfg(unix)]
    fn canonical(d: &Path) -> PathBuf {
        d.canonicalize().unwrap()
    }

    /// Moves the real folder `at` away to `moved` and puts a link to
    /// `victim` in its place: the swap a write must not follow.
    #[cfg(unix)]
    fn swap_for_link(at: &Path, moved: &Path, victim: &Path) {
        fs::rename(at, moved).unwrap();
        std::os::unix::fs::symlink(victim, at).unwrap();
    }

    #[cfg(unix)]
    fn listing(d: &Path) -> Vec<std::ffi::OsString> {
        let mut names: Vec<_> = fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_after_the_open_does_not_redirect_the_write() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let d = tempfile::tempdir().unwrap();
        let root = canonical(d.path());
        let victim = root.join("victim");
        fs::create_dir(&victim).unwrap();
        fs::write(victim.join("prefs.toml"), "keep me").unwrap();
        let real = root.join("real");
        fs::create_dir(&real).unwrap();
        let dir = Dir::open(&real).unwrap();
        let moved = root.join("moved");
        swap_for_link(&real, &moved, &victim);
        dir.write_atomic(OsStr::new("prefs.toml"), b"new").unwrap();
        let f = dir.create_new(OsStr::new("job.txt")).unwrap();
        drop(f);
        dir.rename(OsStr::new("job.txt"), OsStr::new("job2.txt"))
            .unwrap();
        assert_eq!(
            listing(&victim),
            vec![std::ffi::OsString::from("prefs.toml")]
        );
        assert_eq!(
            fs::read_to_string(victim.join("prefs.toml")).unwrap(),
            "keep me"
        );
        assert_eq!(fs::read_to_string(moved.join("prefs.toml")).unwrap(), "new");
        assert!(moved.join("job2.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn missing_folders_are_made_in_the_opened_folder_after_a_swap() {
        let d = tempfile::tempdir().unwrap();
        let root = canonical(d.path());
        let victim = root.join("victim");
        fs::create_dir(&victim).unwrap();
        let real = root.join("real");
        fs::create_dir(&real).unwrap();
        let (base, missing) = Dir::open_deepest(&real.join("jobs/today")).unwrap();
        assert_eq!(base.path(), real);
        assert_eq!(
            missing,
            vec![OsString::from("jobs"), OsString::from("today")]
        );
        let moved = root.join("moved");
        swap_for_link(&real, &moved, &victim);
        let dir = base.create_dirs(&missing).unwrap();
        dir.write_atomic(OsStr::new("a.gpgl"), b"H").unwrap();
        assert!(listing(&victim).is_empty(), "{:?}", listing(&victim));
        assert_eq!(fs::read(moved.join("jobs/today/a.gpgl")).unwrap(), b"H");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_on_the_path_is_refused_when_the_folder_is_opened() {
        let d = tempfile::tempdir().unwrap();
        let root = canonical(d.path());
        let real = root.join("real");
        fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, root.join("via")).unwrap();
        assert!(Dir::open(&root.join("via")).is_err());
        assert!(Dir::open_deepest(&root.join("via/sub")).is_err());
        assert!(
            Dir::open(&root.join("real/../real")).is_err(),
            "not canonical"
        );
        assert!(Dir::open(Path::new("real")).is_err(), "not absolute");
        let dir = Dir::open(&real).unwrap();
        for bad in ["", ".", "..", "a/b"] {
            assert!(dir.write_atomic(OsStr::new(bad), b"x").is_err(), "{bad:?}");
        }
    }

    /// A folder one may pass through but not list (mode 0311) on the path,
    /// and a write-only drop box as the target, still take a write.
    #[cfg(unix)]
    #[test]
    fn folders_without_read_permission_can_be_passed_and_written_into() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let root = canonical(d.path());
        let pass = root.join("pass");
        let inner = pass.join("inner");
        let drop_box = root.join("drop");
        fs::create_dir_all(&inner).unwrap();
        fs::create_dir(&drop_box).unwrap();
        let mode =
            |p: &Path, m: u32| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        mode(&pass, 0o311);
        mode(&drop_box, 0o311);
        // Root reads any folder: then there is nothing to test.
        let skip = fs::read_dir(&pass).is_ok();
        let result = (!skip).then(|| {
            Dir::open(&inner)
                .and_then(|dir| dir.write_atomic(OsStr::new("a.txt"), b"in"))
                .and_then(|()| Dir::open(&drop_box))
                .and_then(|dir| dir.write_atomic(OsStr::new("b.txt"), b"box"))
        });
        mode(&pass, 0o755);
        mode(&drop_box, 0o755);
        if let Some(result) = result {
            result.unwrap();
            assert_eq!(fs::read(inner.join("a.txt")).unwrap(), b"in");
            assert_eq!(fs::read(drop_box.join("b.txt")).unwrap(), b"box");
        }
    }

    #[test]
    fn old_temp_files_of_other_writers_are_cleaned_up() {
        let _serial = SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.toml");
        let other = std::process::id().wrapping_add(1);
        let file = |n: &str| d.path().join(n);
        let old_crash = file(&format!(".a.toml.{other}.0.tmp"));
        let fresh = file(&format!(".a.toml.{other}.1.tmp"));
        let ours = file(&format!(".a.toml.{}.999999.tmp", std::process::id()));
        let unrelated = [
            file(".a.toml.notes.tmp"),
            file(&format!(".b.toml.{other}.0.tmp")),
            file("a.toml.tmp"),
        ];
        for f in [&old_crash, &fresh, &ours].into_iter().chain(&unrelated) {
            fs::write(f, "x").unwrap();
        }
        for f in [&old_crash, &ours].into_iter().chain(&unrelated) {
            age(f, 2 * 3600);
        }
        write_atomic(&path, b"new").unwrap();
        assert!(!old_crash.exists(), "an old leftover of a crash is removed");
        assert!(fresh.exists(), "another writer may still be busy");
        assert!(ours.exists(), "our own process is never cleaned up");
        for f in &unrelated {
            assert!(f.exists(), "{} is not ours to remove", f.display());
        }
    }
}
