use crate::{
    compound::PACKAGING,
    names::{NameIssue, hub_slug, style_name, unescape_style},
    package::Package,
    *,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn is_style_group(name: &str) -> bool {
    matches!(
        name,
        "RootParagraphStyleGroup"
            | "ParagraphStyleGroup"
            | "RootCharacterStyleGroup"
            | "CharacterStyleGroup"
            | "RootObjectStyleGroup"
            | "ObjectStyleGroup"
            | "RootTableStyleGroup"
            | "TableStyleGroup"
            | "RootCellStyleGroup"
            | "CellStyleGroup"
    )
}

impl StyleCategory {
    fn from_element(name: &str) -> Option<Self> {
        match name {
            "ParagraphStyle" => Some(Self::Paragraph),
            "CharacterStyle" => Some(Self::Character),
            "ObjectStyle" => Some(Self::Object),
            "TableStyle" => Some(Self::Table),
            "CellStyle" => Some(Self::Cell),
            _ => None,
        }
    }

    fn reference_category(property: &str) -> Option<Self> {
        match property {
            "AppliedParagraphStyle" => Some(Self::Paragraph),
            "AppliedCharacterStyle"
            | "NumberingCharacterStyle"
            | "DropCapStyle"
            | "AppliedNestedStyle"
            | "AppliedNestedLineStyle" => Some(Self::Character),
            "AppliedObjectStyle" => Some(Self::Object),
            "AppliedTableStyle" => Some(Self::Table),
            "AppliedCellStyle"
            | "BodyRegionCellStyle"
            | "HeaderRegionCellStyle"
            | "FooterRegionCellStyle"
            | "LeftColumnRegionCellStyle"
            | "RightColumnRegionCellStyle" => Some(Self::Cell),
            _ => None,
        }
    }
}

fn failure(code: &str, message: impl Into<String>, source: &SourceRef) -> EngineError {
    let mut error = EngineError::new(code, "inspect", message).in_part(&source.part);
    error.set_locator(Some(source.locator));
    error
}

/// Bound the materialized inspection as well as the immutable XML it reads.
struct InspectionBudget(u64);

impl InspectionBudget {
    // Use a fixed allowance for each record's metadata on both native and WASM.
    fn record(&mut self, text_bytes: usize, source: &SourceRef) -> Result<(), EngineError> {
        self.charge(256 + text_bytes as u64, source)
    }

    fn charge(&mut self, bytes: u64, source: &SourceRef) -> Result<(), EngineError> {
        self.0 = self
            .0
            .checked_sub(bytes)
            .ok_or_else(|| failure("limit_exceeded", "Inspection storage", source))?;
        Ok(())
    }

    fn warning(
        &mut self,
        diagnostics: &mut Vec<Diagnostic>,
        code: &'static str,
        message: &'static str,
        source: &SourceRef,
    ) -> Result<(), EngineError> {
        const PHASE: &str = "inspect";
        self.record(
            PHASE.len() + code.len() + message.len() + source.part.len(),
            source,
        )?;
        diagnostics.push(Diagnostic {
            phase: PHASE.into(),
            severity: Severity::Warning,
            code: code.into(),
            message: message.into(),
            part: Some(source.part.clone()),
            locator: Some(source.locator),
        });
        Ok(())
    }

    fn usage(&mut self, usage: &StyleUsage) -> Result<(), EngineError> {
        self.record(
            source_bytes(&usage.source)
                + usage.property.len()
                + usage.reference.len()
                + usage.style.as_ref().map_or(0, |key| key.native_id.len()),
            &usage.source,
        )
    }

    fn link(&mut self, link: &SourceLink) -> Result<(), EngineError> {
        self.record(
            source_bytes(&link.source) + link.property.len() + link.reference.len(),
            &link.source,
        )
    }

    fn property(&mut self, property: &StyleProperty) -> Result<(), EngineError> {
        let name = &property.name;
        self.record(
            name.local.len()
                + name.namespace.as_ref().map_or(0, String::len)
                + name.prefix.as_ref().map_or(0, String::len)
                + property.value.len()
                + source_bytes(&property.source),
            &property.source,
        )
    }
}

fn source_bytes(source: &SourceRef) -> usize {
    source.part.len() + source.native_id.as_ref().map_or(0, String::len)
}

fn normalized(
    value: &str,
    source: &SourceRef,
    diagnostics: &mut Vec<Diagnostic>,
    budget: &mut InspectionBudget,
) -> Result<String, EngineError> {
    let (name, issues) = style_name(value);
    for issue in issues {
        let (code, description) = match issue {
            NameIssue::InvalidCharacter => (
                "invalid_style_name_character",
                "Removed an escaped character invalid in XML",
            ),
            NameIssue::InvalidUtf8 => (
                "invalid_style_name_encoding",
                "Retained an invalid UTF-8 escape",
            ),
        };
        budget.warning(diagnostics, code, description, source)?;
    }
    Ok(name)
}

struct Scan<'a> {
    sources: Vec<(&'a str, &'a XmlNode)>,
    children: Vec<Vec<usize>>,
    document: &'a CompoundDocument,
}

impl<'a> Scan<'a> {
    fn new(document: &'a CompoundDocument, package: &'a Package) -> Self {
        let mut children = vec![Vec::new(); document.nodes.len()];
        let mut sources = Vec::with_capacity(document.nodes.len());
        for (index, node) in document.nodes.iter().enumerate() {
            sources.push(document.source(package, index));
            if let Some(parent) = node.parent {
                children[parent.get() as usize].push(index);
            }
        }
        Self {
            sources,
            children,
            document,
        }
    }
    fn source(&self, index: usize) -> SourceRef {
        let (part, node) = self.sources[index];
        node.source_ref(part)
    }
    fn local(&self, index: usize) -> Option<&str> {
        self.sources[index]
            .1
            .element_name()
            .filter(|name| name.namespace.is_none())
            .map(|name| name.local.as_str())
    }
    fn parent(&self, index: usize) -> Option<usize> {
        self.document.nodes[index].parent.map(|p| p.get() as usize)
    }
    fn packaging(&self, index: usize, name: &str) -> bool {
        self.sources[index]
            .1
            .element_name()
            .is_some_and(|n| n.namespace.as_deref() == Some(PACKAGING) && n.local == name)
    }
    fn text(&self, index: usize) -> String {
        let mut text = String::new();
        let mut pending = vec![index];
        while let Some(next) = pending.pop() {
            match &self.sources[next].1.kind {
                XmlNodeKind::Text { value } | XmlNodeKind::Cdata { value } => text.push_str(value),
                XmlNodeKind::Element { .. } => pending.extend(self.children[next].iter().rev()),
                XmlNodeKind::Comment { .. } | XmlNodeKind::ProcessingInstruction { .. } => (),
            }
        }
        text
    }
    fn element_property(&self, index: usize) -> StyleProperty {
        StyleProperty {
            name: self.sources[index]
                .1
                .element_name()
                .expect("property element")
                .clone(),
            source: self.source(index),
            representation: StylePropertyRepresentation::Element,
            value: self.text(index),
        }
    }
    fn group_path(&self, index: usize) -> Option<Vec<usize>> {
        let mut groups = Vec::new();
        let mut parent = self.parent(index)?;
        while self.local(parent).is_some_and(is_style_group) {
            groups.push(parent);
            parent = self.parent(parent)?;
        }
        if !self.packaging(parent, "Styles") {
            return None;
        }
        groups.reverse();
        Some(groups)
    }
    fn style(
        &self,
        index: usize,
        category: StyleCategory,
        diagnostics: &mut Vec<Diagnostic>,
        budget: &mut InspectionBudget,
    ) -> Result<Option<StyleDescription>, EngineError> {
        let Some(groups) = self.group_path(index) else {
            return Ok(None);
        };
        let (_, node) = self.sources[index];
        let source = self.source(index);
        let native_id = source
            .native_id
            .as_ref()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                failure(
                    "missing_style_identity",
                    "A style definition has no native Self",
                    &source,
                )
            })?
            .clone();
        let key = StyleKey {
            category,
            native_id,
        };
        let name = node.attribute(None, "Name").unwrap_or_default().to_owned();
        let normalized_name = normalized(&name, &source, diagnostics, budget)?;
        let hub_slug = hub_slug(&normalized_name);
        budget.record(
            source_bytes(&source)
                + key.native_id.len()
                + name.len()
                + normalized_name.len()
                + hub_slug.len(),
            &source,
        )?;
        let mut group_path = Vec::new();
        let mut normalized_group_path = Vec::new();
        for group in groups {
            if let Some(name) = self.sources[group].1.attribute(None, "Name") {
                let group_source = self.source(group);
                budget.record(name.len(), &group_source)?;
                let decoded = normalized(name, &group_source, diagnostics, budget)?;
                budget.record(decoded.len(), &group_source)?;
                group_path.push(name.to_owned());
                normalized_group_path.push(decoded);
            }
        }
        let mut native_properties = Vec::new();
        let mut based_on = None;
        for attribute in node.attributes() {
            if attribute.name.namespace.is_none()
                && matches!(attribute.name.local.as_str(), "Self" | "Name")
            {
                continue;
            }
            if attribute.name.namespace.is_none() && attribute.name.local == "BasedOn" {
                based_on = Some(BasedOn {
                    reference: attribute.value.clone(),
                    value_type: None,
                    source: source.clone(),
                    resolved: None,
                });
            } else {
                let property = attribute_property(attribute, &source);
                budget.property(&property)?;
                native_properties.push(property);
            }
        }
        for &properties in &self.children[index] {
            if self.local(properties) != Some("Properties") {
                continue;
            }
            for &property in &self.children[properties] {
                let property_node = self.sources[property].1;
                if property_node.element_name().is_none() {
                    continue;
                }
                if self.local(property) == Some("BasedOn") {
                    if based_on.is_some() {
                        return Err(failure(
                            "multiple_style_bases",
                            "A style has more than one BasedOn",
                            &self.source(property),
                        ));
                    }
                    based_on = Some(BasedOn {
                        reference: self.text(property),
                        value_type: property_node.attribute(None, "type").map(str::to_owned),
                        source: self.source(property),
                        resolved: None,
                    });
                } else {
                    let property = self.element_property(property);
                    budget.property(&property)?;
                    native_properties.push(property);
                }
            }
        }
        if let Some(base) = &based_on {
            budget.record(
                source_bytes(&base.source)
                    + base.reference.len()
                    + base.value_type.as_ref().map_or(0, String::len),
                &base.source,
            )?;
        }
        Ok(Some(StyleDescription {
            key,
            source,
            name,
            group_path,
            normalized_name,
            normalized_group_path,
            hub_slug,
            based_on,
            native_properties,
            effective_properties: Vec::new(),
        }))
    }
    fn text_defaults(&self, index: usize) -> Vec<StyleProperty> {
        let (_, node) = self.sources[index];
        let source = self.source(index);
        let mut defaults: Vec<_> = node
            .attributes()
            .iter()
            .filter(|a| {
                a.name.namespace.is_none()
                    && matches!(
                        a.name.local.as_str(),
                        "NumberingApplyRestartPolicy" | "NumberingContinue"
                    )
            })
            .map(|a| attribute_property(a, &source))
            .collect();
        defaults.extend(
            self.children[index]
                .iter()
                .filter(|&&child| self.local(child) == Some("NumberingFormat"))
                .map(|&child| self.element_property(child)),
        );
        defaults
    }
}

fn attribute_property(attribute: &XmlAttribute, source: &SourceRef) -> StyleProperty {
    StyleProperty {
        name: attribute.name.clone(),
        source: source.clone(),
        representation: StylePropertyRepresentation::Attribute,
        value: attribute.value.clone(),
    }
}

// A normalized spelling can resolve only if it has one candidate of the requested category.
#[derive(Clone, Copy)]
pub(crate) enum Candidate {
    Unique(usize),
    Ambiguous,
}
type Aliases = BTreeMap<StyleCategory, BTreeMap<String, Candidate>>;

fn add_alias(aliases: &mut Aliases, category: StyleCategory, spelling: String, index: usize) {
    aliases
        .entry(category)
        .or_default()
        .entry(spelling)
        .and_modify(|candidate| *candidate = Candidate::Ambiguous)
        .or_insert(Candidate::Unique(index));
}
fn candidate(aliases: &Aliases, category: StyleCategory, reference: &str) -> Option<Candidate> {
    aliases.get(&category)?.get(reference).copied()
}

#[derive(Default)]
pub(crate) struct StyleIndex {
    native_ids: Aliases,
    escaped_ids: Aliases,
    names: Aliases,
}

impl StyleIndex {
    fn index(
        styles: &[StyleDescription],
        diagnostics: &mut Vec<Diagnostic>,
        budget: &mut InspectionBudget,
    ) -> Result<Self, EngineError> {
        let mut model = Self::default();
        let mut slugs = BTreeSet::new();
        for (index, style) in styles.iter().enumerate() {
            let native = &style.key.native_id;
            if candidate(&model.native_ids, style.key.category, native).is_some() {
                return Err(failure(
                    "duplicate_style_identity",
                    format!("Duplicate native style identity {native:?}"),
                    &style.source,
                ));
            }
            model.register(style.key.category, native, &style.name, index);
            if !slugs.insert(&style.hub_slug) {
                budget.warning(
                    diagnostics,
                    "style_slug_collision",
                    "This candidate Hub slug is shared by multiple styles",
                    &style.source,
                )?;
            }
        }
        Ok(model)
    }
    pub(crate) fn register(
        &mut self,
        category: StyleCategory,
        native: &str,
        name: &str,
        index: usize,
    ) {
        add_alias(&mut self.native_ids, category, native.to_owned(), index);
        add_alias(
            &mut self.escaped_ids,
            category,
            unescape_style(native).0,
            index,
        );
        add_alias(&mut self.names, category, name.to_owned(), index);
    }
    fn object(&self, category: StyleCategory, reference: &str) -> Option<Candidate> {
        candidate(&self.native_ids, category, reference)
            .or_else(|| candidate(&self.escaped_ids, category, &unescape_style(reference).0))
    }
    pub(crate) fn resolve(
        &self,
        category: StyleCategory,
        by_name: bool,
        reference: &str,
    ) -> Option<Candidate> {
        if by_name {
            candidate(&self.names, category, reference)
        } else {
            self.object(category, reference)
        }
    }
}

fn resolve_reference(
    result: Option<Candidate>,
    source: &SourceRef,
    diagnostics: &mut Vec<Diagnostic>,
    budget: &mut InspectionBudget,
) -> Result<Option<usize>, EngineError> {
    let (code, problem) = match result {
        Some(Candidate::Unique(index)) => return Ok(Some(index)),
        Some(Candidate::Ambiguous) => (
            "ambiguous_style_reference",
            "Multiple styles match this reference",
        ),
        None => ("missing_style_reference", "No style matches this reference"),
    };
    budget.warning(diagnostics, code, problem, source)?;
    Ok(None)
}

fn resolve_bases(
    styles: &mut [StyleDescription],
    index: &StyleIndex,
    diagnostics: &mut Vec<Diagnostic>,
    budget: &mut InspectionBudget,
) -> Result<Vec<Option<usize>>, EngineError> {
    let mut parents = vec![None; styles.len()];
    let keys: Vec<_> = styles.iter().map(|style| style.key.clone()).collect();
    for (i, style) in styles.iter_mut().enumerate() {
        let Some(base) = style.based_on.as_mut() else {
            continue;
        };
        // The reference explicitly suppresses a literal @Self value (X044).
        if base.reference == style.key.native_id {
            continue;
        }
        let by_name = match base.value_type.as_deref() {
            Some("string") => true,
            None | Some("object") => false,
            Some(_) => {
                budget.warning(
                    diagnostics,
                    "unsupported_style_reference_type",
                    "Unsupported BasedOn reference type",
                    &base.source,
                )?;
                continue;
            }
        };
        if let Some(target) = resolve_reference(
            index.resolve(style.key.category, by_name, &base.reference),
            &base.source,
            diagnostics,
            budget,
        )? {
            let key = &keys[target];
            budget.charge(key.native_id.len() as u64, &base.source)?;
            base.resolved = Some(key.clone());
            parents[i] = Some(target);
        }
    }
    Ok(parents)
}

fn effective_properties(
    styles: &mut [StyleDescription],
    parents: &[Option<usize>],
    text_defaults: &[StyleProperty],
    budget: &mut InspectionBudget,
) -> Result<(), EngineError> {
    let mut done = vec![false; styles.len()];
    let mut visited = vec![false; styles.len()];
    let mut lineage = Vec::new();
    for index in 0..styles.len() {
        let mut next = index;
        while !done[next] {
            let style = &styles[next];
            if visited[next] {
                return Err(failure(
                    "style_inheritance_cycle",
                    format!("Cyclic inheritance for {:?}", style.key),
                    &style.based_on.as_ref().expect("cycle has a base").source,
                ));
            }
            visited[next] = true;
            lineage.push(next);
            match parents[next] {
                Some(base) => next = base,
                None => break,
            }
        }
        while let Some(index) = lineage.pop() {
            let style = &styles[index];
            let inherited = if let Some(parent) = parents[index] {
                styles[parent].effective_properties.as_slice()
            } else if style.key.category == StyleCategory::Paragraph && style.based_on.is_none() {
                text_defaults
            } else {
                &[]
            };
            let mut properties = BTreeMap::new();
            for property in inherited.iter().chain(&style.native_properties) {
                properties.insert((&property.name.namespace, &property.name.local), property);
            }
            let mut effective = Vec::with_capacity(properties.len());
            for property in properties.into_values() {
                budget.property(property)?;
                effective.push(property.clone());
            }
            styles[index].effective_properties = effective;
            done[index] = true;
        }
    }
    Ok(())
}

pub(crate) fn has_binding(reference: &str) -> bool {
    !reference.is_empty() && reference != "n"
}

fn style_usage(
    index: &StyleIndex,
    styles: &[StyleDescription],
    diagnostics: &mut Vec<Diagnostic>,
    source: SourceRef,
    property: &str,
    reference: &str,
    budget: &mut InspectionBudget,
) -> Result<Option<StyleUsage>, EngineError> {
    let Some(category) = StyleCategory::reference_category(property) else {
        return Ok(None);
    };
    // Empty references and the literal IDML null sentinel do not represent a style.
    if !has_binding(reference) {
        return Ok(None);
    }
    let style = resolve_reference(
        index.object(category, reference),
        &source,
        diagnostics,
        budget,
    )?
    .map(|target| styles[target].key.clone());
    Ok(Some(StyleUsage {
        source,
        category,
        property: property.into(),
        reference: reference.into(),
        style,
    }))
}

pub(crate) fn inspect(
    package: &Package,
    compound: &CompoundDocument,
    options: InspectOptions,
    construction_limit: Option<u64>,
) -> EngineResult<Inspection> {
    let mut budget = InspectionBudget(
        construction_limit.unwrap_or(package.metadata.limits.max_artifact_bytes.get()),
    );
    if construction_limit.is_some() {
        crate::xml::charge(
            &mut budget.0,
            (compound.nodes.len() as u64).saturating_mul(64),
            "Editorial style inspection construction",
        )?;
    }
    let scan = Scan::new(compound, package);
    let mut diagnostics = Vec::new();
    let mut styles = Vec::new();
    let mut text_defaults = Vec::new();
    let mut source_ids = Vec::new();
    for (index, &(_, node)) in scan.sources.iter().enumerate() {
        if let Some(source) = &compound.nodes[index].included_from {
            budget.record(source_bytes(source), source)?;
            source_ids.push(source.clone());
        }
        if node.element_name().is_none() {
            continue;
        }
        let source = scan.source(index);
        budget.record(source_bytes(&source), &source)?;
        source_ids.push(source);
        if let Some(category) = scan.local(index).and_then(StyleCategory::from_element)
            && let Some(style) = scan.style(index, category, &mut diagnostics, &mut budget)?
        {
            styles.push(style);
        }
        if scan.local(index) == Some("TextDefault")
            && scan
                .parent(index)
                .is_some_and(|parent| scan.packaging(parent, "Preferences"))
        {
            let defaults = scan.text_defaults(index);
            for property in &defaults {
                budget.property(property)?;
            }
            text_defaults.extend(defaults);
        }
    }
    let index = StyleIndex::index(&styles, &mut diagnostics, &mut budget)?;
    let parents = resolve_bases(&mut styles, &index, &mut diagnostics, &mut budget)?;
    effective_properties(&mut styles, &parents, &text_defaults, &mut budget)?;
    let mut style_usages = Vec::new();
    let mut links = Vec::new();
    for (i, &(_, node)) in scan.sources.iter().enumerate() {
        for attribute in node.attributes() {
            if attribute.name.namespace.is_some() {
                continue;
            }
            let property = attribute.name.local.as_str();
            if StyleCategory::reference_category(property).is_some()
                && let Some(usage) = style_usage(
                    &index,
                    &styles,
                    &mut diagnostics,
                    scan.source(i),
                    property,
                    &attribute.value,
                    &mut budget,
                )?
            {
                budget.usage(&usage)?;
                style_usages.push(usage);
            }
            if matches!(
                (scan.local(i), property),
                (Some("Link"), "LinkResourceURI")
                    | (Some("Hyperlink"), "Source")
                    | (Some("HyperlinkURLDestination"), "DestinationURL")
            ) {
                let link = SourceLink {
                    source: scan.source(i),
                    property: property.into(),
                    reference: attribute.value.clone(),
                };
                budget.link(&link)?;
                links.push(link);
            }
        }
        if let Some(property) = scan
            .local(i)
            .filter(|p| StyleCategory::reference_category(p).is_some())
            && scan.parent(i).and_then(|parent| scan.local(parent)) == Some("Properties")
            && let Some(usage) = style_usage(
                &index,
                &styles,
                &mut diagnostics,
                scan.source(i),
                property,
                &scan.text(i),
                &mut budget,
            )?
        {
            budget.usage(&usage)?;
            style_usages.push(usage);
        }
        if scan.local(i) == Some("Destination")
            && scan
                .parent(i)
                .and_then(|parent| scan.parent(parent))
                .and_then(|parent| scan.local(parent))
                == Some("Hyperlink")
        {
            let link = SourceLink {
                source: scan.source(i),
                property: "Destination".into(),
                reference: scan.text(i),
            };
            budget.link(&link)?;
            links.push(link);
        }
    }
    let mut output = OperationOutput::new(Inspection {
        source_hash: compound.source_hash.clone(),
        options,
        effective_options: compound.effective_options.clone(),
        source_ids,
        styles,
        style_usages,
        links,
    });
    output.diagnostics = diagnostics;
    Ok(output)
}
