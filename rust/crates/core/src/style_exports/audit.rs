use super::*;
use crate::style_overrides::{RoleOrigin, RoleUse, role_class_chain};
use std::borrow::Cow;
use std::collections::BTreeMap;

pub(super) struct Mapping<'a>(BTreeMap<String, &'a StyleMappingRule>);

impl<'a> Mapping<'a> {
    pub(super) fn new(rules: &'a [StyleMappingRule], mut limit: u64) -> Result<Self, EngineError> {
        fn invalid(message: &str) -> EngineError {
            EngineError::new("invalid_style_mapping", "styles", message)
        }

        let mut validated = BTreeMap::new();
        for rule in rules {
            crate::xml::charge(
                &mut limit,
                192 + (rule.selector.len() as u64).saturating_mul(2),
                "Style mapping rules",
            )?;
            let role = template::role(&rule.selector)
                .ok_or_else(|| invalid("Expected one canonical class selector"))?;
            let operation = &rule.operation;
            for text in [&operation.r#type, &operation.classes, &operation.wrap]
                .into_iter()
                .flatten()
            {
                crate::xml::charge(&mut limit, text.len() as u64, "Style mapping operations")?;
                if !text.chars().all(::xml::common::is_xml10_char) {
                    return Err(invalid("Operation strings must contain XML 1.0 characters"));
                }
            }
            if let Some(attrs) = &operation.attrs {
                for (name, value) in attrs {
                    crate::xml::charge(
                        &mut limit,
                        (64 + name.len() + value.len()) as u64,
                        "Style mapping attributes",
                    )?;
                    if !is_attribute_name(name) || !value.chars().all(::xml::common::is_xml10_char)
                    {
                        return Err(invalid("Invalid operation attribute"));
                    }
                }
            }
            if validated.insert(role, rule).is_some() {
                return Err(invalid("Duplicate style mapping selector"));
            }
        }
        Ok(Self(validated))
    }
}

fn is_attribute_name(name: &str) -> bool {
    let mut pieces = name.split(':');
    let valid = |part: &str| {
        let mut chars = part.chars();
        chars.next().is_some_and(::xml::common::is_name_start_char)
            && chars.all(::xml::common::is_name_char)
    };
    pieces.next().is_some_and(valid) && pieces.next().is_none_or(valid) && pieces.next().is_none()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report<'a> {
    profile_version: u32,
    operations_applied: bool,
    covered: Vec<Covered<'a>>,
    uncovered: Vec<&'a RoleUse>,
    ambiguities: Vec<Ambiguous<'a>>,
    unused_selectors: Vec<&'a str>,
    catalog: &'a OverrideCatalog,
}

#[derive(Serialize)]
struct Covered<'a> {
    #[serde(flatten)]
    usage: &'a RoleUse,
    #[serde(flatten)]
    rule: &'a StyleMappingRule,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Ambiguous<'a> {
    #[serde(flatten)]
    usage: &'a RoleUse,
    conflicting_role: &'a str,
    source_styles: Cow<'a, BTreeSet<&'a StyleKey>>,
    origins: &'a BTreeSet<RoleOrigin>,
    generated_override: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    proposed_rule: Option<&'a StyleMappingRule>,
}

#[derive(Default)]
struct Sources<'a> {
    keys: BTreeSet<&'a StyleKey>,
    generated_override: bool,
}

pub(super) fn export(
    catalog: &OverrideCatalog,
    mapping: &Mapping<'_>,
    limit: u64,
) -> Result<Vec<u8>, EngineError> {
    let mut remaining = limit;
    let mut sources: BTreeMap<String, Sources<'_>> = BTreeMap::new();
    for style in &catalog.styles {
        if let Some(key) = &style.key {
            sources
                .entry(role_class_chain(&style.projected_role))
                .or_default()
                .keys
                .insert(key);
        }
    }
    for rule in &catalog.overrides {
        sources
            .entry(rule.role.clone())
            .or_default()
            .generated_override = true;
    }

    let mut roles: Vec<_> = catalog.role_uses.iter().collect();
    roles.sort_by(|(a, _), (b, _)| natural_cmp(&a.role, &b.role).then_with(|| a.tag.cmp(b.tag)));
    let mut covered = Vec::new();
    let mut uncovered = Vec::new();
    let mut ambiguities = Vec::new();
    let mut used = BTreeSet::new();
    for (usage, origins) in roles {
        let rule = mapping.0.get_key_value(&usage.role);
        if let Some((selector, _)) = rule {
            used.insert(selector);
        }
        let mut conflicted = false;
        if origins.len() > 1 {
            let mut source_styles = BTreeSet::new();
            for key in origins
                .iter()
                .filter_map(|origin| sources.get(&origin.authored_role))
                .flat_map(|source| &source.keys)
            {
                if !source_styles.contains(key) {
                    // Reserve a conservative tree-node allowance before retaining a new reference.
                    crate::xml::charge(&mut remaining, 256, "Style audit ambiguity keys")?;
                    source_styles.insert(*key);
                }
            }
            ambiguities.push(Ambiguous {
                usage,
                conflicting_role: &usage.role,
                source_styles: Cow::Owned(source_styles),
                origins,
                generated_override: origins.iter().any(|o| o.generated_role.is_some()),
                proposed_rule: rule.map(|(_, rule)| *rule),
            });
            continue;
        }
        for component in origins
            .iter()
            .flat_map(|o| std::iter::once(&o.authored_role).chain(o.generated_role.iter()))
        {
            if let Some(source) = sources.get(component)
                && source.keys.len() + usize::from(source.generated_override) > 1
            {
                ambiguities.push(Ambiguous {
                    usage,
                    conflicting_role: component,
                    source_styles: Cow::Borrowed(&source.keys),
                    origins,
                    generated_override: source.generated_override,
                    proposed_rule: rule.map(|(_, rule)| *rule),
                });
                conflicted = true;
            }
        }
        if !conflicted {
            if let Some((_, rule)) = rule {
                covered.push(Covered { usage, rule });
            } else {
                uncovered.push(usage);
            }
        }
    }
    let mut unused_selectors: Vec<_> = mapping
        .0
        .iter()
        .filter(|(role, _)| !used.contains(role))
        .map(|(_, rule)| rule.selector.as_str())
        .collect();
    unused_selectors.sort_by(|a, b| natural_cmp(a, b));
    serialize(
        &Report {
            profile_version: 1,
            operations_applied: false,
            covered,
            uncovered,
            ambiguities,
            unused_selectors,
            catalog,
        },
        remaining,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admits_ambiguity_keys_before_building_the_report() {
        let style = |name: &str| CatalogStyle {
            key: Some(StyleKey {
                category: StyleCategory::Paragraph,
                native_id: name.into(),
            }),
            projected_role: name.into(),
            hub_name: name.into(),
            native_name: name.into(),
            layout_type: "para".into(),
            source_node: None,
            group_path: vec![],
            slug: name.into(),
            emitted_named_rule: true,
            default_style: false,
            full_signature: vec![],
            signature: vec![],
        };
        let usage = RoleUse {
            role: "Body emphasis".into(),
            tag: "para",
        };
        let origins = BTreeSet::from([
            RoleOrigin {
                authored_role: "Body".into(),
                generated_role: Some("emphasis".into()),
            },
            RoleOrigin {
                authored_role: "Body emphasis".into(),
                generated_role: None,
            },
        ]);
        let catalog = OverrideCatalog {
            styles: vec![style("Body"), style("Body emphasis")],
            overrides: vec![],
            filtered_uses: vec![],
            policy: OverridePolicy::default(),
            role_uses: BTreeMap::from([(usage, origins)]),
        };
        let mapping = Mapping::new(&[], 1).unwrap();
        // The second allowance admits one key but still refuses the next before serialization.
        for limit in [1, 256] {
            let error = export(&catalog, &mapping, limit).unwrap_err();
            assert_eq!(error.code(), "limit_exceeded");
            assert_eq!(
                error.diagnostic().unwrap().message,
                "Style audit ambiguity keys"
            );
        }
        let report: serde_json::Value =
            serde_json::from_slice(&export(&catalog, &mapping, 32_768).unwrap()).unwrap();
        assert_eq!(
            report["ambiguities"][0]["sourceStyles"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
}
