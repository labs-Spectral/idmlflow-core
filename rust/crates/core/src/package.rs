use crate::{xml::XmlBudget, *};
use flate2::{Decompress, FlushDecompress, Status};
use rawzip::{CompressionMethod, ZipArchive, ZipFileHeaderRecord, ZipSliceArchive, ZipSliceEntry};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Package {
    pub source: Arc<[u8]>,
    pub metadata: Arc<PackageMetadata>,
    pub parts: BTreeMap<String, Arc<Vec<u8>>>,
    pub xml: BTreeMap<String, Arc<XmlArena>>,
}
fn invalid(err: impl std::fmt::Display) -> EngineError {
    EngineError::input(err.to_string())
}
fn safe(n: u64) -> Result<SafeInteger, EngineError> {
    n.try_into().map_err(|_| EngineError::limit("JSON integer"))
}
pub fn path(name: &str) -> Result<(String, bool), EngineError> {
    let normalized = name.replace('\\', "/");
    if normalized.starts_with('/')
        || normalized.contains(':')
        || normalized.chars().any(char::is_control)
    {
        return Err(EngineError::input("Invalid package path"));
    }
    let mut parts = Vec::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => (),
            ".." => return Err(EngineError::input("Parent path component")),
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        return Err(EngineError::input("Empty package path"));
    }
    Ok((parts.join("/"), normalized.ends_with('/')))
}

pub fn decode_name(raw: &[u8], utf8: bool) -> Result<Cow<'_, str>, EngineError> {
    if utf8 || raw.is_ascii() {
        return std::str::from_utf8(raw).map(Cow::Borrowed).map_err(invalid);
    }
    Ok(Cow::Owned(
        raw.iter()
            .map(|&b| {
                if b < 128 {
                    b as char
                } else {
                    CP437[(b - 128) as usize]
                }
            })
            .collect(),
    ))
}

fn inflate(data: &[u8], budget: u64) -> Result<Vec<u8>, EngineError> {
    let mut decoder = Decompress::new(false);
    let mut out = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let previous = decoder.total_in();
        let produced = decoder.total_out();
        let capacity = buf
            .len()
            .min(usize::try_from(budget - produced + 1).unwrap_or(usize::MAX));
        let status = decoder
            .decompress(
                &data[previous as usize..],
                &mut buf[..capacity],
                FlushDecompress::None,
            )
            .map_err(invalid)?;
        if decoder.total_out() > budget {
            return Err(EngineError::limit("Actual ZIP expansion"));
        }
        out.extend_from_slice(&buf[..(decoder.total_out() - produced) as usize]);
        if status == Status::StreamEnd {
            return if decoder.total_in() == data.len() as u64 {
                Ok(out)
            } else {
                Err(EngineError::input("Trailing compressed bytes"))
            };
        }
        if previous == decoder.total_in() && produced == decoder.total_out() {
            return Err(EngineError::input("Incomplete DEFLATE stream"));
        }
    }
}

fn validate_manifest(
    manifest: &mut ResourceManifest,
    limits: &Limits,
    path_bytes: usize,
) -> Result<(), EngineError> {
    if manifest.len() as u64 > limits.max_entries.get() {
        return Err(EngineError::limit("Manifest entries"));
    }
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut metadata_left = limits
        .max_artifact_bytes
        .get()
        .checked_sub(path_bytes as u64)
        .ok_or_else(|| EngineError::limit("Assembly document path"))?;
    for entry in manifest {
        let size = entry
            .relative_path
            .len()
            .saturating_add(entry.resource_id.0.len().saturating_mul(2))
            .saturating_add(entry.sha256.as_ref().map_or(0, String::len))
            .saturating_add(128);
        metadata_left = metadata_left
            .checked_sub(size as u64)
            .ok_or_else(|| EngineError::limit("Resource manifest metadata"))?;
        if entry.relative_path.ends_with(['/', '\\']) {
            return Err(EngineError::new(
                "invalid_manifest",
                "open",
                "Expected a resource file",
            ));
        }
        entry.relative_path = path(&entry.relative_path)?.0;
        if entry.resource_id.0.is_empty()
            || !ids.insert(&entry.resource_id)
            || !names.insert(&entry.relative_path)
            || entry
                .sha256
                .as_ref()
                .is_some_and(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(EngineError::new(
                "invalid_manifest",
                "open",
                "Invalid resource identity, path or SHA-256",
            ));
        }
    }
    Ok(())
}

fn directory_is_utf8(
    archive: &ZipSliceArchive<&[u8]>,
    max_entries: PositiveLimit,
) -> Result<bool, EngineError> {
    if archive.entries_hint() > max_entries.get() {
        return Err(EngineError::limit("ZIP entries"));
    }
    // The reference opens the central directory as UTF-8, retrying unflagged names
    // in CP437 if the archive cannot be opened in that encoding (E002).
    let mut names_utf8 = true;
    let mut directory = archive.entries();
    let mut count = 0;
    while let Some(entry) = directory.next_entry().map_err(invalid)? {
        count += 1;
        if count > max_entries.get() {
            return Err(EngineError::limit("ZIP entries"));
        }
        if std::str::from_utf8(entry.file_path().as_bytes()).is_err() {
            if entry.flags().is_utf8() {
                return Err(EngineError::input("Invalid UTF-8 ZIP filename"));
            }
            names_utf8 = false;
        }
    }
    if count != archive.entries_hint() {
        return Err(EngineError::input("Inconsistent ZIP entry count"));
    }
    Ok(names_utf8)
}

fn validate_local_header(
    entry: &ZipFileHeaderRecord<'_>,
    local: &ZipSliceEntry<'_>,
) -> Result<(), EngineError> {
    let h = local.local_header();
    if h.file_path().as_bytes() != entry.file_path().as_bytes()
        || h.flags() != entry.flags()
        || h.compression_method() != entry.compression_method()
    {
        return Err(EngineError::input("Local and central ZIP headers disagree"));
    }
    let crc = entry.crc32();
    let compressed = entry.compressed_size_hint();
    let declared = entry.uncompressed_size_hint();
    let descriptor = local.data_descriptor().map_err(invalid)?;
    let matches =
        |local: u64, central: u64| local == central || (descriptor.is_some() && local == 0);
    if !matches(u64::from(h.crc32()), u64::from(crc))
        || !matches(h.compressed_size_hint(), compressed)
        || !matches(h.uncompressed_size_hint(), declared)
    {
        return Err(EngineError::input("Inconsistent ZIP sizes or CRC"));
    }
    if let Some(d) = descriptor
        && (d.crc32(), d.compressed_size(), d.uncompressed_size()) != (crc, compressed, declared)
    {
        return Err(EngineError::input("ZIP data descriptor mismatch"));
    }
    Ok(())
}

// rawzip verifies descriptor contents, but its compressed data range excludes the descriptor.
fn record_end(
    bytes: &[u8],
    entry: &ZipFileHeaderRecord<'_>,
    local: &ZipSliceEntry<'_>,
) -> Result<u64, EngineError> {
    let (_, end) = local.compressed_data_range();
    if !entry.flags().has_data_descriptor() {
        return Ok(end);
    }
    let central = bytes
        .get(entry.central_directory_offset() as usize..)
        .ok_or_else(|| EngineError::input("Invalid central header offset"))?;
    let sizes = central
        .get(20..28)
        .ok_or_else(|| EngineError::input("Truncated central header"))?;
    let tail = bytes
        .get(end as usize..)
        .ok_or_else(|| EngineError::input("Invalid descriptor offset"))?;
    let marker = tail
        .get(..4)
        .ok_or_else(|| EngineError::input("Truncated ZIP descriptor"))?;
    Ok(end + zip_descriptor_length(sizes.try_into().unwrap(), marker.try_into().unwrap()))
}

/// Size of a data descriptor following a validated ZIP member's compressed bytes.
pub fn zip_descriptor_length(central_sizes: &[u8; 8], marker: &[u8; 4]) -> u64 {
    let wide = central_sizes
        .chunks_exact(4)
        .any(|field| field == [0xff; 4]);
    (if wide { 20 } else { 12 }) + if marker == b"PK\x07\x08" { 4 } else { 0 }
}

impl Package {
    pub(crate) fn read(
        bytes: &[u8],
        resources: OpenResources,
        limits: Limits,
    ) -> Result<Self, EngineError> {
        limits.check_package_bytes(bytes.len() as u64)?;
        let (document_path, mut manifest) = match resources {
            OpenResources::Manifest(entries) => (None, entries),
            OpenResources::Assembly(AssemblyManifest {
                document_path,
                entries,
            }) => {
                if document_path.len() as u64 > limits.max_artifact_bytes.get() {
                    return Err(EngineError::limit("Assembly document path"));
                }
                let (name, directory) = path(&document_path)?;
                if directory {
                    return Err(EngineError::input("Expected an assembly document file"));
                }
                (Some(name), entries)
            }
        };
        validate_manifest(
            &mut manifest,
            &limits,
            document_path.as_ref().map_or(0, String::len),
        )?;
        let archive = ZipArchive::from_slice(bytes).map_err(invalid)?;
        let names_utf8 = directory_is_utf8(&archive, limits.max_entries)?;
        let mut entry_order = Vec::new();
        let mut header = archive.entries();
        let mut entries = BTreeMap::new();
        let mut parts = BTreeMap::new();
        let mut xml = BTreeMap::new();
        let mut expanded = 0u64;
        let mut budget = XmlBudget {
            nodes_left: limits.max_xml_nodes.get(),
            text_left: limits.max_xml_text_bytes.get(),
        };
        let mut ranges: BTreeMap<u64, u64> = BTreeMap::new();
        while let Some(entry) = header.next_entry().map_err(invalid)? {
            let flags = entry.flags();
            // APPNOTE bits 1–2 select DEFLATE tuning, 3 announces a descriptor, 11 selects UTF-8.
            const SUPPORTED_FLAGS: u16 = (3 << 1) | (1 << 3) | (1 << 11);
            if flags.bits() & !SUPPORTED_FLAGS != 0 || entry.mode().is_symlink() {
                return Err(EngineError::input("Unsupported ZIP flags or symbolic link"));
            }
            let raw = entry.file_path().as_bytes();
            let decoded = decode_name(raw, names_utf8 || flags.is_utf8())?;
            let (name, directory) = path(&decoded)?;
            if entries.contains_key(&name) {
                return Err(EngineError::input("Duplicate normalized ZIP path").in_part(&name));
            }
            let local = archive.get_entry(entry.wayfinder()).map_err(invalid)?;
            validate_local_header(&entry, &local).map_err(|e| e.in_part(&name))?;
            let compressed = entry.compressed_size_hint();
            let declared = entry.uncompressed_size_hint();
            let crc = entry.crc32();
            let start = entry.local_header_offset();
            let end = record_end(bytes, &entry, &local)?;
            if end > archive.directory_offset()
                || ranges
                    .range(..end)
                    .next_back()
                    .is_some_and(|(_, prev)| *prev > start)
            {
                return Err(EngineError::input("Overlapping ZIP records").in_part(&name));
            }
            ranges.insert(start, end);
            let allowance = limits
                .max_part_bytes
                .get()
                .min(limits.max_expanded_bytes.get() - expanded);
            if declared > allowance {
                return Err(EngineError::limit("Declared ZIP expansion").in_part(&name));
            }
            let data = match entry.compression_method() {
                CompressionMethod::STORE => {
                    if local.data().len() as u64 > allowance {
                        return Err(EngineError::limit("Actual ZIP expansion").in_part(&name));
                    }
                    local.data().to_vec()
                }
                CompressionMethod::DEFLATE => {
                    inflate(local.data(), allowance).map_err(|e| e.in_part(&name))?
                }
                _ => return Err(EngineError::input("Unsupported ZIP compression").in_part(&name)),
            };
            let actual = data.len() as u64;
            if declared != actual || rawzip::crc32(&data) != crc {
                return Err(EngineError::input("Uncompressed size or CRC mismatch").in_part(&name));
            }
            expanded = expanded
                .checked_add(actual)
                .ok_or_else(|| EngineError::limit("Expanded bytes"))?;
            if directory && actual != 0 {
                return Err(EngineError::input("Directory with payload").in_part(&name));
            }
            if !directory
                && name
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("xml"))
            {
                xml.insert(
                    name.clone(),
                    Arc::new(
                        XmlArena::parse(&data, &limits, &mut budget)
                            .map_err(|e| e.in_part(&name))?,
                    ),
                );
            }
            entry_order.push(name.clone());
            entries.insert(
                name.clone(),
                PartMetadata {
                    byte_length: safe(actual)?,
                    compressed_bytes: safe(compressed)?,
                    crc32: crc,
                    directory,
                },
            );
            if !directory {
                parts.insert(name, Arc::new(data));
            }
        }
        for (name, part) in &entries {
            if part.directory {
                continue;
            }
            let prefix = format!("{name}/");
            if entries
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(child, _)| child.starts_with(&prefix))
            {
                return Err(
                    EngineError::input("A package file is also used as a directory").in_part(name),
                );
            }
        }
        if parts
            .get("mimetype")
            .is_some_and(|v| v.as_slice() != b"application/vnd.adobe.indesign-idml-package")
        {
            return Err(EngineError::input("Invalid IDML mimetype"));
        }
        let root = xml
            .get("designmap.xml")
            .and_then(|arena| arena.nodes.iter().find_map(XmlNode::element_name));
        if !root.is_some_and(|n| n.local == "Document" && n.namespace.is_none()) {
            return Err(
                EngineError::input("Expected IDML designmap Document").in_part("designmap.xml")
            );
        }
        let metadata = PackageMetadata {
            document_path,
            source_hash: format!("{:x}", Sha256::digest(bytes)),
            package_bytes: safe(bytes.len() as u64)?,
            expanded_bytes: safe(expanded)?,
            limits,
            manifest,
            entry_order,
            parts: entries,
        };
        Ok(Self {
            source: Arc::from(bytes),
            metadata: Arc::new(metadata),
            parts,
            xml,
        })
    }
}

// Upper half of the IBM PC code page used for legacy ZIP filenames.
const CP437: [char; 128] = [
    '\u{c7}', '\u{fc}', '\u{e9}', '\u{e2}', '\u{e4}', '\u{e0}', '\u{e5}', '\u{e7}', '\u{ea}',
    '\u{eb}', '\u{e8}', '\u{ef}', '\u{ee}', '\u{ec}', '\u{c4}', '\u{c5}', '\u{c9}', '\u{e6}',
    '\u{c6}', '\u{f4}', '\u{f6}', '\u{f2}', '\u{fb}', '\u{f9}', '\u{ff}', '\u{d6}', '\u{dc}',
    '\u{a2}', '\u{a3}', '\u{a5}', '\u{20a7}', '\u{192}', '\u{e1}', '\u{ed}', '\u{f3}', '\u{fa}',
    '\u{f1}', '\u{d1}', '\u{aa}', '\u{ba}', '\u{bf}', '\u{2310}', '\u{ac}', '\u{bd}', '\u{bc}',
    '\u{a1}', '\u{ab}', '\u{bb}', '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}',
    '\u{2561}', '\u{2562}', '\u{2556}', '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255d}',
    '\u{255c}', '\u{255b}', '\u{2510}', '\u{2514}', '\u{2534}', '\u{252c}', '\u{251c}', '\u{2500}',
    '\u{253c}', '\u{255e}', '\u{255f}', '\u{255a}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}',
    '\u{2550}', '\u{256c}', '\u{2567}', '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}',
    '\u{2552}', '\u{2553}', '\u{256b}', '\u{256a}', '\u{2518}', '\u{250c}', '\u{2588}', '\u{2584}',
    '\u{258c}', '\u{2590}', '\u{2580}', '\u{3b1}', '\u{df}', '\u{393}', '\u{3c0}', '\u{3a3}',
    '\u{3c3}', '\u{b5}', '\u{3c4}', '\u{3a6}', '\u{398}', '\u{3a9}', '\u{3b4}', '\u{221e}',
    '\u{3c6}', '\u{3b5}', '\u{2229}', '\u{2261}', '\u{b1}', '\u{2265}', '\u{2264}', '\u{2320}',
    '\u{2321}', '\u{f7}', '\u{2248}', '\u{b0}', '\u{2219}', '\u{b7}', '\u{221a}', '\u{207f}',
    '\u{b2}', '\u{25a0}', '\u{a0}',
];
