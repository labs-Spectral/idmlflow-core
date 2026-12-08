//! Native editorial views. The compound and its resolved placements remain addressable
//! for every selected paragraph, object, reference and mathematical field occurrence.
mod lists;
mod mapping;
pub(crate) mod pandoc;
pub(crate) mod projection;
pub(crate) use lists::analyze;
mod selection;
mod text;
use crate::{package::Package, *};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) use mapping::map;
pub(crate) use selection::select;
type Result<T> = std::result::Result<T, EngineError>;
use crate::resolve::safe;
fn idx(i: SafeInteger) -> usize {
    i.get() as usize
}

impl EditorialProfile {
    pub(crate) fn options(&self) -> Result<CompatibilityOptions> {
        if self.profile_version != 1 {
            return Err(invalid("Unknown editorial profile version"));
        }
        let mut options = CompatibilityOptions {
            entrypoint: "P001".into(),
            ..Default::default()
        };
        if self.include_off_workspace {
            options
                .overrides
                .insert("output-items-not-on-workspace".into(), true.into());
        }
        if self.keep_source_tagging {
            options
                .overrides
                .insert("discard-tagging".into(), false.into());
        }
        Ok(options)
    }
}
fn invalid(why: &str) -> EngineError {
    EngineError::new("invalid_profile", "editorial", why)
}
fn at(code: &str, why: &str, source: &SourceRef) -> EngineError {
    let mut err = EngineError::new(code, "editorial", why).in_part(&source.part);
    err.set_locator(Some(source.locator));
    err
}
pub(crate) fn size(value: &impl serde::Serialize, limit: u64) -> Result<u64> {
    struct Counter(u64);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_sub(bytes.len() as u64)
                .ok_or_else(|| std::io::Error::other("editorial stage budget"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Counter(limit);
    serde_json::to_writer(&mut writer, value)
        .map_err(|_| EngineError::limit("Editorial stage budget"))?;
    Ok(limit - writer.0)
}
struct Native<'a> {
    compound: &'a CompoundDocument,
    package: &'a Package,
}
impl<'a> Native<'a> {
    fn node(&self, i: SafeInteger) -> &'a XmlNode {
        self.compound.source(self.package, idx(i)).1
    }
    fn source(&self, i: SafeInteger, budget: &mut u64) -> Result<SourceRef> {
        let (part, node) = self.compound.source(self.package, idx(i));
        reserve_source(budget, part, node.attribute(None, "Self"))?;
        Ok(node.source_ref(part))
    }
    fn name(&self, i: SafeInteger) -> &'a str {
        self.node(i)
            .element_name()
            .filter(|q| q.namespace.is_none())
            .map_or("", |q| q.local.as_str())
    }
    fn attr(&self, i: SafeInteger, name: &str) -> Option<&'a str> {
        self.node(i).attribute(None, name)
    }
    fn parent(&self, i: SafeInteger) -> Option<SafeInteger> {
        self.compound.nodes[idx(i)].parent
    }
    fn data(&self, i: SafeInteger) -> Option<&'a str> {
        match &self.node(i).kind {
            XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } => Some(value),
            _ => None,
        }
    }
}
// A physical node can supply many separate logical paragraphs, runs and receipts.
fn reserve_source(budget: &mut u64, part: &str, id: Option<&str>) -> Result<()> {
    crate::xml::charge(
        budget,
        (part.len() as u64).saturating_add(id.map_or(0, str::len) as u64),
        "Editorial source provenance construction",
    )
}
fn event(
    reason: &'static str,
    source: SourceRef,
    placement: Option<SafeInteger>,
    text_scalars: usize,
    resources: usize,
) -> EditorialEvent {
    EditorialEvent {
        reason,
        source,
        placement,
        text_scalars: safe(text_scalars),
        resources: safe(resources),
        offsets: vec![],
    }
}
pub(crate) fn summaries(events: &[EditorialEvent]) -> Vec<Diagnostic> {
    let mut groups = BTreeMap::new();
    for e in events {
        let entry = groups
            .entry(e.reason)
            .or_insert((0usize, 0u64, 0u64, &e.source));
        entry.0 += 1;
        entry.1 += e.text_scalars.get();
        entry.2 += e.resources.get();
    }
    groups.into_iter().map(|(code,(count,text,media,source))| Diagnostic{
        code:code.into(),phase:"editorial".into(),severity:Severity::Warning,
        message:if code=="mixed-layer-visibility" {format!("Excluded {count} entire stories with both visible and hidden frames, including potentially visible text ({text} scalars and {media} resources)")}else{format!("{count} source occurrence(s), {text} text scalar(s), {media} resource(s)")},
        part:Some(source.part.clone()),locator:Some(source.locator)
    }).collect()
}
