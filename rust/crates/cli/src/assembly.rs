//! The collection owns a bounded index. Linked files and ZIP members are opened on demand.
use crate::{Result, check_cancel, hash};
use flate2::read::DeflateDecoder;
use idmlflow_core::{
    Limits, ResourceEntry, ResourceId, ResourceManifest, decode_zip_name, normalize_package_path,
};
use rawzip::{
    CompressionMethod, FileReader, RECOMMENDED_BUFFER_SIZE, ZipArchive, ZipArchiveEntryWayfinder,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

fn record_end(file: &File, central: u64, data_end: u64, has_descriptor: bool) -> Result<u64> {
    use std::os::unix::fs::FileExt;
    if !has_descriptor {
        return Ok(data_end);
    }
    let mut sizes = [0; 8];
    file.read_exact_at(
        &mut sizes,
        central
            .checked_add(20)
            .ok_or("Invalid ZIP central offset")?,
    )?;
    let mut marker = [0; 4];
    file.read_exact_at(&mut marker, data_end)?;
    data_end
        .checked_add(idmlflow_core::zip_descriptor_length(&sizes, &marker))
        .ok_or_else(|| "Invalid ZIP descriptor extent".into())
}

pub fn regular(path: &Path) -> Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(format!("Expected a regular file: {}", path.display()).into());
    }
    Ok(f)
}
pub fn bounded(reader: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("Byte limit exceeded".into());
    }
    Ok(bytes)
}
pub fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let f = regular(path)?;
    if f.metadata()?.len() > limit {
        return Err(format!("Byte limit: {}", path.display()).into());
    }
    bounded(f, limit)
}
pub(crate) fn open_member(root: &File, path: &Path) -> Result<File> {
    // Every component is relative to an already opened directory, even after a rename.
    let mut parent = root.try_clone()?;
    for c in path.components() {
        let std::path::Component::Normal(name) = c else {
            return Err("Invalid member path".into());
        };
        let name = CString::new(name.as_bytes())?;
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error().into());
        }
        parent = unsafe { File::from_raw_fd(fd) };
    }
    Ok(parent)
}
enum Storage {
    Directory(File),
    Archive(ZipArchive<FileReader>),
}
enum Location {
    File(PathBuf),
    Zip(ZipArchiveEntryWayfinder, CompressionMethod),
}
struct Entry {
    size: u64,
    location: Location,
}
pub struct Assembly {
    storage: Storage,
    paths: BTreeMap<String, Entry>,
    ids: BTreeMap<ResourceId, String>,
    pub documents: Vec<String>,
    pub manifest: ResourceManifest,
}
struct Index<'a> {
    limits: &'a Limits,
    names: BTreeMap<String, bool>,
    entries: BTreeMap<String, Entry>,
    metadata: u64,
    expanded: u64,
}
impl Index<'_> {
    fn add(&mut self, raw: &str, entry: Option<Entry>) -> Result<()> {
        check_cancel()?;
        if self.names.len() as u64 >= self.limits.max_entries.get() {
            return Err("Assembly entry limit".into());
        }
        self.metadata = self
            .metadata
            .checked_sub((raw.len() * 3 + 256) as u64)
            .ok_or("Assembly index metadata limit")?;
        let (path, directory) = normalize_package_path(raw)?;
        if directory && entry.is_some() {
            return Err("Expected an assembly file".into());
        }
        if self.names.insert(path.clone(), entry.is_some()).is_some() {
            return Err(format!("Duplicate normalized path {path}").into());
        }
        if let Some(e) = entry {
            if path.to_ascii_lowercase().ends_with(".zip") {
                return Err("Nested assembly archive".into());
            }
            self.expanded = self
                .expanded
                .checked_sub(e.size)
                .ok_or("Assembly expanded bytes limit")?;
            self.entries.insert(path, e);
        }
        Ok(())
    }
}
impl Assembly {
    pub fn open(input: &Path, limits: &Limits) -> Result<Self> {
        let mut idx = Index {
            limits,
            names: BTreeMap::new(),
            entries: BTreeMap::new(),
            metadata: limits.max_artifact_bytes.get(),
            expanded: limits.max_expanded_bytes.get(),
        };
        let mut namespace = "";
        let name = input.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let metadata = fs::symlink_metadata(input)?;
        let storage = if metadata.is_dir() {
            let root = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(input)?;
            let mut pending = vec![PathBuf::new()];
            while let Some(relative) = pending.pop() {
                let dir = open_member(&root, &relative)?;
                // Directory enumeration is pinned to the same descriptor used for the opens below.
                let mut scan = Directory::new(dir)?;
                while let Some(name) = scan.next()? {
                    let path = relative.join(name);
                    let member = open_member(&root, &path)?;
                    let meta = member.metadata()?;
                    let text = path.to_str().ok_or("Expected UTF-8 assembly filename")?;
                    if meta.is_dir() {
                        idx.add(text, None)?;
                        pending.push(path);
                    } else if meta.is_file() {
                        idx.add(
                            text,
                            Some(Entry {
                                size: meta.len(),
                                location: Location::File(path.clone()),
                            }),
                        )?
                    } else {
                        return Err("Unsupported special assembly file".into());
                    }
                }
            }
            Storage::Directory(root)
        } else if name.to_ascii_lowercase().ends_with(".zip") {
            let f = regular(input)?;
            limits.check_package_bytes(f.metadata()?.len())?;
            let mut buf = vec![0; RECOMMENDED_BUFFER_SIZE.min(idx.metadata as usize)];
            let archive = ZipArchive::from_file(f.try_clone()?, &mut buf)?;
            namespace = name;
            if archive.entries_hint() > limits.max_entries.get() {
                return Err("Archive entry count limit".into());
            }
            let directory_bytes = archive
                .end_offset()
                .checked_sub(archive.directory_offset())
                .ok_or("Invalid central directory offsets")?;
            idx.metadata = idx
                .metadata
                .checked_sub(directory_bytes)
                .ok_or("Assembly ZIP index limit")?;
            let mut local_buf =
                vec![0; RECOMMENDED_BUFFER_SIZE.min(limits.max_artifact_bytes.get() as usize)];
            let mut ranges = BTreeMap::new();
            let mut it = archive.entries(&mut buf);
            while let Some(entry) = it.next_entry()? {
                if entry.flags().is_encrypted() || entry.mode().is_symlink() {
                    return Err("Unsupported assembly archive member".into());
                }
                if !matches!(
                    entry.compression_method(),
                    CompressionMethod::STORE | CompressionMethod::DEFLATE
                ) || (entry.is_dir() && entry.uncompressed_size_hint() != 0)
                {
                    return Err("Unsupported assembly ZIP entry".into());
                }
                let local = archive.get_entry(entry.wayfinder())?;
                let hdr = local.local_header(&mut local_buf)?;
                let raw = entry.file_path().as_bytes();
                if hdr.file_path().as_bytes() != raw
                    || hdr.flags() != entry.flags()
                    || hdr.compression_method() != entry.compression_method()
                {
                    return Err("Conflicting assembly ZIP headers".into());
                }
                let descriptor = local.reader().data_descriptor()?;
                let matches = |a, b| a == b || descriptor.is_some() && a == 0;
                if !matches(hdr.crc32() as u64, entry.crc32() as u64)
                    || !matches(hdr.compressed_size_hint(), entry.compressed_size_hint())
                    || !matches(hdr.uncompressed_size_hint(), entry.uncompressed_size_hint())
                    || descriptor.is_some_and(|d| {
                        (d.crc32(), d.compressed_size(), d.uncompressed_size())
                            != (
                                entry.crc32(),
                                entry.compressed_size_hint(),
                                entry.uncompressed_size_hint(),
                            )
                    })
                {
                    return Err("Inconsistent assembly ZIP sizes or CRC".into());
                }
                let (_, data_end) = local.compressed_data_range();
                let end = record_end(
                    &f,
                    entry.central_directory_offset(),
                    data_end,
                    descriptor.is_some(),
                )?;
                if end > archive.directory_offset()
                    || ranges.insert(entry.local_header_offset(), end).is_some()
                {
                    return Err("Overlapping assembly ZIP entries".into());
                }
                let raw = decode_zip_name(raw, entry.flags().is_utf8())?;
                let location = Location::Zip(entry.wayfinder(), entry.compression_method());
                idx.add(
                    &raw,
                    (!entry.is_dir()).then_some(Entry {
                        size: entry.uncompressed_size_hint(),
                        location,
                    }),
                )?;
            }
            let mut last = 0;
            for (start, end) in ranges {
                if start < last {
                    return Err("Overlapping assembly ZIP entries".into());
                }
                last = end;
            }
            if idx.names.len() as u64 != archive.entries_hint() {
                return Err("Archive entry count mismatch".into());
            }
            Storage::Archive(archive)
        } else if metadata.is_file() && name.to_ascii_lowercase().ends_with(".idml") {
            idx.add(
                name,
                Some(Entry {
                    size: metadata.len(),
                    location: Location::File(name.into()),
                }),
            )?;
            Storage::Directory(File::open(
                input
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new(".")),
            )?)
        } else {
            return Err("Select an IDML, assembly directory or assembly ZIP".into());
        };
        let mut parents = BTreeSet::new();
        for path in idx.names.keys() {
            if let Some((parent, _)) = path.rsplit_once('/') {
                parents.insert(parent);
            }
        }
        for parent in parents {
            let mut current = Some(parent);
            while let Some(p) = current {
                if idx.names.get(p) == Some(&true) {
                    return Err("Assembly file is also a directory".into());
                }
                current = p.rsplit_once('/').map(|v| v.0);
            }
        }
        let mut documents = vec![];
        let mut ids = BTreeMap::new();
        let mut manifest = vec![];
        for (path, e) in &idx.entries {
            if path.to_ascii_lowercase().ends_with(".idml") {
                documents.push(path.clone());
                continue;
            }
            let id = ResourceId(hash(&serde_json::to_vec(&[namespace, path])?));
            ids.insert(id.clone(), path.clone());
            manifest.push(ResourceEntry {
                resource_id: id,
                relative_path: path.clone(),
                byte_length: e.size.try_into()?,
                sha256: None,
            });
        }
        if documents.is_empty() {
            return Err("Assembly contains no IDML".into());
        }
        Ok(Self {
            storage,
            paths: idx.entries,
            ids,
            manifest,
            documents,
        })
    }
    pub fn resource(&self, id: &ResourceId, limit: u64) -> Result<Vec<u8>> {
        self.read(self.ids.get(id).ok_or("Unknown manifest identity")?, limit)
    }
    pub fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        check_cancel()?;
        let e = self.paths.get(path).ok_or("Unknown assembly member")?;
        if e.size > limit {
            return Err(format!("Assembly member exceeds byte limit: {path}").into());
        }
        let bytes = match (&self.storage, &e.location) {
            (Storage::Directory(root), Location::File(name)) => {
                let f = open_member(root, name)?;
                if !f.metadata()?.is_file() {
                    return Err("Resource is no longer regular".into());
                }
                bounded(f, e.size)?
            }
            (Storage::Archive(archive), Location::Zip(w, method)) => {
                let entry = archive.get_entry(*w)?;
                match *method {
                    CompressionMethod::STORE => {
                        bounded(entry.verifying_reader(entry.reader()), e.size)?
                    }
                    CompressionMethod::DEFLATE => bounded(
                        entry.verifying_reader(DeflateDecoder::new(entry.reader())),
                        e.size,
                    )?,
                    _ => return Err("Unsupported assembly compression".into()),
                }
            }
            _ => unreachable!(),
        };
        if bytes.len() as u64 != e.size {
            return Err("Assembly member size changed".into());
        }
        Ok(bytes)
    }
}

// fdopendir owns the descriptor after success. readdir names are copied before the next call.
pub(super) struct Directory(*mut libc::DIR);
impl Directory {
    pub(super) fn new(file: File) -> Result<Self> {
        use std::os::fd::IntoRawFd;
        let fd = file.into_raw_fd();
        let dir = unsafe { libc::fdopendir(fd) };
        if dir.is_null() {
            let e = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(e.into());
        }
        Ok(Self(dir))
    }
    pub(super) fn next(&mut self) -> Result<Option<std::ffi::OsString>> {
        loop {
            #[cfg(target_os = "macos")]
            let errno = unsafe { libc::__error() };
            #[cfg(target_os = "linux")]
            let errno = unsafe { libc::__errno_location() };
            unsafe { *errno = 0 };
            let entry = unsafe { libc::readdir(self.0) };
            if entry.is_null() {
                let err = io::Error::last_os_error();
                return if err.raw_os_error() == Some(0) {
                    Ok(None)
                } else {
                    Err(err.into())
                };
            }
            let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name != b"." && name != b".." {
                return Ok(Some(std::ffi::OsStr::from_bytes(name).into()));
            }
        }
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        unsafe { libc::closedir(self.0) };
    }
}

#[cfg(test)]
mod extent_tests {
    use super::*;

    #[test]
    fn streamed_member_extent_reaches_the_following_local_header() {
        use std::{io::Write, process::Command};
        let generator = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/fixtures/synthetic/package/generate.py");
        let bytes = Command::new("python3")
            .args([generator.to_str().unwrap(), "descriptors"])
            .output()
            .unwrap();
        assert!(bytes.status.success());
        let path = std::env::temp_dir().join(format!("idmlflow-descriptor-{}", std::process::id()));
        let mut f = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        fs::remove_file(path).unwrap();
        f.write_all(&bytes.stdout).unwrap();
        let mut buf = vec![0; RECOMMENDED_BUFFER_SIZE];
        let zip = ZipArchive::from_file(f.try_clone().unwrap(), &mut buf).unwrap();
        let mut entries = zip.entries(&mut buf);
        let first = entries.next_entry().unwrap().unwrap();
        assert!(first.flags().has_data_descriptor());
        let data_end = zip
            .get_entry(first.wayfinder())
            .unwrap()
            .compressed_data_range()
            .1;
        let end = record_end(&f, first.central_directory_offset(), data_end, true).unwrap();
        let next = entries
            .next_entry()
            .unwrap()
            .map_or(zip.directory_offset(), |e| e.local_header_offset());
        assert_eq!(end, next);
    }
}
