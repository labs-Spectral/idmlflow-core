//! Shared CSSa catalog for the historical wrapper and expert style exports.
use crate::{
    docbook::serialize::{Node, parse},
    hub::serialize::CSS,
    names::wrapper_slug,
    *,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[cfg_attr(feature = "contract-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OverridePolicy {
    #[default]
    HistoricalHeuristics,
    AllProperties,
}

pub type PropertySignature = Vec<(String, String)>;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogStyle {
    pub key: Option<StyleKey>,
    pub source_node: Option<SafeInteger>,
    pub layout_type: String,
    pub native_name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub group_path: Vec<String>,
    pub hub_name: String,
    pub slug: String,
    pub projected_role: String,
    /// Named CSS rule available to the historical role rewrite.
    pub emitted_named_rule: bool,
    pub default_style: bool,
    pub full_signature: PropertySignature,
    pub signature: PropertySignature,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OverrideCategory {
    Paragraph,
    Character,
    Object,
}
impl OverrideCategory {
    fn name(self) -> &'static str {
        match self {
            Self::Paragraph => "paragraph",
            Self::Character => "character",
            Self::Object => "object",
        }
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverrideUse {
    /// Ordinal in the derived wrapper arena, including markup, text and bare note receivers.
    pub hub_node: SafeInteger,
    pub base_role: Option<String>,
    pub source_role: Option<String>,
    pub full_signature: PropertySignature,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogOverride {
    pub category: OverrideCategory,
    pub role: String,
    pub signature: PropertySignature,
    pub base_roles: BTreeSet<String>,
    pub uses: Vec<OverrideUse>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilteredOverrideUse {
    pub category: OverrideCategory,
    pub disposition: FilteredDisposition,
    #[serde(flatten)]
    pub occurrence: OverrideUse,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FilteredDisposition {
    FilteredOnly,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverrideCatalog {
    pub filtered_uses: Vec<FilteredOverrideUse>,
    pub policy: OverridePolicy,
    pub styles: Vec<CatalogStyle>,
    pub overrides: Vec<CatalogOverride>,
    #[serde(skip)]
    /// Full role/tag pairs and the base or generated roles that contributed their classes.
    pub(crate) role_uses: BTreeMap<RoleUse, BTreeSet<RoleOrigin>>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) struct RoleOrigin {
    pub authored_role: String,
    pub generated_role: Option<String>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) struct RoleUse {
    pub role: String,
    pub tag: &'static str,
}
fn retained(k: &str, v: &str) -> bool {
    !matches!(
        k,
        "hyphens"
            | "initial-letter"
            | "letter-spacing"
            | "line-height"
            | "text-decoration-offset"
            | "text-decoration-width"
            | "break-after"
            | "page-break-after"
            | "border-width"
            | "margin-top"
            | "margin-bottom"
            | "direction"
            | "text-align-last"
    ) && !matches!(v, "device-cmyk(0,0,0,1)" | "device-cmyk(0,0,0,0)")
}
fn signature(n: &Node, include_role: bool) -> PropertySignature {
    let mut result: Vec<_> = n
        .attrs()
        .iter()
        .filter(|a| {
            a.name.namespace.as_deref() == Some(CSS)
                || a.name.namespace.is_none()
                    && (matches!(a.name.local.as_str(), "remap" | "native-name" | "name")
                        || include_role && a.name.local == "role")
        })
        .map(|a| (a.name.local.clone(), a.value.clone()))
        .collect();
    result.sort();
    result
}
fn filtered(full: &PropertySignature, policy: OverridePolicy) -> PropertySignature {
    full.iter()
        .filter(|(k, v)| policy == OverridePolicy::AllProperties || retained(k, v))
        .cloned()
        .collect()
}
fn fallback_style(
    r: &HubRule,
    policy: OverridePolicy,
    legacy: bool,
    remaining: &mut u64,
) -> Result<CatalogStyle, EngineError> {
    let size = r.properties.attributes.iter().fold(256usize, |n, (k, v)| {
        n.saturating_add(64 + k.len() + v.len())
    });
    let names = r.name.len()
        + r.native_name.len()
        + r.layout_type.len()
        + group_path_cost(r)
        + r.key.as_ref().map_or(0, |k| k.native_id.len());
    crate::xml::charge(
        remaining,
        (size.saturating_add(names).saturating_mul(8)) as u64,
        "DocBook fallback style catalog",
    )?;
    let mut raw = vec![
        ("name".into(), r.name.clone()),
        ("native-name".into(), r.native_name.clone()),
    ];
    for (k, v) in &r.properties.attributes {
        if let Some(k) = k.strip_prefix("css:") {
            raw.push((k.into(), v.clone()));
        } else if matches!(k.as_str(), "remap" | "role") {
            raw.push((k.clone(), v.clone()));
        }
    }
    raw.sort();
    Ok(CatalogStyle {
        key: r.key.clone(),
        source_node: r.source_node,
        layout_type: r.layout_type.clone(),
        native_name: r.native_name.clone(),
        group_path: r.group_path.clone(),
        hub_name: r.name.clone(),
        slug: wrapper_slug(
            r.native_name.strip_prefix("$ID/").unwrap_or(&r.native_name),
            5,
        ),
        projected_role: if legacy {
            let occurrence_name = r
                .key
                .as_ref()
                .map_or(r.native_name.as_str(), |key| &key.native_id);
            crate::names::style_name(occurrence_name).0
        } else {
            r.name.clone()
        },
        emitted_named_rule: false,
        default_style: r.native_name.starts_with("$ID/"),
        signature: filtered(&raw, policy),
        full_signature: raw,
    })
}

fn group_path_cost(rule: &HubRule) -> usize {
    rule.group_path.iter().map(|part| part.len() + 32).sum()
}

pub(crate) fn catalog(
    h: &HubDocument,
    doc: &Node,
    policy: OverridePolicy,
    include_overrides: bool,
) -> Result<OverrideCatalog, EngineError> {
    let mut remaining = h.limits.max_artifact_bytes.get();
    let mut seen = BTreeSet::new();
    let mut styles = vec![];
    crate::xml::charge(
        &mut remaining,
        (h.draft.catalog.len() as u64).saturating_mul(112),
        "DocBook native style index",
    )?;
    let mut native = BTreeMap::<_, Vec<_>>::new();
    for rule in &h.draft.catalog {
        native
            .entry((rule.name.as_str(), rule.layout_type.as_str()))
            .or_default()
            .push(rule);
    }
    doc.visit(&mut |n| {
        if n.name()
            .is_some_and(|q| q.namespace.as_deref() == Some(CSS) && q.local == "rule")
        {
            let name = n.get(None, "name").unwrap_or_default();
            let layout = n.get(None, "layout-type").unwrap_or_default();
            let candidates = native
                .get(&(name, layout))
                .map(Vec::as_slice)
                .unwrap_or_default();
            let r = match candidates {
                [rule] => Some(*rule),
                candidates => {
                    let mut matching = candidates
                        .iter()
                        .filter(|r| r.native_name == n.get(None, "native-name").unwrap_or(name));
                    matching
                        .next()
                        .copied()
                        .filter(|_| matching.next().is_none())
                }
            };
            let original = n.get(None, "native-name").unwrap_or(name);
            let cost = n
                .attrs()
                .iter()
                .fold(256usize, |sum, a| {
                    sum.saturating_add(a.name.local.len() + a.value.len() + 64)
                })
                .saturating_mul(4);
            crate::xml::charge(&mut remaining, cost as u64, "DocBook style catalog")?;
            if let Some(r) = r {
                crate::xml::charge(
                    &mut remaining,
                    (r.key.as_ref().map_or(0, |k| k.native_id.len()) + group_path_cost(r)) as u64,
                    "DocBook native style key",
                )?;
                seen.insert((r.name.as_str(), r.layout_type.as_str(), r.source_node));
            }
            let raw = signature(n, true);
            styles.push(CatalogStyle {
                key: r.and_then(|r| r.key.clone()),
                source_node: r.and_then(|r| r.source_node),
                layout_type: layout.into(),
                native_name: original.into(),
                group_path: r.map(|r| r.group_path.clone()).unwrap_or_default(),
                hub_name: name.into(),
                projected_role: name.into(),
                emitted_named_rule: n.get(None, "native-name").is_some(),
                slug: wrapper_slug(original.strip_prefix("$ID/").unwrap_or(original), 5),
                default_style: original.starts_with("$ID/"),
                signature: filtered(&raw, policy),
                full_signature: raw,
            });
        }
        Ok(())
    })?;
    // Legacy Hub emits the occurrence's native style spelling in the body.
    // The declaration's display name and the draft's sanitized name are separate.
    let legacy = h.draft.effective_options.values["hub-version"] == "1.0";
    for r in &h.draft.catalog {
        if seen.contains(&(r.name.as_str(), r.layout_type.as_str(), r.source_node)) {
            continue;
        }
        styles.push(fallback_style(r, policy, legacy, &mut remaining)?);
    }
    let mut counts = BTreeMap::new();
    for s in styles.iter().filter(|s| s.emitted_named_rule) {
        *counts.entry(s.slug.clone()).or_insert(0usize) += 1;
    }
    for s in styles.iter_mut().filter(|s| s.emitted_named_rule) {
        s.projected_role = if counts[&s.slug] > 1 || s.slug.is_empty() {
            s.hub_name.clone()
        } else {
            s.slug.clone()
        };
    }
    if !include_overrides {
        return Ok(OverrideCatalog {
            policy,
            styles,
            overrides: vec![],
            filtered_uses: vec![],
            role_uses: BTreeMap::new(),
        });
    }
    let slugs: BTreeMap<_, _> = styles
        .iter()
        .filter(|s| s.emitted_named_rule)
        .map(|s| (s.hub_name.as_str(), s.projected_role.as_str()))
        .collect();
    let mut filtered_uses = vec![];
    let mut indices = BTreeMap::new();
    let mut counters = BTreeMap::new();
    let mut overrides: Vec<CatalogOverride> = vec![];
    doc.visit(&mut |n| {
        let category = if n.is("para") {
            OverrideCategory::Paragraph
        } else if n.is("phrase") || n.is("superscript") {
            OverrideCategory::Character
        } else if n.is("mediaobject") || n.is("inlinemediaobject") {
            OverrideCategory::Object
        } else {
            return Ok(());
        };
        if !n
            .attrs()
            .iter()
            .any(|a| a.name.namespace.as_deref() == Some(CSS))
        {
            return Ok(());
        }
        let base = n
            .get(None, "role")
            .map(|r| slugs.get(r).copied().unwrap_or(r));
        // Reserve raw and effective properties, group and index keys, and both
        // original/projected role spellings before cloning any variable data.
        let cost = n
            .attrs()
            .iter()
            .fold(320usize, |sum, a| {
                let projected = if a.name.local == "name" {
                    slugs.get(a.value.as_str()).map_or(0, |r| r.len())
                } else {
                    0
                };
                sum.saturating_add(64 + a.name.local.len() + a.value.len() + projected)
            })
            .saturating_add(base.map_or(0, str::len))
            .saturating_mul(4);
        crate::xml::charge(&mut remaining, cost as u64, "Override catalog")?;
        let full = signature(n, false);
        let mut effective = filtered(&full, policy);
        let occurrence = OverrideUse {
            hub_node: (n.id as u64).try_into().unwrap(),
            base_role: base.map(Into::into),
            source_role: n.get(None, "role").map(Into::into),
            full_signature: full,
        };
        if effective.is_empty() {
            filtered_uses.push(FilteredOverrideUse {
                category,
                disposition: FilteredDisposition::FilteredOnly,
                occurrence,
            });
            return Ok(());
        }
        for (k, v) in &mut effective {
            if k == "name"
                && let Some(projected) = slugs.get(v.as_str())
            {
                *v = (*projected).into();
            }
        }
        effective.sort();
        let i = *indices
            .entry((category, effective.clone()))
            .or_insert_with(|| {
                let count = counters.entry(category).or_insert(0usize);
                *count += 1;
                let i = overrides.len();
                overrides.push(CatalogOverride {
                    category,
                    role: format!("{}-override-{count}", category.name()),
                    signature: effective,
                    base_roles: BTreeSet::new(),
                    uses: vec![],
                });
                i
            });
        if let Some(role) = base {
            overrides[i].base_roles.insert(role.into());
        }
        overrides[i].uses.push(occurrence);
        Ok(())
    })?;
    Ok(OverrideCatalog {
        policy,
        styles,
        overrides,
        filtered_uses,
        role_uses: BTreeMap::new(),
    })
}
pub fn build_override_catalog(
    hub: &HubDocument,
    policy: OverridePolicy,
) -> Result<OverrideCatalog, EngineError> {
    let input = crate::docbook::notes::prepare(hub)?;
    let doc = parse(hub, &input.bytes)?;
    let mut catalog = catalog(hub, &doc, policy, true)?;
    catalog.role_uses = role_uses(&doc, &catalog, hub.limits.max_artifact_bytes.get())?;
    Ok(catalog)
}

pub(crate) fn role_class_chain(role: &str) -> String {
    let mut canonical = String::new();
    for class in role.split_whitespace() {
        if !canonical.is_empty() {
            canonical.push(' ');
        }
        canonical.push_str(class);
    }
    canonical
}

fn role_uses(
    doc: &Node,
    catalog: &OverrideCatalog,
    mut remaining: u64,
) -> Result<BTreeMap<RoleUse, BTreeSet<RoleOrigin>>, EngineError> {
    let index_entries = catalog.styles.len().saturating_add(
        catalog
            .overrides
            .iter()
            .map(|rule| rule.uses.len())
            .sum::<usize>(),
    );
    crate::xml::charge(
        &mut remaining,
        (index_entries as u64).saturating_mul(48),
        "Style role index",
    )?;
    let slugs: BTreeMap<_, _> = catalog
        .styles
        .iter()
        .filter(|s| s.emitted_named_rule)
        .map(|s| (s.hub_name.as_str(), s.projected_role.as_str()))
        .collect();
    let overrides: BTreeMap<_, _> = catalog
        .overrides
        .iter()
        .flat_map(|o| {
            o.uses
                .iter()
                .map(|u| (u.hub_node.get() as usize, o.role.as_str()))
        })
        .collect();
    let mut roles = BTreeSet::new();
    fn collect<'a>(
        node: &'a Node,
        slugs: &BTreeMap<&str, &'a str>,
        overrides: &BTreeMap<usize, &'a str>,
        roles: &mut BTreeSet<(&'static str, &'a str, &'a str)>,
        remaining: &mut u64,
    ) -> Result<(), EngineError> {
        if node.is("info") || node.get(None, "remap") == Some("idml2xml:control") {
            return Ok(());
        }
        if let Some(tag) = [
            "para",
            "phrase",
            "mediaobject",
            "inlinemediaobject",
            "superscript",
        ]
        .into_iter()
        .find(|t| node.is(t))
        {
            let role = node.get(None, "role").unwrap_or_default();
            let base = slugs.get(role).copied().unwrap_or(role);
            let suffix = overrides.get(&node.id).copied().unwrap_or_default();
            let key = (tag, base, suffix);
            if !base.starts_with("hub")
                && (!base.trim().is_empty() || !suffix.is_empty())
                && !roles.contains(&key)
            {
                crate::xml::charge(
                    remaining,
                    256 + (base.len() as u64 + suffix.len() as u64).saturating_mul(2),
                    "Style role usages",
                )?;
                roles.insert(key);
            }
        }
        for child in &node.children {
            collect(child, slugs, overrides, roles, remaining)?;
        }
        Ok(())
    }
    collect(doc, &slugs, &overrides, &mut roles, &mut remaining)?;
    let mut usages = BTreeMap::<_, BTreeSet<_>>::new();
    for (tag, base, suffix) in roles {
        let base = role_class_chain(base);
        let role = if base.is_empty() {
            suffix.to_owned()
        } else if suffix.is_empty() {
            base.clone()
        } else {
            format!("{base} {suffix}")
        };
        let parts = usages.entry(RoleUse { role, tag }).or_default();
        parts.insert(RoleOrigin {
            authored_role: base,
            generated_role: (!suffix.is_empty()).then(|| suffix.to_owned()),
        });
    }
    Ok(usages)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_fallback_properties_before_copying_their_full_signatures() {
        let mut properties = HubProperties::default();
        properties
            .attributes
            .insert("css:letter-spacing".into(), "0".repeat(1800));
        let style = HubRule {
            key: None,
            source_node: None,
            name: "Body".into(),
            native_name: "Body".into(),
            group_path: vec![],
            layout_type: "para".into(),
            properties,
        };
        let mut low = 1000;
        let err = fallback_style(
            &style,
            OverridePolicy::HistoricalHeuristics,
            false,
            &mut low,
        )
        .unwrap_err();
        assert_eq!(err.code(), "limit_exceeded");
        assert_eq!(
            err.diagnostic().unwrap().message,
            "DocBook fallback style catalog"
        );
        let result = fallback_style(
            &style,
            OverridePolicy::HistoricalHeuristics,
            false,
            &mut 40_000,
        )
        .unwrap();
        assert!(
            result
                .full_signature
                .iter()
                .any(|(k, v)| k == "letter-spacing" && v.len() == 1800)
        );
        assert!(!result.signature.iter().any(|(k, _)| k == "letter-spacing"));
    }
}
