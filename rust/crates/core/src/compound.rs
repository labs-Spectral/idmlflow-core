use crate::{
    names::{decode_uri, virtual_uri},
    package::Package,
    *,
};
use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

pub(crate) const PACKAGING: &str = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const DESIGNMAP: &str = "designmap.xml";

pub(crate) fn options_for_compound(
    options: &CompatibilityOptions,
) -> Result<EffectiveOptions, EngineError> {
    match options.entrypoint.as_str() {
        "P001" | "P002" | "P003" | "P007" | "P009" => {
            Ok(EffectiveOptions::resolve(&options.entrypoint, options.overrides.clone())?.value)
        }
        _ => Err(EngineError::new(
            "invalid_options",
            "options",
            "Expected an entrypoint that assembles a compound document",
        )),
    }
}

pub(crate) fn included_part(name: &ExpandedName) -> bool {
    name.namespace.as_deref() == Some(PACKAGING)
        && matches!(
            name.local.as_str(),
            "Fonts"
                | "Graphic"
                | "Mapping"
                | "MasterSpread"
                | "Preferences"
                | "Spread"
                | "Story"
                | "Styles"
                | "Tags"
                | "BackingStory"
        )
}

fn srcpath_node(name: &ExpandedName) -> bool {
    name.namespace.is_none()
        && matches!(
            name.local.as_str(),
            "Cell"
                | "CharacterStyleRange"
                | "HyperlinkTextSource"
                | "Footnote"
                | "Endnote"
                | "ParagraphStyleRange"
                | "Table"
                | "XMLElement"
                | "Image"
                | "EPS"
                | "PDF"
        )
}

pub(crate) fn resolve_path(base: &str, uri: &str) -> Option<String> {
    if uri.contains(['#', '?', ':', '\\']) {
        return None;
    }
    let decoded = decode_uri(uri)?;
    if decoded.starts_with('/')
        || decoded.contains([':', '\\'])
        || decoded.chars().any(char::is_control)
    {
        return None;
    }
    if decoded.is_empty() {
        return Some(base.to_owned());
    }
    let parent = base.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut segments: Vec<&str> = parent.split('/').filter(|s| !s.is_empty()).collect();
    for segment in decoded.split('/') {
        match segment {
            "" | "." => (),
            ".." => {
                segments.pop()?;
            }
            name => segments.push(name),
        }
    }
    let mut path = segments.join("/");
    if decoded.ends_with('/')
        || decoded.ends_with("/.")
        || decoded.ends_with("/..")
        || decoded == "."
        || decoded == ".."
    {
        if !path.is_empty() {
            path.push('/');
        }
    }
    Some(path)
}

pub(crate) fn node_base(arena: &XmlArena, part: &str, mut index: usize) -> Option<String> {
    let mut bases = Vec::new();
    loop {
        let node = &arena.nodes[index];
        if let Some(base) = node.attribute(Some(XML_NS), "base") {
            bases.push(base);
        }
        match node.parent {
            Some(parent) => index = parent.get() as usize,
            None => break,
        }
    }
    let mut base = part.to_owned();
    for relative in bases.into_iter().rev() {
        base = resolve_path(&base, relative)?;
    }
    Some(base)
}

fn safe(index: usize) -> SafeInteger {
    (index as u64).try_into().expect("bounded XML index")
}

fn qualified(name: &ExpandedName) -> String {
    name.prefix.as_ref().map_or_else(
        || name.local.clone(),
        |prefix| format!("{prefix}:{}", name.local),
    )
}

struct Part<'a> {
    arena: &'a XmlArena,
    root: usize,
    root_base: String,
    children: Vec<Vec<usize>>,
    top: Vec<usize>,
    positions: Vec<usize>,
}

impl<'a> Part<'a> {
    fn new(path: &str, arena: &'a XmlArena, srcpaths: bool) -> Self {
        let root = arena
            .nodes
            .iter()
            .position(|n| n.element_name().is_some())
            .expect("validated XML root");
        let mut children = vec![Vec::new(); arena.nodes.len()];
        let mut top = Vec::new();
        let mut positions = Vec::new();
        let mut sibling_counts = BTreeMap::new();
        for (i, node) in arena.nodes.iter().enumerate() {
            if let Some(parent) = node.parent {
                children[parent.get() as usize].push(i);
            } else {
                top.push(i);
            }
            if srcpaths {
                let position = node.element_name().map_or(0, |name| {
                    let count = sibling_counts
                        .entry((node.parent, &name.prefix, &name.local))
                        .or_insert(0);
                    *count += 1;
                    *count
                });
                positions.push(position);
            }
        }
        Self {
            arena,
            root,
            root_base: virtual_uri(
                &node_base(arena, path, root).unwrap_or_else(|| path.to_owned()),
            ),
            children,
            top,
            positions,
        }
    }
    fn source_path(&self, mut index: usize) -> String {
        let mut components = Vec::new();
        loop {
            let node = &self.arena.nodes[index];
            let name = qualified(node.element_name().expect("element ancestor"));
            components.push(format!("/{name}[{}]", self.positions[index]));
            match node.parent {
                Some(parent) => index = parent.get() as usize,
                None => break,
            }
        }
        let mut path = format!("{}?xpath=", self.root_base);
        for component in components.into_iter().rev() {
            path.push_str(&component);
        }
        path
    }
}

enum Step<'a> {
    Part {
        path: &'a str,
        parent: Option<SafeInteger>,
        depth: u64,
        inclusion: Option<SourceRef>,
    },
    Node {
        path: &'a str,
        index: usize,
        parent: Option<SafeInteger>,
        depth: u64,
        inclusion: Option<SourceRef>,
    },
    Leave(&'a str),
}

fn failure(code: &str, message: impl Into<String>, source: &SourceRef) -> EngineError {
    let mut error = EngineError::new(code, "compound", message).in_part(&source.part);
    error.set_locator(Some(source.locator));
    error
}

fn charge_storage(remaining: &mut u64, bytes: usize) -> Result<(), EngineError> {
    *remaining = remaining.checked_sub(bytes as u64).ok_or_else(|| {
        EngineError::new("limit_exceeded", "compound", "Compound metadata storage")
    })?;
    Ok(())
}

impl CompoundDocument {
    pub(crate) fn assemble(
        package: &Package,
        options: CompatibilityOptions,
        effective_options: EffectiveOptions,
    ) -> Result<Self, EngineError> {
        Self::assemble_with_limit(package, options, effective_options, None)
    }
    pub(crate) fn assemble_with_limit(
        package: &Package,
        options: CompatibilityOptions,
        effective_options: EffectiveOptions,
        construction_limit: Option<u64>,
    ) -> Result<Self, EngineError> {
        // P007 declares srcpaths but does not forward it to the compound pipeline.
        let srcpaths = effective_options.entrypoint != "P007"
            && effective_options
                .values
                .get("srcpaths")
                .and_then(serde_json::Value::as_bool)
                == Some(true);
        let limits = &package.metadata.limits;
        let mut metadata_budget = construction_limit.unwrap_or(limits.max_artifact_bytes.get());
        // Editorial construction shares the remaining quota with existing projections.
        // Reserve fixed-width indexes before each included part and each queued placement.
        let reserve = |budget: &mut u64, bytes: usize| {
            if construction_limit.is_some() {
                crate::xml::charge(budget, bytes as u64, "Editorial compound construction")?;
            }
            Ok::<(), EngineError>(())
        };
        reserve(
            &mut metadata_budget,
            256 + package.metadata.source_hash.len(),
        )?;
        let mut nodes = Vec::new();
        let mut parts = Vec::new();
        let mut cache = BTreeMap::<&str, (SafeInteger, Part<'_>)>::new();
        let mut active = BTreeSet::new();
        let mut pending = vec![Step::Part {
            path: DESIGNMAP,
            parent: None,
            depth: 1,
            inclusion: None,
        }];
        while let Some(step) = pending.pop() {
            let (path, index, parent, depth, inclusion) = match step {
                Step::Leave(path) => {
                    active.remove(path);
                    continue;
                }
                Step::Part {
                    path,
                    parent,
                    depth,
                    inclusion,
                } => {
                    if !active.insert(path) {
                        return Err(failure(
                            "compound_part_cycle",
                            format!("Cyclic package part inclusion {path}"),
                            inclusion.as_ref().expect("inclusion"),
                        ));
                    }
                    let (_, part) = match cache.entry(path) {
                        Entry::Occupied(entry) => entry.into_mut(),
                        Entry::Vacant(entry) => {
                            let count = package.xml[path].nodes.len();
                            reserve(
                                &mut metadata_budget,
                                count.saturating_mul(if srcpaths { 128 } else { 48 }),
                            )?;
                            let index = safe(parts.len());
                            charge_storage(&mut metadata_budget, path.len())?;
                            parts.push(path.to_owned());
                            entry.insert((index, Part::new(path, &package.xml[path], srcpaths)))
                        }
                    };
                    reserve(
                        &mut metadata_budget,
                        part.top.len().saturating_add(1).saturating_mul(96),
                    )?;
                    pending.push(Step::Leave(path));
                    let mut inclusion = inclusion;
                    for &index in part.top.iter().rev() {
                        if index == part.root {
                            pending.push(Step::Node {
                                path,
                                index,
                                parent,
                                depth,
                                inclusion: inclusion.take(),
                            });
                        } else if matches!(
                            part.arena.nodes[index].kind,
                            XmlNodeKind::Comment { .. }
                        ) {
                            pending.push(Step::Node {
                                path,
                                index,
                                parent,
                                depth,
                                inclusion: None,
                            });
                        }
                    }
                    continue;
                }
                Step::Node {
                    path,
                    index,
                    parent,
                    depth,
                    inclusion,
                } => (path, index, parent, depth, inclusion),
            };
            let (part_index, part) = &cache[path];
            let node = &part.arena.nodes[index];
            let is_root = part.root == index;
            reserve(
                &mut metadata_budget,
                128 + part.children[index].len().saturating_mul(96),
            )?;
            if !is_root
                && node.element_name().is_some_and(included_part)
                && let Some(uri) = node.attribute(None, "src")
            {
                let source = node.source_ref(path);
                let invalid = || {
                    failure(
                        "invalid_compound_reference",
                        format!("Invalid package part reference {uri:?}"),
                        &source,
                    )
                };
                let base = node_base(part.arena, path, index).ok_or_else(&invalid)?;
                let resolved = resolve_path(&base, uri)
                    .filter(|p| !p.is_empty() && !p.ends_with('/'))
                    .ok_or_else(invalid)?;
                let (target, _) = package.xml.get_key_value(&resolved).ok_or_else(|| {
                    failure(
                        "missing_compound_part",
                        format!("Missing XML package part {resolved:?}"),
                        &source,
                    )
                })?;
                charge_storage(
                    &mut metadata_budget,
                    source.part.len() + source.native_id.as_ref().map_or(0, String::len),
                )?;
                pending.push(Step::Part {
                    path: target,
                    parent,
                    depth,
                    inclusion: Some(source),
                });
                continue;
            }
            if nodes.len() as u64 >= limits.max_xml_nodes.get()
                || depth > limits.max_xml_depth.get()
            {
                return Err(EngineError::new(
                    "limit_exceeded",
                    "compound",
                    "Compound XML nodes or depth",
                ));
            }
            let source_path = if srcpaths && node.element_name().is_some_and(srcpath_node) {
                let value = part.source_path(index);
                charge_storage(&mut metadata_budget, value.len())?;
                Some(value)
            } else {
                None
            };
            let xml_base = if is_root {
                charge_storage(&mut metadata_budget, part.root_base.len())?;
                Some(part.root_base.clone())
            } else {
                None
            };
            let compound_index = safe(nodes.len());
            nodes.push(CompoundNode {
                part: *part_index,
                source_node: safe(index),
                parent,
                xml_base,
                source_path,
                included_from: inclusion,
            });
            for &child in part.children[index].iter().rev() {
                pending.push(Step::Node {
                    path,
                    index: child,
                    parent: Some(compound_index),
                    depth: depth + 1,
                    inclusion: None,
                });
            }
            if is_root {
                for &pi in part.top.iter().rev().filter(|&&node_index| {
                    matches!(
                        part.arena.nodes[node_index].kind,
                        XmlNodeKind::ProcessingInstruction { .. }
                    )
                }) {
                    pending.push(Step::Node {
                        path,
                        index: pi,
                        parent: Some(compound_index),
                        depth: depth + 1,
                        inclusion: None,
                    });
                }
            }
        }
        Ok(Self {
            source_hash: package.metadata.source_hash.clone(),
            options,
            effective_options,
            parts,
            nodes,
        })
    }

    pub(crate) fn source<'a>(
        &'a self,
        package: &'a Package,
        index: usize,
    ) -> (&'a str, &'a XmlNode) {
        let node = &self.nodes[index];
        let path = &self.parts[node.part.get() as usize];
        (
            path,
            &package.xml[path].nodes[node.source_node.get() as usize],
        )
    }
}
