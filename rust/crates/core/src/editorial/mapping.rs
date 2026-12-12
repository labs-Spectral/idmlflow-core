use super::*;
use MappingTarget::*;

fn role_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(char::is_alphabetic)
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
}
impl MappingProfile {
    pub(crate) fn validate(&self, limit: u64) -> Result<()> {
        size(self, limit)?;
        if self.profile_version != 1 || self.name.trim().is_empty() {
            return Err(invalid("Expected named mapping profile version 1"));
        }
        let roles: BTreeSet<_> = self.roles.iter().collect();
        if roles.len() != self.roles.len() || self.roles.iter().any(|s| !role_name(s)) {
            return Err(invalid("Invalid or duplicate custom role"));
        }
        let mut sources = BTreeMap::new();
        for rule in &self.rules {
            let target = &rule.target;
            let category = match target {
                Neutral | Delete => rule.source.category,
                Plain
                | Para
                | Header { .. }
                | BlockQuote
                | NativeList
                | OrderedList
                | BulletList
                | DefinitionList { .. }
                | LineBlock
                | CodeBlock
                | HorizontalRule
                | Div
                | Table
                | Figure
                | RawBlock { .. } => StyleCategory::Paragraph,
                _ => StyleCategory::Character,
            };
            if !matches!(
                category,
                StyleCategory::Paragraph | StyleCategory::Character
            ) || category != rule.source.category
                || rule.source.name.trim().is_empty()
                || rule.source.group_path.iter().any(|g| g.is_empty())
            {
                return Err(invalid(
                    "Incompatible target category or invalid qualified style",
                ));
            }
            if let Some(previous) = sources.insert(&rule.source, rule)
                && previous != rule
            {
                return Err(invalid(
                    "Contradictory mapping rules for the same qualified style",
                ));
            }
            if category != StyleCategory::Paragraph
                && rule.generated_number_policy != GeneratedNumberPolicy::Preserve
            {
                return Err(invalid(
                    "Generated number policy requires a paragraph style",
                ));
            }
            if rule.roles.iter().collect::<BTreeSet<_>>().len() != rule.roles.len()
                || rule.roles.iter().any(|s| !roles.contains(s))
            {
                return Err(invalid("Unknown or repeated custom role"));
            }
            match target {
                Header { level } if !(1..=6).contains(level) => {
                    return Err(invalid("Header level must be 1 through 6"));
                }
                RawBlock {
                    format,
                    adapter_version,
                }
                | RawInline {
                    format,
                    adapter_version,
                } if format.trim().is_empty() || adapter_version.trim().is_empty() => {
                    return Err(invalid("Raw targets require a format and adapter version"));
                }
                DefinitionList {
                    term_role,
                    definition_role,
                } if term_role == definition_role
                    || !roles.contains(term_role)
                    || !roles.contains(definition_role) =>
                {
                    return Err(invalid(
                        "Expected distinct declared term and definition roles",
                    ));
                }
                Cite { citation_attribute } if !role_name(citation_attribute) => {
                    return Err(invalid(
                        "Citations need an explicit citation data attribute",
                    ));
                }
                _ => (),
            }
        }
        Ok(())
    }
}
fn system(key: &StyleKey) -> bool {
    matches!(
        (key.category, key.native_id.as_str()),
        (
            StyleCategory::Paragraph,
            "ParagraphStyle/$ID/NormalParagraphStyle" | "ParagraphStyle/$ID/[No paragraph style]"
        ) | (
            StyleCategory::Character,
            "CharacterStyle/$ID/[No character style]"
        )
    )
}
fn technical(target: Option<&MappingTarget>) -> bool {
    matches!(
        target,
        Some(Code | CodeBlock | Math | RawInline { .. } | RawBlock { .. })
    )
}
fn lookup<'a>(
    rules: &BTreeMap<&'a StyleKey, SafeInteger>,
    key: Option<&'a StyleKey>,
) -> Option<SafeInteger> {
    key.and_then(|k| rules.get(k).copied())
}
fn close_subtrees(placements: &[ResolvedNode], deleted: &mut [bool]) {
    for (i, node) in placements.iter().enumerate() {
        if node.parent.is_some_and(|p| deleted[idx(p)]) {
            deleted[i] = true;
        }
    }
}
pub(crate) fn map(
    id: EditorialId,
    e: &EditorialDocument,
    c: &CompoundDocument,
    p: &Package,
    profile: MappingProfile,
    policy: Option<ReferencePolicy>,
    remaining: u64,
) -> Result<(MappedDocument, Vec<Diagnostic>)> {
    let mut budget = remaining;
    // The profile is moved into the result. Reserve its encoded input and the temporary
    // borrowed indexes before validation and candidate matching allocate them.
    let profile_bytes = size(&profile, budget)?;
    crate::xml::charge(&mut budget, profile_bytes, "Mapping profile construction")?;
    let reserve = |budget: &mut u64, count: usize, width: u64| {
        crate::xml::charge(
            budget,
            (count as u64).saturating_mul(width),
            "Mapping projection construction",
        )
    };
    reserve(&mut budget, profile.rules.len() + profile.roles.len(), 128)?;
    profile.validate(remaining)?;
    if let Some(d) = e
        .diagnostics
        .iter()
        .find(|d| matches!(d.severity, Severity::Error))
    {
        return Err(EngineError::Diagnostic(Box::new(d.clone())));
    }
    reserve(&mut budget, e.styles.len(), 128)?;
    reserve(&mut budget, e.selected_placements.len(), 128)?;
    reserve(&mut budget, e.resolved.reference_graph.edges.len(), 32)?;
    let mut by_name = BTreeMap::<_, Vec<&StyleDescription>>::new();
    let catalog: BTreeMap<_, _> = e.styles.iter().map(|s| (&s.key, s)).collect();
    for s in &e.styles {
        by_name
            .entry((s.key.category, s.group_path.as_slice(), s.name.as_str()))
            .or_default()
            .push(s);
    }
    let mut rules = BTreeMap::new();
    let mut diagnostics = vec![];
    for (i, rule) in profile.rules.iter().enumerate() {
        match by_name
            .get(&(
                rule.source.category,
                rule.source.group_path.as_slice(),
                rule.source.name.as_str(),
            ))
            .map(Vec::as_slice)
        {
            Some([one]) => {
                rules.entry(&one.key).or_insert(safe(i));
            }
            Some(many) => {
                return Err(at(
                    "ambiguous-mapping",
                    "Qualified style resolves to multiple source identities",
                    &many[0].source,
                ));
            }
            None => {
                let source_bytes = size(&rule.source, budget)?;
                crate::xml::charge(
                    &mut budget,
                    source_bytes.saturating_mul(4) + 256,
                    "Mapping absent style diagnostic",
                )?;
                diagnostics.push(Diagnostic {
                    phase: "mapping".into(),
                    severity: Severity::Warning,
                    code: "absent-profile-style".into(),
                    message: format!("Profile style is absent: {:?}", rule.source),
                    part: None,
                    locator: None,
                });
            }
        }
    }
    for key in &e.used_styles {
        if !rules.contains_key(key) && !system(key) {
            let location = catalog
                .get(key)
                .map(|s| &s.source)
                .or_else(|| {
                    e.paragraphs.iter().find_map(|p| {
                        if p.style.as_ref() == Some(key) {
                            Some(&p.source)
                        } else {
                            p.runs
                                .iter()
                                .find(|r| r.styles.contains(key))
                                .map(|r| &r.source)
                        }
                    })
                })
                .expect("used style originates in retained content");
            return Err(at(
                "unmapped",
                &format!(
                    "Used {:?} style {} has no mapping",
                    key.category, key.native_id
                ),
                location,
            ));
        }
    }
    let n = Native {
        compound: c,
        package: p,
    };
    let target = |rule: Option<SafeInteger>| rule.map(|i| &profile.rules[idx(i)].target);
    let mut paragraphs = vec![];
    let mut events = vec![];
    let placements = &e.resolved.ordered_nodes;
    reserve(&mut budget, placements.len(), 3)?;
    let mut deleted = vec![false; placements.len()];
    // Native character ranges may contain only an anchor or equation. They still obey
    // an explicit deletion rule even when the shared paragraph has no text run.
    let mut range_rules = BTreeMap::new();
    if !e.resolved.math_tools_fields.is_empty()
        || rules.iter().any(|(key, rule)| {
            key.category == StyleCategory::Character && target(Some(*rule)) == Some(&Delete)
        })
    {
        let mut names = crate::styles::StyleIndex::default();
        for (i, s) in e
            .styles
            .iter()
            .enumerate()
            .filter(|(_, s)| s.key.category == StyleCategory::Character)
        {
            crate::xml::charge(
                &mut budget,
                ((s.key.native_id.len() + s.name.len()) as u64).saturating_mul(8) + 192,
                "Mapping character range style index",
            )?;
            names.register(s.key.category, &s.key.native_id, &s.name, i);
        }
        for &place in &e.selected_placements {
            let node = e.resolved.ordered_nodes[idx(place)].node;
            if n.name(node) == "CharacterStyleRange"
                && let Some(value) = n.attr(node, "AppliedCharacterStyle")
                && let Some(crate::styles::Candidate::Unique(i)) =
                    names.resolve(StyleCategory::Character, false, value)
                && let Some(rule) = lookup(&rules, Some(&e.styles[i].key))
            {
                if target(Some(rule)) == Some(&Delete) {
                    deleted[idx(place)] = true;
                }
                if !e.resolved.math_tools_fields.is_empty() {
                    reserve(&mut budget, 1, 64)?;
                    range_rules.insert(place, rule);
                }
            }
        }
    }
    reserve(&mut budget, e.resolved.math_tools_fields.len(), 1)?;
    let mut removed_fields = vec![false; e.resolved.math_tools_fields.len()];
    let mut deleted_runs = BTreeSet::new();
    let mut retained_occurrences: BTreeSet<_> =
        e.media.iter().map(|media| media.placement).collect();
    for p in &e.paragraphs {
        reserve(&mut budget, p.constituents.len(), 32)?;
    }
    let kept_members: BTreeSet<_> = e
        .paragraphs
        .iter()
        .filter(|p| target(lookup(&rules, p.style.as_ref())) != Some(&Delete))
        .flat_map(|p| p.constituents.iter().copied())
        .collect();
    for (pi, para) in e.paragraphs.iter().enumerate() {
        reserve(&mut budget, 1, 160)?;
        reserve(&mut budget, para.math_fields.len(), 16)?;
        let rule = lookup(&rules, para.style.as_ref());
        let block = target(rule);
        if block == Some(&Delete) {
            for &member in &para.constituents {
                if !kept_members.contains(&member) {
                    deleted[idx(member)] = true;
                }
            }
            for run in &para.runs {
                if run.kind == RunKind::Object {
                    deleted[idx(run.placement)] = true;
                } else {
                    deleted_runs.insert(run.placement);
                }
            }
            for field in &para.math_fields {
                removed_fields[idx(*field)] = true;
                let f = &e.resolved.math_tools_fields[idx(*field)];
                if f.kind != MathSourceKind::MathToolsAttribute {
                    deleted[idx(f.field_placement)] = true;
                }
            }
            if let Some(end) = para.source_break {
                deleted_runs.insert(end.placement);
            }
            let bytes = size(&para.source, budget)?;
            crate::xml::charge(&mut budget, bytes, "Mapping deleted paragraph provenance")?;
            events.push(event(
                "deleted-mapped-paragraph",
                para.source.clone(),
                Some(para.placement),
                para.runs.iter().map(|r| r.text.chars().count()).sum(),
                0,
            ));
            continue;
        }
        if matches!(block, Some(NativeList | BulletList | OrderedList)) {
            let proposed = para.proposed_list_target();
            let valid =
                proposed.is_some() && (block == Some(&NativeList) || block == proposed.as_ref());
            if !valid {
                return Err(at(
                    "incompatible-list-type",
                    "The selected list target requires a compatible native list type",
                    &para.source,
                ));
            }
        }
        if let Some(end) = para.source_break {
            retained_occurrences.insert(end.placement);
        }
        let mut runs = vec![];
        for (ri, run) in para.runs.iter().enumerate() {
            reserve(&mut budget, 1, 96)?;
            reserve(&mut budget, run.styles.len(), 8)?;
            let inline: Vec<_> = run
                .styles
                .iter()
                .filter_map(|s| lookup(&rules, Some(s)))
                .collect();
            if inline.iter().any(|&i| target(Some(i)) == Some(&Delete)) {
                let bytes = size(&run.source, budget)?;
                crate::xml::charge(&mut budget, bytes + 128, "Mapping deleted run provenance")?;
                events.push(event(
                    "deleted-mapped-run",
                    run.source.clone(),
                    Some(run.placement),
                    run.text.chars().count(),
                    0,
                ));
                deleted_runs.insert(run.placement);
                continue;
            }
            retained_occurrences.insert(run.placement);
            let verbatim = run.technical_text
                || technical(block)
                || inline.iter().any(|&i| technical(target(Some(i))));
            let text = text::mapped(run, &profile, verbatim, &mut events, &mut budget)?;
            runs.push(MappedRun {
                run: safe(ri),
                rules: inline,
                text,
            });
        }
        paragraphs.push(MappedParagraph {
            paragraph: safe(pi),
            math_fields: para.math_fields.clone(),
            rule,
            runs,
        });
    }
    // Fields may be outside a paragraph-style range, or attached to a shared
    // placement through an attribute. Use exact occurrence IDs for logical deletion.
    for (i, field) in e.resolved.math_tools_fields.iter().enumerate() {
        if !removed_fields[i]
            && e.selected_placements
                .binary_search(&field.field_placement)
                .is_ok()
        {
            retained_occurrences.insert(field.field_placement);
        }
    }
    for &position in &e.selected_placements {
        if crate::resolve::anchored_object(n.name(placements[idx(position)].node)) {
            retained_occurrences.insert(position);
        }
    }
    for run in deleted_runs.difference(&retained_occurrences) {
        deleted[idx(*run)] = true;
    }
    close_subtrees(placements, &mut deleted);
    // Track native content through the complete placement tree, including ancestors
    // crossed during selection. A link can survive through a field or image alone.
    #[derive(Clone, Copy, Default)]
    struct Children {
        lost: bool,
        kept: bool,
    }
    let mut children = vec![Children::default(); placements.len()];
    for (i, node) in placements.iter().enumerate().rev() {
        let lost = deleted[i] || children[i].lost;
        let kept = !deleted[i] && (children[i].kept || retained_occurrences.contains(&safe(i)));
        if lost
            && !kept
            && matches!(
                n.name(node.node),
                "HyperlinkTextSource" | "CrossReferenceSource"
            )
        {
            deleted[i] = true;
        }
        if let Some(parent) = node.parent {
            children[idx(parent)].lost |= lost;
            children[idx(parent)].kept |= kept;
        }
    }
    // Reference owners removed in the reverse pass also own wrapper/metadata children.
    close_subtrees(placements, &mut deleted);
    let mut selected = Vec::new();
    let mut lost = BTreeSet::new();
    let mut kept = BTreeSet::new();
    for &i in &e.selected_placements {
        let v = &e.resolved.ordered_nodes[idx(i)];
        if deleted[idx(i)] {
            lost.insert(v.node);
        } else {
            selected.push(i);
            kept.insert(v.node);
        }
    }
    paragraphs.retain_mut(|p| {
        let original = &e.paragraphs[idx(p.paragraph)];
        p.math_fields
            .retain(|f| !deleted[idx(e.resolved.math_tools_fields[idx(*f)].field_placement)]);
        p.runs
            .retain(|r| !deleted[idx(original.runs[idx(r.run)].placement)]);
        // In a bare group the first run supplies its provenance. Removing that
        // occurrence leaves the other native members and their break in place.
        !deleted[idx(original.placement)]
            || !p.runs.is_empty()
            || !p.math_fields.is_empty()
            || original
                .source_break
                .is_some_and(|end| !deleted[idx(end.placement)])
    });
    // Receipts only count text substitutions that survive a mapped ancestor's deletion.
    events.retain(|event| {
        !matches!(
            event.reason,
            "indesign-thin-to-nnbsp-v1" | "removed-soft-hyphen"
        ) || !event.placement.is_some_and(|i| deleted[idx(i)])
    });
    let linked_owners: BTreeSet<_> = e
        .resolved
        .reference_graph
        .edges
        .iter()
        .filter_map(|edge| {
            if edge.usage == ReferenceUse::PageItem
                && let ReferenceTarget::Internal { node } = edge.target
                && kept.contains(&node)
            {
                Some(edge.source)
            } else {
                None
            }
        })
        .collect();
    let mut deleted_targets = BTreeSet::new();
    for edge in &e.resolved.reference_graph.edges {
        if !kept.contains(&edge.source) && !linked_owners.contains(&edge.source) {
            continue;
        }
        let to = match edge.target {
            ReferenceTarget::Internal { node } => Some(node),
            ReferenceTarget::External { destination, .. } => destination,
            _ => None,
        };
        if let Some(node) = to
            && lost.contains(&node)
            && !kept.contains(&node)
        {
            if policy.is_some() && edge.usage == ReferenceUse::Hyperlink {
                reserve(&mut budget, 1, 64)?;
                deleted_targets.insert(node);
                continue;
            }
            return Err(at(
                "deleted-reference-target",
                "Explicit deletion removes the target of a retained reference",
                &n.source(edge.source, &mut budget)?,
            ));
        }
    }
    diagnostics.extend(summaries(&events));
    let mut field_ranges = BTreeMap::new();
    for range in e
        .resolved
        .paragraphs
        .iter()
        .flat_map(|p| &p.math_tools_ranges)
    {
        reserve(&mut budget, 1, 64)?;
        field_ranges.insert(range.field, range.character_placement);
    }
    let mut math_field_rules = BTreeMap::new();
    for (index, field) in e.resolved.math_tools_fields.iter().enumerate() {
        if removed_fields[index] || selected.binary_search(&field.field_placement).is_err() {
            continue;
        }
        let range = field_ranges.get(&safe(index)).copied().unwrap_or_else(|| {
            // A field outside a styled paragraph still has an actual placed owner.
            std::iter::successors(Some(field.owner_placement), |p| placements[idx(*p)].parent)
                .take_while(|p| {
                    !matches!(
                        n.name(placements[idx(*p)].node),
                        "Story" | "XmlStory" | "Footnote" | "EndnoteRange" | "Cell"
                    )
                })
                .find(|p| n.name(placements[idx(*p)].node) == "CharacterStyleRange")
        });
        if let Some(rule) = range.and_then(|r| range_rules.get(&r)) {
            reserve(&mut budget, 1, 64)?;
            math_field_rules.insert(safe(index), *rule);
        }
    }
    Ok((
        MappedDocument {
            reference_policy: policy,
            mapping_deleted_targets: deleted_targets.into_iter().collect(),
            editorial: id,
            math_field_rules,
            profile,
            paragraphs,
            selected_placements: selected,
            events,
        },
        diagnostics,
    ))
}
