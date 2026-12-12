//! Qualify links against this projection's actual anchors. Private markers exist only during rendering.
use super::*;
use iri_string::types::IriReferenceStr;
use unicode_normalization::char::is_combining_mark;

fn mail_domain(domain: &str) -> bool {
    if let Some(literal) = domain.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return if let Some((kind, address)) = literal.split_once(':') {
            kind.eq_ignore_ascii_case("IPv6") && address.parse::<std::net::Ipv6Addr>().is_ok()
        } else {
            literal.parse::<std::net::Ipv4Addr>().is_ok()
        };
    }
    // DNS octet limits apply to A-labels. The UTF-8 length of a Unicode label
    // is not its encoded DNS length; keep the original IRI spelling for the writer.
    !domain.is_empty()
        && (!domain.is_ascii() || domain.len() <= 253)
        && domain.split('.').all(|label| {
            !label.is_empty()
                && (!label.is_ascii() || label.len() <= 63)
                && !label.starts_with(is_combining_mark)
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || is_combining_mark(c))
        })
}

// Return the remainder after the mailbox's @ delimiter. A quoted local part can contain
// both commas and @, including quoted-pair escapes, so it precedes recipient-list splitting.
fn after_mail_local(address: &str) -> Option<&str> {
    if let Some(quoted) = address.strip_prefix('"') {
        let mut chars = quoted.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return quoted[i + 1..].strip_prefix('@'),
                '\\' => {
                    if chars.next().is_none_or(|(_, escaped)| escaped.is_control()) {
                        return None;
                    }
                }
                c if c.is_control() => return None,
                _ => {}
            }
        }
        None
    } else {
        let (local, rest) = address.split_once('@')?;
        local
            .split('.')
            .all(|atom| {
                !atom.is_empty()
                    && atom
                        .chars()
                        .all(|c| c.is_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c))
            })
            .then_some(rest)
    }
}

fn mail_recipients(mut value: &str) -> bool {
    loop {
        let Some(rest) = after_mail_local(value) else {
            return false;
        };
        let (domain, next) = rest
            .split_once(',')
            .map_or((rest, None), |(d, n)| (d, Some(n)));
        if !mail_domain(domain) {
            return false;
        }
        let Some(next) = next else { return true };
        value = next;
    }
}

fn portable_mailto(iri: &IriReferenceStr, path: &str) -> bool {
    if iri.authority_str().is_some()
        || iri.fragment_str().is_some()
        || iri.path_str().contains('/')
        || (!path.is_empty() && !mail_recipients(path))
    {
        return false;
    }
    // RFC 6068 permits recipients in the "to" header and a draft with only header fields.
    match iri.query_str() {
        None => !path.is_empty(),
        Some(query) => query.split('&').all(|field| {
            let Some((name, value)) = field.split_once('=') else {
                return false;
            };
            let Some(name) = crate::names::decode_uri(name) else {
                return false;
            };
            !name.is_empty()
                && !name.chars().any(|c| c.is_control() || c.is_whitespace())
                && (!matches!(name.to_ascii_lowercase().as_str(), "to" | "cc" | "bcc")
                    || crate::names::decode_uri(value).is_some_and(|value| mail_recipients(&value)))
        }),
    }
}

// Bracketed IPv6 and a reg-name go through different host parsers. For a network
// reg-name, percent-decoding precedes the URL Standard's forbidden-domain-code-point check.
fn portable_http_host(host: &str) -> bool {
    if let Some(ip) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return ip.parse::<std::net::Ipv6Addr>().is_ok();
    }
    crate::names::decode_uri(host).is_some_and(|name| {
        !name.is_empty()
            && !name
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || "#%/:<>?@[\\]^|".contains(c))
    })
}

fn external_loss(href: &str, source_document: bool) -> Option<&'static str> {
    const OTHER: &str = "link-removed-non-portable-target";
    const DOCUMENT: &str = "link-removed-source-document";
    if source_document {
        return Some(DOCUMENT);
    }
    let Ok(iri) = IriReferenceStr::new(href) else {
        return Some(OTHER);
    };
    let Some(path) = crate::names::decode_uri(iri.path_str()) else {
        return Some(OTHER);
    };
    if path.rsplit_once('.').is_some_and(|(_, ext)| {
        ext.eq_ignore_ascii_case("indd") || ext.eq_ignore_ascii_case("indb")
    }) {
        return Some(DOCUMENT);
    }
    let scheme = iri.scheme_str().unwrap_or("");
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        if iri.authority_components().is_some_and(|a| {
            portable_http_host(a.host())
                && a.port()
                    .is_none_or(|p| p.is_empty() || p.parse::<u16>().is_ok())
        }) {
            return None;
        }
    } else if scheme.eq_ignore_ascii_case("mailto") && portable_mailto(iri, &path) {
        return None;
    }
    Some(OTHER)
}

// Resolve only explicit format identities. Localized names or the digits in a label are insufficient.
fn page_formats<'a>(arena: &'a XmlArena, left: &mut u64) -> Result<BTreeSet<&'a str>> {
    let named = |n: &XmlNode, name: &str| {
        n.element_name()
            .is_some_and(|q| q.namespace.is_none() && q.local == name)
    };
    let mut formats = BTreeMap::new();
    for (i, n) in arena.nodes.iter().enumerate() {
        spend(left, 8)?;
        if named(n, "CrossReferenceFormat")
            && let Some(id) = n.attribute(None, "Self")
        {
            spend(left, 96 + id.len())?;
            formats
                .entry(id)
                .and_modify(|entry| *entry = None)
                .or_insert(Some((safe(i), false)));
        } else if named(n, "BuildingBlock")
            && n.attribute(None, "BlockType") == Some("PageNumberBuildingBlock")
            && let Some(parent) = n.parent
            && let Some(id) = arena.nodes[idx(parent)].attribute(None, "Self")
            && let Some(Some((format, page))) = formats.get_mut(id)
            && *format == parent
        {
            *page = true;
        }
    }
    Ok(formats
        .into_iter()
        .filter_map(|(id, v)| matches!(v, Some((_, true))).then_some(id))
        .collect())
}

pub(super) fn visible_label(inlines: &[Value], left: &mut u64) -> Result<bool> {
    let mut stack = vec![inlines];
    while let Some(nodes) = stack.pop() {
        for node in nodes {
            spend(left, 16)?;
            let children = match node["t"].as_str() {
                Some("Span" | "Cite" | "Quoted" | "Link") => node["c"][1].as_array(),
                Some(
                    "Emph" | "Strong" | "Underline" | "Strikeout" | "Superscript" | "Subscript"
                    | "SmallCaps",
                ) => node["c"].as_array(),
                Some("Space" | "SoftBreak" | "LineBreak") => None,
                Some("Str" | "Code" | "RawInline") => {
                    let text = if node["t"] == "Str" {
                        &node["c"]
                    } else {
                        &node["c"][1]
                    };
                    let text = text.as_str().unwrap_or("");
                    spend(left, text.len())?;
                    if !text.trim().is_empty() {
                        return Ok(true);
                    }
                    None
                }
                _ => return Ok(true),
            };
            if let Some(children) = children {
                stack.push(children);
            }
        }
    }
    Ok(false)
}

pub(super) fn anchor_id(v: &Value) -> Option<&str> {
    let attr = match v["t"].as_str()? {
        "Header" => v["c"].get(1)?,
        "Div" | "Span" | "Code" | "CodeBlock" | "Link" | "Image" | "Figure" | "Table" => {
            v["c"].get(0)?
        }
        _ => return None,
    };
    attr.get(0)?.as_str().filter(|s| !s.is_empty())
}

#[derive(Default)]
struct Census<'a> {
    ids: BTreeMap<&'a str, usize>,
    anchors: BTreeSet<SafeInteger>,
    sources: BTreeSet<SafeInteger>,
}

fn marker(v: &Value, kind: &str, field: &str) -> Option<SafeInteger> {
    if v["t"] == kind {
        v[field].as_u64()?.try_into().ok()
    } else {
        None
    }
}

impl<'a> Census<'a> {
    fn read(ast: &'a Value, left: &mut u64) -> Result<Self> {
        let mut result = Self::default();
        let mut stack = vec![(&ast["blocks"], true), (&ast["meta"], false)];
        while let Some((v, body)) = stack.pop() {
            spend(left, 24)?;
            if let Some(source) = marker(v, "Link", "idmlSource") {
                result.sources.insert(source);
            }
            if body {
                if let Some(n) = marker(v, "Span", "idmlAnchor") {
                    result.anchors.insert(n);
                }
                if let Some(id) = anchor_id(v) {
                    spend(left, 64 + id.len())?;
                    *result.ids.entry(id).or_default() += 1;
                }
            }
            match v {
                Value::Array(a) => {
                    spend(left, a.len().saturating_mul(16))?;
                    stack.extend(a.iter().map(|v| (v, body)));
                }
                Value::Object(o) => {
                    spend(left, o.len().saturating_mul(16))?;
                    stack.extend(o.values().map(|v| (v, body)));
                }
                _ => {}
            }
        }
        Ok(result)
    }
}

impl Renderer<'_> {
    pub(super) fn resolve_links(&mut self, ast: &mut Value, policy: ReferencePolicy) -> Result<()> {
        let census = Census::read(ast, &mut self.left)?;
        spend(&mut self.left, census.sources.len().saturating_mul(64))?;
        let mut retained = census.sources.clone();
        // A source with no runs never invokes the inline renderer. Only selected sources count.
        for &pos in &self.m.selected_placements {
            spend(&mut self.left, 8)?;
            let node = self.s.node(pos);
            if matches!(
                self.s.native.name(node),
                "CrossReferenceSource" | "HyperlinkTextSource"
            ) {
                spend(&mut self.left, 64)?;
                retained.insert(node);
            } else if let Some(&source) = self.item_links.get(&node) {
                spend(&mut self.left, 64)?;
                retained.insert(source);
            }
        }
        let formats = if retained
            .iter()
            .any(|&n| self.s.native.name(n) == "CrossReferenceSource")
        {
            page_formats(&self.s.native.package.xml["designmap.xml"], &mut self.left)?
        } else {
            BTreeSet::new()
        };
        let mut hrefs = BTreeMap::new();
        for source in retained {
            let Some(&edge) = self.edges.get(&source) else {
                continue;
            };
            let origin = &self.e.resolved.reference_graph.nodes[&source].source;
            spend(&mut self.left, 128)?;
            let destination = match edge.target {
                ReferenceTarget::Internal { node } => Some(node),
                ReferenceTarget::External { destination, .. } => destination,
                ReferenceTarget::Unresolved { .. } => None,
            };
            let (href, loss) = if !census.sources.contains(&source) {
                (None, Some("link-without-text"))
            } else if destination
                .is_some_and(|n| self.m.mapping_deleted_targets.binary_search(&n).is_ok())
            {
                (None, Some("link-removed-mapping-removed-target"))
            } else {
                match &edge.target {
                    ReferenceTarget::Internal { node } => {
                        let id = self.target_id(*node)?;
                        if self.s.native.name(*node) == "HyperlinkPageDestination" {
                            (None, Some("link-removed-page-destination"))
                        } else if !census.anchors.contains(node) || census.ids.get(id) != Some(&1) {
                            (None, Some("link-removed-excluded-target"))
                        } else {
                            let len = id.len();
                            spend(&mut self.left, len + 1)?;
                            (Some(format!("#{}", self.target_id(*node)?)), None)
                        }
                    }
                    ReferenceTarget::External { href, destination } => {
                        spend(&mut self.left, href.len().saturating_mul(3))?;
                        let file = destination.is_none_or(|n| {
                            self.s.native.name(n) == "HyperlinkExternalPageDestination"
                        });
                        let loss = external_loss(href, file);
                        (loss.is_none().then(|| href.clone()), loss)
                    }
                    ReferenceTarget::Unresolved { .. } => {
                        (None, Some("link-removed-unresolved-target"))
                    }
                }
            };
            let page = self.s.native.name(source) == "CrossReferenceSource"
                && self
                    .s
                    .native
                    .attr(source, "AppliedFormat")
                    .is_some_and(|id| formats.contains(id));
            if let Some(code) = loss.or(page.then_some("link-page-number-text")) {
                spend(&mut self.left, 256 + origin.part.len())?;
                let message = match code {
                    "link-page-number-text" => "The retained label contains a source page number",
                    "link-without-text" => "The retained hyperlink source has no visible label",
                    _ => "The native hyperlink has no portable destination in this projection",
                };
                if policy == ReferencePolicy::Strict {
                    return Err(at(
                        "unresolved_pandoc_link",
                        &format!("{code}: {message}"),
                        origin,
                    ));
                }
                self.diagnostics.push(Diagnostic {
                    phase: "editorial".into(),
                    severity: Severity::Warning,
                    code: code.into(),
                    message: message.into(),
                    part: Some(origin.part.clone()),
                    locator: Some(origin.locator),
                });
            }
            if let Some(href) = href {
                hrefs.insert(source, href);
            }
        }
        drop(census);
        rewrite(ast, &hrefs, &mut self.left)
    }
}

fn rewrite(ast: &mut Value, hrefs: &BTreeMap<SafeInteger, String>, left: &mut u64) -> Result<()> {
    let mut stack = vec![ast];
    while let Some(v) = stack.pop() {
        spend(left, 16)?;
        if marker(v, "Span", "idmlAnchor").is_some() {
            v.as_object_mut().unwrap().remove("idmlAnchor");
        }
        match v {
            Value::Object(obj) => {
                spend(left, obj.len().saturating_mul(8))?;
                stack.extend(obj.values_mut());
            }
            Value::Array(items) => {
                spend(left, items.len().saturating_mul(8))?;
                if items
                    .iter()
                    .any(|i| marker(i, "Link", "idmlSource").is_some())
                {
                    // Walk pending values in source order, including children spliced from a dropped link.
                    spend(
                        left,
                        items.len().saturating_mul(std::mem::size_of::<Value>()),
                    )?;
                    let mut pending = std::mem::take(items);
                    pending.reverse();
                    while let Some(mut item) = pending.pop() {
                        if let Some(source) = marker(&item, "Link", "idmlSource") {
                            if let Some(href) = hrefs.get(&source) {
                                spend(left, href.len())?;
                                item["c"][2][0] = href.as_str().into();
                                item.as_object_mut().unwrap().remove("idmlSource");
                            } else if let Value::Array(label) = item["c"][1].take() {
                                spend(
                                    left,
                                    label.len().saturating_mul(std::mem::size_of::<Value>()),
                                )?;
                                pending.extend(label.into_iter().rev());
                                continue;
                            }
                        }
                        items.push(item);
                    }
                }
                stack.extend(items);
            }
            _ => {}
        }
    }
    Ok(())
}
