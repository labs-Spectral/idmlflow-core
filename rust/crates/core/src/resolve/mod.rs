mod frames;
mod geometry;
mod math_tools;
mod nested;
mod paragraphs;
pub(crate) use paragraphs::{anchored_object, content_segments, literal_range, recorded_variable};
#[path = "../references.rs"]
pub(crate) mod references;
mod stories;
#[path = "../tables.rs"]
pub(crate) mod tables;
pub(crate) mod tagging;
mod workspace;

use crate::{compound::PACKAGING, package::Package, *};
use std::collections::BTreeMap;
type Result<T> = std::result::Result<T, EngineError>;

pub(crate) struct ResolveOptions<'a> {
    pub package: &'a Package,
    pub compound_id: CompoundId,
    pub requested: &'a CompatibilityOptions,
    pub policy: Option<&'a WorkspacePolicy>,
}
pub(super) fn safe(n: usize) -> SafeInteger {
    (n as u64).try_into().expect("bounded source indexes")
}

// Logical storage and work are separate per-operation budgets. Charge before growing
// intermediate indexes, queued edges, retained strings, placements or diagnostics.
struct Budget {
    storage: u64,
    work: u64,
}
impl Budget {
    fn new(limits: &Limits) -> Self {
        Self {
            storage: limits.max_artifact_bytes.get(),
            work: limits.max_artifact_bytes.get(),
        }
    }
    fn spend(left: &mut u64, n: usize) -> Result<()> {
        *left = left.checked_sub(n as u64).ok_or_else(|| {
            EngineError::new(
                "limit_exceeded",
                "resolve",
                "Resolution storage or work budget",
            )
        })?;
        Ok(())
    }
    fn bytes(&mut self, n: usize) -> Result<()> {
        Self::spend(&mut self.storage, n)
    }
    fn work(&mut self, n: usize) -> Result<()> {
        Self::spend(&mut self.work, n)
    }
    // Fixed logical charges keep rejection thresholds independent of pointer width.
    fn records(&mut self, n: usize) -> Result<()> {
        self.bytes(n.saturating_mul(256))
    }
    fn indexes(&mut self, n: usize) -> Result<()> {
        self.bytes(n.saturating_mul(32))
    }
    fn string(&mut self, s: &str) -> Result<String> {
        self.bytes(s.len())?;
        Ok(s.into())
    }
}

struct Node<'a> {
    xml: &'a XmlNode,
    part: &'a str,
    parent: Option<usize>,
    children: Vec<usize>,
    end: usize,
    story: Option<usize>,
    spread: Option<usize>,
    group: Option<usize>,
    backing: bool,
}
struct Tree<'a> {
    nodes: Vec<Node<'a>>,
    nested_lists: Vec<usize>,
    xml_elements: Vec<usize>,
    text_default: Option<usize>,
    ids: BTreeMap<(&'a str, &'a str), Vec<usize>>,
}
impl<'a> Tree<'a> {
    fn new(compound: &'a CompoundDocument, package: &'a Package, b: &mut Budget) -> Result<Self> {
        let n = compound.nodes.len();
        b.records(n)?;
        b.indexes(n)?;
        let mut t = Self {
            nodes: Vec::with_capacity(n),
            ids: BTreeMap::new(),
            nested_lists: vec![],
            xml_elements: vec![],
            text_default: None,
        };
        for (i, v) in compound.nodes.iter().enumerate() {
            let (part, xml) = compound.source(package, i);
            let parent = v.parent.map(|p| p.get() as usize);
            let p = parent.map(|p| &t.nodes[p]);
            let name = xml.element_name();
            let native = name
                .filter(|n| n.namespace.is_none())
                .map(|n| n.local.as_str());
            let mut node = Node {
                xml,
                part,
                parent,
                children: vec![],
                end: i + 1,
                story: p.and_then(|p| p.story),
                spread: p.and_then(|p| p.spread),
                group: p.and_then(|p| p.group),
                backing: p.is_some_and(|p| p.backing)
                    || name.is_some_and(|n| {
                        n.namespace.as_deref() == Some(PACKAGING) && n.local == "BackingStory"
                    }),
            };
            match native {
                Some("Story" | "XmlStory") => node.story = Some(i),
                Some("AllNestedStyles") if parent.is_some_and(|p| t.name(p) == "Properties") => {
                    b.indexes(1)?;
                    t.nested_lists.push(i);
                }
                Some("TextDefault")
                    if parent.is_some_and(|p| {
                        t.nodes[p].xml.element_name().is_some_and(|n| {
                            n.namespace.as_deref() == Some(PACKAGING) && n.local == "Preferences"
                        })
                    }) =>
                {
                    t.text_default = Some(i)
                }
                Some("XMLElement") => {
                    b.indexes(1)?;
                    t.xml_elements.push(i);
                }
                Some("Spread") => node.spread = Some(i),
                Some("Group") if node.group.is_none() => node.group = Some(i),
                _ => (),
            }
            if let (Some(name), Some(id)) = (native, xml.attribute(None, "Self")) {
                b.records(1)?;
                t.ids.entry((name, id)).or_default().push(i);
            }
            if let Some(p) = parent {
                t.nodes[p].children.push(i);
            }
            t.nodes.push(node);
        }
        for i in (0..n).rev() {
            if let Some(p) = t.nodes[i].parent {
                t.nodes[p].end = t.nodes[p].end.max(t.nodes[i].end);
            }
        }
        Ok(t)
    }
    fn name(&self, i: usize) -> &'a str {
        self.nodes[i]
            .xml
            .element_name()
            .filter(|n| n.namespace.is_none())
            .map_or("", |n| n.local.as_str())
    }
    fn attr(&self, i: usize, key: &str) -> Option<&'a str> {
        self.nodes[i].xml.attribute(None, key)
    }
    fn unique(&self, kind: &str, id: Option<&str>) -> Option<usize> {
        match self.ids.get(&(kind, id?))?.as_slice() {
            [one] => Some(*one),
            _ => None,
        }
    }
    fn descendants(&self, i: usize, b: &mut Budget) -> Result<std::ops::Range<usize>> {
        let range = i + 1..self.nodes[i].end;
        b.work(range.len())?;
        Ok(range)
    }
    fn child(&self, i: usize, name: &str) -> Option<usize> {
        self.nodes[i]
            .children
            .iter()
            .copied()
            .find(|&c| self.name(c) == name)
    }
    fn source(&self, i: usize, b: &mut Budget) -> Result<SourceRef> {
        let n = &self.nodes[i];
        b.bytes(n.part.len() + self.attr(i, "Self").map_or(0, str::len))?;
        Ok(n.xml.source_ref(n.part))
    }
    fn warning(
        &self,
        i: usize,
        code: &str,
        message: &str,
        b: &mut Budget,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<()> {
        b.records(1)?;
        b.bytes(7 + code.len() + message.len() + self.nodes[i].part.len())?;
        diagnostics.push(Diagnostic {
            phase: "resolve".into(),
            severity: Severity::Warning,
            code: code.into(),
            message: message.into(),
            part: Some(self.nodes[i].part.into()),
            locator: Some(self.nodes[i].xml.locator),
        });
        Ok(())
    }
}
fn effective(
    requested: &CompatibilityOptions,
    b: &mut Budget,
) -> Result<(EffectiveOptions, ResolutionEffects)> {
    let profile = requested.entrypoint.as_str();
    if !matches!(profile, "P001" | "P002" | "P003" | "P009") {
        return Err(EngineError::new(
            "invalid_options",
            "resolve",
            "Expected a profile for story resolution",
        ));
    }
    for (k, v) in &requested.overrides {
        if v.is_array() || v.is_object() {
            return Err(EngineError::new(
                "invalid_options",
                "resolve",
                "Expected a scalar option",
            ));
        }
        b.records(2)?;
        b.bytes(
            k.len()
                .saturating_add(v.as_str().map_or(0, str::len))
                .saturating_mul(3),
        )?;
    }
    let effective = EffectiveOptions::resolve(profile, requested.overrides.clone())?.value;
    // P009 delegates to P001; P003 passes its declared options through P002.
    let default_profile = if profile == "P009" { "P001" } else { "P002" };
    let defaults = EffectiveOptions::resolve(default_profile, BTreeMap::new())?.value;
    let value = |k: &str| effective.values.get(k).unwrap_or(&defaults.values[k]);
    b.records(effective.values.len())?;
    for (key, value) in &effective.values {
        b.bytes(key.len() + value.as_str().map_or(0, str::len))?;
    }
    let effects = ResolutionEffects {
        workspace_tolerance_pt: value("item-not-on-workspace-pt-tolerance")
            .as_f64()
            .unwrap(),
        include_off_workspace: value("output-items-not-on-workspace").as_bool().unwrap(),
        fixed_layout: value("fixed-layout").as_bool().unwrap(),
        discard_tagging: value("discard-tagging").as_bool().unwrap(),
    };
    Ok((effective, effects))
}

pub(crate) fn before_filter(
    compound: &CompoundDocument,
    o: &ResolveOptions,
) -> EngineResult<WorkspaceBoundary> {
    let mut b = Budget::new(&o.package.metadata.limits);
    let (_, effects) = effective(o.requested, &mut b)?;
    let tree = Tree::new(compound, o.package, &mut b)?;
    let mut diagnostics = vec![];
    let value = workspace::boundary(&tree, &effects, o, &mut b, &mut diagnostics)?;
    let mut out = OperationOutput::new(value);
    out.diagnostics = diagnostics;
    Ok(out)
}
pub(crate) fn resolve_source(
    compound: &CompoundDocument,
    o: &ResolveOptions,
    available: u64,
) -> Result<ResolvedSource> {
    let mut b = Budget {
        storage: available,
        work: available,
    };
    let (effective_options, effects) = effective(o.requested, &mut b)?;
    let t = Tree::new(compound, o.package, &mut b)?;
    let mut diagnostics = vec![];
    let frames = frames::index(&t, &mut b, &mut diagnostics)?;
    // Index technical relationships even on masters, outside the workspace and in hidden text.
    let graph = stories::Graph::index(&t, &frames, &mut b, &mut diagnostics)?;
    let reference_graph = references::build(&t, &graph.relations, &mut b)?;
    diagnostics.extend(references::diagnostics(&reference_graph, &mut b)?);
    let tables = tables::build(&t, &reference_graph, &mut b)?;
    let workspace = workspace::boundary(&t, &effects, o, &mut b, &mut diagnostics)?;
    let placed = graph.place(&t, &workspace, &effects, &mut b)?;
    let math_tools_fields = math_tools::resolve(&t, &placed.nodes, &mut b)?;
    let paragraphs = paragraphs::resolve(
        &t,
        &placed.nodes,
        &graph.missing_story_content,
        &math_tools_fields,
        &mut b,
        &mut diagnostics,
    )?;
    let xml_tags = tagging::index(&t, &mut b)?;
    Ok(ResolvedSource {
        source_hash: b.string(&compound.source_hash)?,
        options: o.requested.clone(),
        effective_options,
        effects,
        story_order: placed.stories,
        ordered_nodes: placed.nodes,
        frames,
        paragraphs,
        math_tools_fields,
        xml_tags,
        has_nested_instructions: t
            .nested_lists
            .iter()
            .any(|&i| t.child(i, "ListItem").is_some()),
        relations: graph.relations,
        reference_graph,
        tables,
        backing_stories: graph.backing,
        workspace,
        diagnostics,
    })
}
