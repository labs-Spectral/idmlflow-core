//! Property-stage Hub projection. Source and content remain in their immutable parent arenas.
mod catalog;
mod equations;
mod index_terms;
#[path = "../media.rs"]
mod media;
pub(crate) use media::{admit_image, derivative_png, editorial_media, expected_format, is_caption};
mod properties;
pub(crate) use properties::graphical_property;
mod references;
pub(crate) mod tables;
mod values;

use crate::{compound::PACKAGING, package::Package, *};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, EngineError>;
type Attrs = BTreeMap<String, String>;

struct Budget(u64);
impl Budget {
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.0 = self.0.checked_sub(bytes as u64).ok_or_else(|| {
            EngineError::new("limit_exceeded", "hub", "Hub property projection budget")
        })?;
        Ok(())
    }
}
fn safe(n: usize) -> SafeInteger {
    (n as u64).try_into().expect("bounded arena index")
}
fn invalid(what: &str) -> EngineError {
    EngineError::new("invalid_property", "hub", what)
}

struct Source<'a> {
    xml: Vec<&'a XmlNode>,
    children: Vec<Vec<usize>>,
    end: Vec<usize>,
    graphics: BTreeMap<(&'a str, &'a str), usize>,
    conditions: BTreeMap<&'a str, Vec<usize>>,
    style_resource: Vec<bool>,
    default_node: Option<usize>,
    layers: Vec<usize>,
}
impl<'a> Source<'a> {
    fn new(compound: &'a CompoundDocument, pkg: &'a Package, b: &mut Budget) -> Result<Self> {
        let n = compound.nodes.len();
        b.charge(n.saturating_mul(112))?;
        let mut s = Self {
            xml: Vec::with_capacity(n),
            children: vec![vec![]; n],
            end: (1..=n).collect(),
            graphics: BTreeMap::new(),
            conditions: BTreeMap::new(),
            style_resource: vec![false; n],
            default_node: None,
            layers: Vec::new(),
        };
        for (i, v) in compound.nodes.iter().enumerate() {
            let (_, x) = compound.source(pkg, i);
            s.xml.push(x);
            if let Some(parent) = v.parent {
                let p = parent.get() as usize;
                s.children[p].push(i);
                let packages = |name: &str| {
                    s.xml[p].element_name().is_some_and(|q| {
                        q.namespace.as_deref() == Some(PACKAGING) && q.local == name
                    })
                };
                s.style_resource[i] = s.style_resource[p] || packages("Styles");
                if s.name(i) == "TextDefault" && packages("Preferences") {
                    s.default_node.get_or_insert(i);
                }
                if s.name(i) == "Layer" && s.name(p) == "Document" {
                    s.layers.push(i);
                }
                if let Some(id) = x.attribute(None, "Self") {
                    if s.xml[p].element_name().is_some_and(|q| {
                        q.namespace.as_deref() == Some(PACKAGING) && q.local == "Graphic"
                    }) {
                        s.graphics.entry((s.name(i), id)).or_insert(i);
                    }
                    if s.name(i) == "Condition" {
                        s.conditions.entry(id).or_default().push(i);
                    }
                }
            }
        }
        for (i, v) in compound.nodes.iter().enumerate().rev() {
            if let Some(p) = v.parent {
                let p = p.get() as usize;
                s.end[p] = s.end[p].max(s.end[i]);
            }
        }
        Ok(s)
    }
    fn name(&self, i: usize) -> &'a str {
        self.xml[i]
            .element_name()
            .filter(|n| n.namespace.is_none())
            .map_or("", |n| n.local.as_str())
    }
    fn attr(&self, i: usize, k: &str) -> Option<&'a str> {
        self.xml[i].attribute(None, k)
    }
    fn properties(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.children[i]
            .iter()
            .copied()
            .filter(|&p| self.name(p) == "Properties")
            .flat_map(|p| self.children[p].iter().copied())
            .filter(|&p| self.xml[p].element_name().is_some())
    }
    fn text(&self, i: usize, b: &mut Budget) -> Result<String> {
        let mut out = String::new();
        for x in &self.xml[i + 1..self.end[i]] {
            b.charge(1)?;
            if let XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } = &x.kind {
                b.charge(value.len())?;
                out.push_str(value);
            }
        }
        Ok(out)
    }
}

const AID: &str = "http://ns.adobe.com/AdobeInDesign/4.0/";
const AID5: &str = "http://ns.adobe.com/AdobeInDesign/5.0/";
const IDML: &str = "http://transpect.io/idml2xml";
fn name(namespace: Option<&str>, local: &str) -> String {
    match namespace {
        None => local.into(),
        Some(ns) => match ns {
            AID => format!("aid:{local}"),
            AID5 => format!("aid5:{local}"),
            IDML => format!("idml2xml:{local}"),
            "http://www.w3.org/1999/xlink" => format!("xlink:{local}"),
            "http://www.w3.org/XML/1998/namespace" => format!("xml:{local}"),
            _ => format!("{{{ns}}}{local}"),
        },
    }
}
fn tagged_name(key: &str) -> String {
    match key.strip_prefix('{').and_then(|k| k.split_once('}')) {
        Some((ns, k)) => name(Some(ns), k),
        None => key.into(),
    }
}
fn native_properties(n: &TaggedNode) -> bool {
    n.origin == TagOrigin::Native
        && n.name
            .as_ref()
            .is_some_and(|q| q.namespace.is_none() && q.local == "Properties")
}
struct Context<'a> {
    source: Source<'a>,
    version: Vec<u32>,
    legacy: bool,
    numeric_weight: bool,
}
fn version(s: &str) -> Result<Vec<u32>> {
    if s.len() > 64 {
        return Err(invalid("Invalid Hub version"));
    }
    s.split('.')
        .map(|t| {
            t.parse::<u32>()
                .map_err(|_| invalid("Expected a dotted Hub version"))
        })
        .collect()
}
pub(crate) fn project_hub_properties(
    id: TaggedId,
    tagged: &TaggedDocument,
    options: &CompatibilityOptions,
    compound: &CompoundDocument,
    sorted: &ResolvedSource,
    package: &Package,
    resources: (&crate::resources::Cache, bool),
    fontmaps: &[FontMap],
) -> EngineResult<HubDraft> {
    let mut b = Budget(package.metadata.limits.max_artifact_bytes.get());
    if !matches!(
        options.entrypoint.as_str(),
        "P001" | "P002" | "P005" | "P009"
    ) {
        return Err(EngineError::new(
            "invalid_options",
            "hub",
            "Expected a Hub entrypoint",
        ));
    }
    for (k, v) in &options.overrides {
        if v.is_object() || v.is_array() {
            return Err(invalid("Expected a scalar option"));
        }
        b.charge(
            160usize
                .saturating_add(k.len())
                .saturating_add(v.as_str().map_or(0, str::len))
                .saturating_mul(3),
        )?;
    }
    let mut opts = EffectiveOptions::resolve(&options.entrypoint, options.overrides.clone())?.value;
    for k in ["hub-version", "all-styles", "numeric-font-weight-values"] {
        if !opts.values.contains_key(k) {
            let default = if k == "hub-version" {
                serde_json::json!("1.2")
            } else {
                false.into()
            };
            let v = tagged
                .effective_options
                .values
                .get(k)
                .or_else(|| sorted.effective_options.values.get(k))
                .or_else(|| compound.effective_options.values.get(k))
                .unwrap_or(&default);
            b.charge(v.as_str().map_or(0, str::len))?;
            opts.values.insert(k.into(), v.clone());
        }
    }
    // Resolve controls forwarded by the selected XProc entry point explicitly.
    for (key, value) in [
        (
            "mathtype2mml",
            serde_json::json!(if opts.entrypoint == "P009" {
                "yes+wmf"
            } else {
                "no"
            }),
        ),
        (
            "build-MathML-from-MathTools",
            serde_json::json!(opts.entrypoint == "P009"),
        ),
        ("srcpaths", serde_json::json!(tagged.srcpaths)),
        (
            "hub-other-elementnames-whitelist",
            tagged
                .effective_options
                .values
                .get("hub-other-elementnames-whitelist")
                .cloned()
                .unwrap_or_else(|| serde_json::json!("")),
        ),
    ] {
        opts.values.entry(key.into()).or_insert(value);
    }
    let ver = opts.values["hub-version"].as_str().unwrap();
    let ctx = Context {
        source: Source::new(compound, package, &mut b)?,
        version: version(ver)?,
        legacy: ver == "1.0",
        numeric_weight: opts.values["numeric-font-weight-values"] == true,
    };
    let mut catalog = catalog::build(
        &ctx,
        tagged,
        compound,
        opts.values["all-styles"] == true,
        &mut b,
    )?;
    let mut duplicate_table_css = vec![];
    let mut nodes = properties::tagged(&ctx, tagged, &catalog, &mut duplicate_table_css, &mut b)?;
    for rule in &mut catalog {
        rule.properties
            .attributes
            .retain(|k, _| !values::tint_attribute(k));
    }
    let language = catalog::language(tagged, sorted, &nodes, &catalog, &mut b)?;
    let (references, mut diagnostics) =
        references::project(&ctx.source, sorted, tagged, &nodes, &mut b)?;
    let tables = tables::project(sorted, tagged, &nodes, &mut catalog, &ctx, &mut b)?;
    for (i, key) in duplicate_table_css {
        nodes[i].properties.attributes.remove(&key);
    }
    let media = media::project(
        &ctx.source,
        compound,
        tagged,
        &tables,
        &opts,
        package,
        resources,
        &mut diagnostics,
        &mut b,
    )?;
    let (equations, math_omissions) = if resources.1 {
        (vec![], vec![])
    } else {
        equations::project(
            &ctx.source,
            compound,
            tagged,
            sorted,
            &media,
            &opts,
            package,
            fontmaps,
            &mut diagnostics,
            &mut b,
        )?
    };
    let mut output = OperationOutput::new(HubDraft {
        equations,
        math_omissions,
        media,
        tables,
        tagged: id,
        versions: Versions::default(),
        effective_options: opts,
        references,
        inventory: properties::REGISTRY.summary,
        catalog,
        nodes,
        language,
    });
    output.diagnostics = diagnostics;
    Ok(output)
}

pub(crate) mod cleanup;
pub(crate) mod reports;
pub(crate) mod serialize;
pub(crate) mod stages;
