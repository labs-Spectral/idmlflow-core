//! Only entries authorized by an immutable document manifest can enter its cache.
use crate::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

struct Slot {
    manifest_index: usize,
    // A supplied identity stays pinned after eviction, even without a host-provided digest.
    digest: Option<[u8; 32]>,
    bytes: Option<Box<[u8]>>,
}
pub(crate) struct Cache {
    slots: BTreeMap<ResourceId, Slot>,
    total: u64,
}
fn invalid(message: &str) -> EngineError {
    EngineError::new("invalid_resource", "resources", message)
}
impl Cache {
    pub fn new(manifest: &ResourceManifest) -> Self {
        let slots = manifest
            .iter()
            .enumerate()
            .map(|(manifest_index, entry)| {
                (
                    entry.resource_id.clone(),
                    Slot {
                        manifest_index,
                        digest: None,
                        bytes: None,
                    },
                )
            })
            .collect();
        Self { slots, total: 0 }
    }
    pub(crate) fn entry<'a>(
        &self,
        manifest: &'a ResourceManifest,
        id: &ResourceId,
    ) -> Option<&'a ResourceEntry> {
        manifest.get(self.slots.get(id)?.manifest_index)
    }
    pub fn get(&self, id: &ResourceId) -> Option<&[u8]> {
        self.slots.get(id)?.bytes.as_deref()
    }
    pub fn supply(
        &mut self,
        document: DocumentId,
        metadata: &PackageMetadata,
        supply: SuppliedResource,
    ) -> Result<(), EngineError> {
        if supply.generation != document.resource_generation() {
            return Err(EngineError::new(
                "stale_generation",
                "resources",
                "Resource belongs to another document generation",
            ));
        }
        let slot = self
            .slots
            .get_mut(&supply.resource_id)
            .ok_or_else(|| invalid("Resource is outside the document manifest"))?;
        let entry = &metadata.manifest[slot.manifest_index];
        if supply.byte_length != entry.byte_length
            || supply.bytes.len() as u64 != supply.byte_length.get()
        {
            return Err(invalid(
                "Manifest, declared and actual byte lengths must agree",
            ));
        }
        let retained = slot.bytes.is_some();
        let total = self
            .total
            .checked_add(if retained { 0 } else { entry.byte_length.get() })
            .filter(|n| *n <= metadata.limits.max_media_cache_bytes.get())
            .ok_or_else(|| {
                EngineError::new("limit_exceeded", "resources", "Media cache byte limit")
            })?;
        let digest = Sha256::digest(&supply.bytes);
        if entry
            .sha256
            .as_ref()
            .is_some_and(|h| !h.eq_ignore_ascii_case(&format!("{digest:x}")))
            || slot.digest.is_some_and(|d| d[..] != digest[..])
        {
            return Err(invalid("Resource SHA-256 mismatch"));
        }
        if !retained {
            slot.digest = Some(digest.into());
            slot.bytes = Some(supply.bytes.into_boxed_slice());
            self.total = total;
        }
        Ok(())
    }
    pub fn evict(
        &mut self,
        metadata: &PackageMetadata,
        ids: &[ResourceId],
    ) -> Result<(), EngineError> {
        if ids.len() as u64 > metadata.limits.max_entries.get() {
            return Err(EngineError::new(
                "limit_exceeded",
                "resources",
                "Eviction list limit",
            ));
        }
        if ids.iter().any(|id| !self.slots.contains_key(id)) {
            return Err(invalid("Resource is outside the document manifest"));
        }
        for id in ids {
            if let Some(bytes) = self
                .slots
                .get_mut(id)
                .expect("validated resource")
                .bytes
                .take()
            {
                self.total -= bytes.len() as u64;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum File<'a> {
    Manifest(&'a ResourceEntry),
    Package(&'a str, &'a [u8]),
}
pub(crate) struct Files<'a> {
    paths: BTreeMap<&'a str, Option<File<'a>>>,
    assembly: BTreeMap<&'a str, File<'a>>,
    directory: &'a str,
    names: BTreeMap<&'a str, Option<File<'a>>>,
}

type Match<'a> = Result<(File<'a>, MediaMatch), MediaPlaceholder>;

impl<'a> Files<'a> {
    pub fn new(p: &'a crate::package::Package) -> Self {
        let directory = p
            .metadata
            .document_path
            .as_deref()
            .and_then(|s| s.rfind('/').map(|i| &s[..=i]))
            .unwrap_or("");
        let mut files = Self {
            directory,
            assembly: BTreeMap::new(),
            paths: BTreeMap::new(),
            names: BTreeMap::new(),
        };
        let external = p
            .metadata
            .manifest
            .iter()
            .map(|e| (e.relative_path.as_str(), File::Manifest(e)));
        let internal = p
            .parts
            .iter()
            .map(|(path, bytes)| (path.as_str(), File::Package(path, bytes)));
        for (path, file) in external.chain(internal) {
            let local = match file {
                File::Manifest(_) if !directory.is_empty() => {
                    files.assembly.insert(path, file);
                    path.strip_prefix(directory)
                }
                _ => Some(path),
            };
            if let Some(local) = local {
                files
                    .paths
                    .entry(local)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(file));
            }
            let name = path.rsplit('/').next().unwrap();
            files
                .names
                .entry(name)
                .and_modify(|v| *v = None)
                .or_insert(Some(file));
        }
        files
    }
    pub fn resolve(&self, reference: &str, source_part: &str) -> Match<'a> {
        use MediaPlaceholder::{Ambiguous, Missing};
        let text = crate::names::decode_uri(reference).ok_or(Missing)?;
        let path = text
            .strip_prefix("file:")
            .unwrap_or(&text)
            .replace('\\', "/");
        let drive_path = if text.starts_with("file:") {
            path.strip_prefix("///")
                .or_else(|| path.strip_prefix('/'))
                .unwrap_or(&path)
        } else {
            &path
        };
        let drive = drive_path
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && drive_path.get(1..3) == Some(":/");
        let beyond_drive = if drive { &drive_path[2..] } else { &path };
        if beyond_drive.contains(':') || path.chars().any(char::is_control) || path.ends_with('/') {
            return Err(Missing);
        }
        let relative = !drive && !path.starts_with('/') && !reference.starts_with("file:");
        let pieces: Vec<_> = path
            .split('/')
            .filter(|x| !x.is_empty() && *x != ".")
            .collect();
        let Some(&name) = pieces.last() else {
            return Err(Missing);
        };
        let lookup = |key: &str, by| {
            self.paths
                .get(key)
                .map(|v| v.map(|f| (f, by)).ok_or(Ambiguous))
                .or_else(|| self.assembly.get(key).map(|f| Ok((*f, by))))
        };
        if relative {
            let mut components: Vec<_> = self
                .directory
                .split('/')
                .filter(|p| !p.is_empty())
                .collect();
            components.extend(source_part.split('/'));
            components.pop();
            for piece in &pieces {
                if *piece == ".." {
                    components.pop().ok_or(Missing)?;
                } else {
                    components.push(piece);
                }
            }
            let joined = components.join("/");
            if let Some(local) = joined.strip_prefix(self.directory) {
                if let Some(found) = self.paths.get(local) {
                    return found
                        .map(|f| (f, MediaMatch::RelativeToPart))
                        .ok_or(Ambiguous);
                }
            }
            if let Some(file) = self.assembly.get(joined.as_str()) {
                return Ok((*file, MediaMatch::RelativeToPart));
            }
        }
        if pieces.contains(&"..") {
            return Err(Missing);
        }
        // An authoring-machine prefix has no authority. Match a complete virtual path at
        // component boundaries; a bare terminal name still has to be globally unique.
        let normalized = pieces.join("/");
        let mut suffix = normalized.as_str();
        while suffix.contains('/') {
            if let Some(found) = lookup(suffix, MediaMatch::Path) {
                return found;
            }
            suffix = suffix.split_once('/').unwrap().1;
        }
        self.names
            .get(name)
            .ok_or(Missing)?
            .map(|f| (f, MediaMatch::UniqueBasename))
            .ok_or(Ambiguous)
    }
}
