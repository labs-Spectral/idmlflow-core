//! One exclusive rename publishes every closed file in a book at once.
use crate::{Result, check_cancel, hash};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::{CStr, CString},
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
// The caller owns the contents of the mode-0700 namespace. Other publishers
// may independently rename public siblings and create final names.
pub struct OutputDir {
    directory: File,
    device: u64,
    inode: u64,
    max_entries: u64,
    cleanup: RefCell<Option<UnresolvedNamespace>>,
}
#[derive(Debug)]
pub struct UnresolvedNamespace {
    identity: (u64, u64),
    failure: Box<dyn std::error::Error>,
    operation: Option<Box<dyn std::error::Error>>,
}
impl std::fmt::Display for UnresolvedNamespace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Private staging cleanup unresolved for device {}, inode {}: {}",
            self.identity.0, self.identity.1, self.failure
        )?;
        if let Some(error) = &self.operation {
            write!(f, " (operation: {error})")?
        }
        Ok(())
    }
}
impl std::error::Error for UnresolvedNamespace {}
impl OutputDir {
    pub fn open(path: &Path, max_entries: u64) -> Result<Self> {
        std::fs::create_dir_all(path)?;
        let directory = File::open(path)?;
        volume(&directory)?;
        let stat = directory.metadata()?;
        Ok(Self {
            directory,
            device: stat.dev(),
            inode: stat.ino(),
            max_entries,
            cleanup: RefCell::new(None),
        })
    }
    // Destructors also run on early operation errors. Observe every cleanup
    // result before the caller can report success or advance the collection.
    pub fn checked<T>(&self, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        let result = operation();
        if let Some(mut error) = self.cleanup.take() {
            error.operation = result.err();
            Err(Box::new(error))
        } else {
            result
        }
    }
    pub fn publication(&self, name: &str) -> String {
        match descriptor_path(&self.directory) {
            Ok(path) => path.join(name).display().to_string(),
            Err(_) => format!(
                "{name} (published in directory device {}, inode {})",
                self.device, self.inode
            ),
        }
    }
    pub fn plan(&self, documents: &[String]) -> Result<Vec<String>> {
        let dir = PrivateDir::new(self)?;
        let mut reservations = Names {
            dir,
            created: vec![],
        };
        let mut result = vec![];
        // Assembly indexes sort original paths, so assignments are repeatable.
        for path in documents {
            check_cancel()?;
            let stem = Path::new(path)
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or("Invalid book name")?;
            if stem != "." && stem != ".." && reservations.reserve(stem)? {
                result.push(stem.to_owned());
                continue;
            }
            let digest = hash(path.as_bytes());
            for suffix in 0..=documents.len() {
                let name = if suffix == 0 {
                    format!("book-{digest}")
                } else {
                    format!("book-{digest}-{suffix}")
                };
                if reservations.reserve(&name)? {
                    result.push(name);
                    break;
                }
            }
        }
        if result.len() != documents.len() {
            return Err("Filesystem cannot represent distinct book names".into());
        }
        Ok(result)
    }
}
fn descriptor_path(file: &File) -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    let path = {
        let mut buf = [0i8; libc::PATH_MAX as usize];
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) } < 0 {
            return Err(io::Error::last_os_error().into());
        }
        PathBuf::from(std::ffi::OsStr::from_bytes(
            unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_bytes(),
        ))
    };
    #[cfg(target_os = "linux")]
    let path = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    let selected = std::fs::symlink_metadata(&path)?;
    let held = file.metadata()?;
    if (selected.dev(), selected.ino()) != (held.dev(), held.ino()) {
        return Err("Directory moved during path resolution".into());
    }
    Ok(path)
}
fn entry_identity(parent: &File, name: &CStr) -> io::Result<(u64, u64)> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    let st = unsafe { st.assume_init() };
    Ok((st.st_dev as u64, st.st_ino as u64))
}
struct PrivateDir<'a> {
    directory: File,
    output: &'a OutputDir,
    name: CString,
    identity: (u64, u64),
}
impl<'a> PrivateDir<'a> {
    fn new(output: &'a OutputDir) -> Result<Self> {
        Self::create_with(output, crate::assembly::open_member)
    }
    fn create_with(
        output: &'a OutputDir,
        open: impl FnOnce(&File, &Path) -> Result<File>,
    ) -> Result<Self> {
        let parent = &output.directory;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (name, identity) = loop {
            let name = format!(
                ".idmlflow-stage-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let c = CString::new(name.as_str())?;
            if unsafe { libc::mkdirat(parent.as_raw_fd(), c.as_ptr(), 0o700) } == 0 {
                // mkdirat has no returned descriptor. Establish identity while
                // the caller owns the new name, then require the opened inode.
                let identity = entry_identity(parent, &c)?;
                break (c, identity);
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e.into());
            }
        };
        // Until we own an opened, verified directory, we cannot safely remove a name.
        let path = Path::new(std::ffi::OsStr::from_bytes(name.as_bytes()));
        let directory = open(parent, path).map_err(|e| {
            format!(
                "Cannot establish private staging ownership for {}: {e}",
                path.display()
            )
        })?;
        let meta = directory.metadata()?;
        if (meta.dev(), meta.ino()) != identity
            || !meta.is_dir()
            || meta.uid() != unsafe { libc::geteuid() }
            || meta.mode() & 0o077 != 0
        {
            return Err("A private staging directory must belong to the invoking user".into());
        }
        Ok(Self {
            directory,
            output,
            name,
            identity,
        })
    }
    fn remove_if_owned(&self, parent: &File, name: &CStr) -> Result<bool> {
        match entry_identity(parent, name) {
            Ok(id) if id == self.identity => {
                // The caller owns this final identity-check/unlink interval.
                unlink(parent, name, libc::AT_REMOVEDIR)?;
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    fn remove(&self) -> Result<()> {
        if self.remove_if_owned(&self.output.directory, &self.name)? {
            return Ok(());
        }
        // The shell moved. Open its actual parent through the held directory,
        // even when the parent itself moved and its absolute path is unavailable.
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                c"..".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let parent = unsafe { File::from_raw_fd(fd) };
        // A known basename avoids inventorying a wide public directory. Full
        // path resolution is optional; all removals use the held parent FD.
        if self.remove_if_owned(&parent, &self.name)? {
            return Ok(());
        }
        if let Ok(path) = descriptor_path(&self.directory)
            && let Some(name) = path.file_name()
            && self.remove_if_owned(&parent, &CString::new(name.as_bytes())?)?
        {
            return Ok(());
        }
        let mut entries = crate::assembly::Directory::new(parent.try_clone()?)?;
        for _ in 0..self.output.max_entries {
            check_cancel()?;
            let Some(name) = entries.next()? else {
                return Err("Owned staging shell not found in its current parent".into());
            };
            if self.remove_if_owned(&parent, &CString::new(name.as_bytes())?)? {
                return Ok(());
            }
        }
        Err(format!(
            "Moved staging shell lookup reached engine.maxEntries={}",
            self.output.max_entries
        )
        .into())
    }

    fn record_failure(&self, failure: Box<dyn std::error::Error>) {
        self.output
            .cleanup
            .borrow_mut()
            .get_or_insert_with(|| UnresolvedNamespace {
                identity: self.identity,
                failure,
                operation: None,
            });
    }
}
impl Drop for PrivateDir<'_> {
    fn drop(&mut self) {
        if let Err(e) = self.remove() {
            self.record_failure(e)
        }
    }
}
fn unlink(parent: &File, name: &std::ffi::CStr, flags: i32) -> Result<()> {
    if unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}
struct Names<'a> {
    dir: PrivateDir<'a>,
    created: Vec<CString>,
}
impl Names<'_> {
    fn reserve(&mut self, name: &str) -> Result<bool> {
        let c = CString::new(name)?;
        let fd = unsafe {
            libc::openat(
                self.dir.directory.as_raw_fd(),
                c.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_WRONLY,
                0o600 as libc::c_int,
            )
        };
        if fd < 0 {
            let e = io::Error::last_os_error();
            return if matches!(e.raw_os_error(), Some(libc::EEXIST | libc::ENAMETOOLONG)) {
                Ok(false)
            } else {
                Err(e.into())
            };
        }
        drop(unsafe { File::from_raw_fd(fd) });
        self.created.push(c);
        Ok(true)
    }
}
impl Drop for Names<'_> {
    fn drop(&mut self) {
        for c in &self.created {
            if let Err(e) = unlink(&self.dir.directory, c, 0) {
                self.dir.record_failure(e)
            }
        }
    }
}
pub struct Stage<'a> {
    parent: &'a File,
    container: PrivateDir<'a>,
    directory: File,
    created: Vec<(PathBuf, i32)>,
    remaining: u64,
    files: BTreeMap<String, Value>,
    published: bool,
}
impl<'a> Stage<'a> {
    pub fn new(root: &'a OutputDir, limit: u64) -> Result<Self> {
        let container = PrivateDir::new(root)?;
        if unsafe { libc::mkdirat(container.directory.as_raw_fd(), c"book".as_ptr(), 0o700) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
        let directory = match crate::assembly::open_member(&container.directory, Path::new("book"))
        {
            Ok(f) => f,
            Err(e) => {
                unlink(&container.directory, c"book", libc::AT_REMOVEDIR)?;
                return Err(e);
            }
        };
        Ok(Self {
            parent: &root.directory,
            container,
            directory,
            created: vec![],
            remaining: limit,
            files: BTreeMap::new(),
            published: false,
        })
    }
    pub fn write(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        let rel = Path::new(name);
        if rel.as_os_str().is_empty()
            || rel.components().any(|p| !matches!(p, Component::Normal(_)))
            || name.contains(['\\', ':', '\0'])
        {
            return Err("Invalid output filename".into());
        }
        self.remaining = self
            .remaining
            .checked_sub(bytes.len() as u64)
            .ok_or("Aggregate book output limit")?;
        let mut parent = self.directory.try_clone()?;
        let mut prefix = PathBuf::new();
        for component in rel.parent().unwrap().components() {
            let Component::Normal(dir) = component else {
                unreachable!()
            };
            let c = CString::new(dir.as_bytes())?;
            prefix.push(dir);
            if unsafe { libc::mkdirat(parent.as_raw_fd(), c.as_ptr(), 0o700) } == 0 {
                self.created.push((prefix.clone(), libc::AT_REMOVEDIR));
            } else {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e.into());
                }
            }
            parent = crate::assembly::open_member(&parent, Path::new(dir))?;
        }
        let filename = CString::new(rel.file_name().ok_or("Missing filename")?.as_bytes())?;
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                filename.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_int,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let mut file = unsafe { File::from_raw_fd(fd) };
        self.created.push((rel.to_owned(), 0));
        file.write_all(bytes)?;
        file.flush()?;
        drop(file);
        self.files.insert(
            name.to_owned(),
            json!({"sha256":hash(bytes),"byteLength":bytes.len()}),
        );
        Ok(())
    }
    pub fn manifest(
        &mut self,
        source: &str,
        source_hash: &str,
        diagnostics: &Value,
        settings: &Value,
    ) -> Result<()> {
        let bytes = serde_json::to_vec(
            &json!({"schemaVersion":1,"source":source,"sourceHash":source_hash,"files":self.files,"diagnostics":diagnostics,"settings":settings}),
        )?;
        self.write("manifest.json", &bytes)
    }
    pub fn commit(mut self, name: &str) -> Result<()> {
        if name.is_empty()
            || Path::new(name).components().count() != 1
            || !matches!(
                Path::new(name).components().next(),
                Some(Component::Normal(_))
            )
        {
            return Err("Invalid final directory name".into());
        }
        let to = CString::new(name)?;
        let fd = self.parent.as_raw_fd();
        // Single supervisor thread. This acquire load starts commit if cancellation
        // has not yet won; a subsequent notification stops the next book.
        check_cancel()?;
        #[cfg(target_os = "macos")]
        let rc = unsafe {
            libc::renameatx_np(
                self.container.directory.as_raw_fd(),
                c"book".as_ptr(),
                fd,
                to.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        #[cfg(target_os = "linux")]
        let rc = unsafe {
            libc::renameat2(
                self.container.directory.as_raw_fd(),
                c"book".as_ptr(),
                fd,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error().into());
        }
        self.published = true;
        Ok(())
    }
}
impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        let cleanup = (|| -> Result<()> {
            for (path, flags) in self.created.iter().rev() {
                let parent = crate::assembly::open_member(&self.directory, path.parent().unwrap())?;
                let component = CString::new(path.file_name().unwrap().as_bytes())?;
                if unsafe { libc::unlinkat(parent.as_raw_fd(), component.as_ptr(), *flags) } != 0 {
                    return Err(io::Error::last_os_error().into());
                }
            }
            unlink(&self.container.directory, c"book", libc::AT_REMOVEDIR)
        })();
        if let Err(e) = cleanup {
            self.container.record_failure(e)
        }
    }
}
fn volume(parent: &File) -> Result<()> {
    let mut stat = std::mem::MaybeUninit::uninit();
    if unsafe { libc::fstatfs(parent.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let stat = unsafe { stat.assume_init() };
    #[cfg(target_os = "macos")]
    let local = stat.f_flags & libc::MNT_LOCAL as u32 != 0
        && unsafe { std::ffi::CStr::from_ptr(stat.f_fstypename.as_ptr()) }.to_bytes() == b"apfs";
    #[cfg(target_os = "linux")]
    let local = matches!(
        stat.f_type as u64,
        0xef53 | 0x794c7630 | 0x58465342 | 0x9123683e | 0x01021994
    );
    if !local {
        return Err("Unsupported local filesystem for exclusive book publication".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::{
        os::unix::fs::{MetadataExt, symlink},
        sync::Barrier,
    };
    #[test]
    fn private_book_follows_its_held_container() {
        let _guard = crate::SIGNAL_TEST.lock().unwrap();
        let root = std::env::temp_dir().join(format!("idmlflow-container-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let output = OutputDir::open(&root, 100).unwrap();
        let mut stage = Stage::new(&output, 8192).unwrap();
        stage.write("document.md", b"complete").unwrap();
        let shell = descriptor_path(&stage.container.directory).unwrap();
        fs::rename(&shell, root.join("moved-shell")).unwrap();
        fs::create_dir(&shell).unwrap();
        fs::write(shell.join("other"), b"kept").unwrap();
        stage.commit("Book").unwrap();
        assert_eq!(
            fs::read(root.join("Book/document.md")).unwrap(),
            b"complete"
        );
        assert_eq!(fs::read(shell.join("other")).unwrap(), b"kept");
        assert!(!root.join("moved-shell").exists());
        let err = PrivateDir::create_with(&output, |parent, name| {
            let path = descriptor_path(parent)?.join(name);
            fs::rename(&path, root.join("created-shell"))?;
            fs::create_dir(&path)?;
            Err("controlled open failure".into())
        });
        assert!(err.is_err());
        assert_eq!(
            fs::read_dir(&root).unwrap().count(),
            4,
            "unverified constructor path remains untouched"
        );
        let substitute = PrivateDir::create_with(&output, |parent, name| {
            use std::os::unix::fs::PermissionsExt;
            let path = descriptor_path(parent)?.join(name);
            fs::rename(&path, root.join("original-shell"))?;
            fs::create_dir(&path)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
            crate::assembly::open_member(parent, name)
        });
        assert!(substitute.is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 6);
        fs::remove_dir_all(root).unwrap()
    }
    // Build and remove the test tree one component at a time on both hosts.
    fn deep_parent(root: &File) -> (Vec<File>, CString) {
        let component = CString::new("d".repeat(210)).unwrap();
        let path = Path::new(std::ffi::OsStr::from_bytes(component.as_bytes()));
        let mut ancestors = vec![root.try_clone().unwrap()];
        for _ in 0..=(libc::PATH_MAX as usize / 210) {
            let parent = ancestors.last().unwrap();
            assert_eq!(
                unsafe { libc::mkdirat(parent.as_raw_fd(), component.as_ptr(), 0o700) },
                0
            );
            ancestors.push(crate::assembly::open_member(parent, path).unwrap());
        }
        (ancestors, component)
    }
    fn remove_deep(ancestors: &[File], component: &CStr) {
        for parent in ancestors[..ancestors.len() - 1].iter().rev() {
            unlink(parent, component, libc::AT_REMOVEDIR).unwrap()
        }
    }
    fn move_shell(shell: &PrivateDir<'_>, parent: &File, name: &CStr) {
        assert_eq!(
            unsafe {
                libc::renameat(
                    shell.output.directory.as_raw_fd(),
                    shell.name.as_ptr(),
                    parent.as_raw_fd(),
                    name.as_ptr(),
                )
            },
            0
        )
    }
    #[test]
    fn moved_shell_cleanup_uses_its_deep_current_parent_and_keeps_replacement() {
        let _guard = crate::SIGNAL_TEST.lock().unwrap();
        let root = std::env::temp_dir().join(format!("idmlflow-deep-moved-{}", std::process::id()));
        let output = OutputDir::open(&root, 100).unwrap();
        let (ancestors, component) = deep_parent(&output.directory);
        let deep = ancestors.last().unwrap();
        let shell = PrivateDir::new(&output).unwrap();
        let slot = descriptor_path(&shell.directory).unwrap();
        move_shell(&shell, deep, c"moved");
        fs::create_dir(&slot).unwrap();
        let replacement = fs::metadata(&slot).unwrap();
        output
            .checked(|| {
                drop(shell);
                Ok(())
            })
            .unwrap();
        assert_eq!(
            entry_identity(deep, c"moved").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(fs::metadata(&slot).unwrap().ino(), replacement.ino());
        remove_deep(&ancestors, &component);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn bounded_deep_search_stops_collection_and_preserves_committed_book() {
        let _guard = crate::SIGNAL_TEST.lock().unwrap();
        for retain_name in [true, false] {
            let root = std::env::temp_dir().join(format!(
                "idmlflow-moved-limit-{}-{retain_name}",
                std::process::id()
            ));
            let output = OutputDir::open(&root, 1).unwrap();
            let (ancestors, component) = deep_parent(&output.directory);
            let deep = ancestors.last().unwrap();
            let mut stages = BTreeMap::new();
            for label in [c"first", c"second"] {
                let mut stage = Stage::new(&output, 8192).unwrap();
                stage.write("document.md", b"completed").unwrap();
                let name = if retain_name {
                    stage.container.name.clone()
                } else {
                    label.to_owned()
                };
                move_shell(&stage.container, deep, &name);
                stages.insert(name, stage);
            }
            // Select the second actual directory entry. With a one-entry budget
            // it is reachable only by verified basename when that name survives.
            let mut scan = crate::assembly::Directory::new(deep.try_clone().unwrap()).unwrap();
            let first = CString::new(scan.next().unwrap().unwrap().as_bytes()).unwrap();
            let second = CString::new(scan.next().unwrap().unwrap().as_bytes()).unwrap();
            let first_identity = entry_identity(deep, &first).unwrap();
            let identity = entry_identity(deep, &second).unwrap();
            let mut stage = stages.remove(&second);
            if retain_name {
                output
                    .checked(|| stage.take().unwrap().commit("Book"))
                    .unwrap();
                assert_eq!(
                    entry_identity(deep, &second).unwrap_err().kind(),
                    io::ErrorKind::NotFound
                );
            } else {
                let books = [String::from("Book"), String::from("Later")];
                let mut attempts = 0;
                let error = crate::run_collection(books.iter().zip(&books), |_, name| {
                    output.checked(|| {
                        attempts += 1;
                        stage.take().unwrap().commit(name)
                    })
                })
                .unwrap_err();
                let cleanup = error.downcast_ref::<UnresolvedNamespace>().unwrap();
                assert_eq!(cleanup.identity, identity);
                assert!(cleanup.to_string().contains("engine.maxEntries=1"));
                assert_eq!(attempts, 1);
                assert_eq!(entry_identity(deep, &second).unwrap(), identity);
                unlink(deep, &second, libc::AT_REMOVEDIR).unwrap();
            }
            assert_eq!(
                fs::read(root.join("Book/document.md")).unwrap(),
                b"completed"
            );
            assert_eq!(entry_identity(deep, &first).unwrap(), first_identity);
            output
                .checked(|| {
                    drop(stages);
                    Ok(())
                })
                .unwrap();
            remove_deep(&ancestors, &component);
            fs::remove_dir_all(root).unwrap()
        }
    }
    #[test]
    fn final_syscall_refuses_late_empty_directory_and_dangling_link() {
        let path = std::env::temp_dir().join(format!("idmlflow-exclusive-{}", std::process::id()));
        let _guard = crate::SIGNAL_TEST.lock().unwrap();
        fs::create_dir(&path).unwrap();
        let output = OutputDir::open(&path, 100).unwrap();
        for dangling in [false, true] {
            let mut stage = Stage::new(&output, 8192).unwrap();
            for file in ["document.md", "receipt.json", "manifest.json"] {
                stage.write(file, b"closed").unwrap();
            }
            let dest = path.join("Book");
            let barrier = Barrier::new(2);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    if dangling {
                        symlink("absent", &dest).unwrap()
                    } else {
                        fs::create_dir(&dest).unwrap()
                    }
                    barrier.wait();
                });
                barrier.wait();
                let before = fs::symlink_metadata(&dest).unwrap();
                assert!(stage.commit("Book").is_err());
                let after = fs::symlink_metadata(&dest).unwrap();
                assert_eq!((before.dev(), before.ino()), (after.dev(), after.ino()));
            });
            assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
            if dangling {
                assert_eq!(fs::read_link(&dest).unwrap(), Path::new("absent"));
                fs::remove_file(dest).unwrap()
            } else {
                assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
                fs::remove_dir(dest).unwrap()
            }
        }
        // A selected output directory can be renamed while conversion is running.
        let root = path.join("selected");
        fs::create_dir(&root).unwrap();
        let selected = OutputDir::open(&root, 100).unwrap();
        let mut stage = Stage::new(&selected, 8192).unwrap();
        let moved = path.join("moved");
        fs::rename(&root, &moved).unwrap();
        stage.write("nested/document.md", b"complete").unwrap();
        stage.commit("Book").unwrap();
        assert_eq!(
            fs::read(moved.join("Book/nested/document.md")).unwrap(),
            b"complete"
        );
        assert!(!root.exists());
        fs::remove_dir_all(moved).unwrap();
        let mut stage = Stage::new(&output, 8192).unwrap();
        for file in ["document.md", "receipt.json", "manifest.json"] {
            stage.write(file, b"complete").unwrap();
        }
        crate::cancel(libc::SIGINT);
        assert!(stage.commit("Uncommitted").is_err());
        crate::CANCELLED.store(false, Ordering::SeqCst);
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
        fs::remove_dir(path).unwrap()
    }
}
