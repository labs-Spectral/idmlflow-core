use super::serialize::Node;

/// These mixed-content primitives apply destructive whitespace changes only in
/// the historical wrapper. Editorial callers retain original text boundaries.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlinePolicy {
    Preserve,
    Wrapper,
}
pub(crate) fn inline_text(s: &str, policy: InlinePolicy) -> Option<String> {
    if policy == InlinePolicy::Preserve {
        return Some(s.into());
    }
    if s.trim().is_empty() {
        None
    } else {
        Some(s.replace(['\n', '\r'], ""))
    }
}
fn first(n: &Node) -> Option<char> {
    n.value()
        .and_then(|v| v.chars().next())
        .or_else(|| n.children.iter().find_map(first))
}
fn last(n: &Node) -> Option<char> {
    n.value()
        .and_then(|v| v.chars().next_back())
        .or_else(|| n.children.iter().rev().find_map(last))
}
pub(crate) fn should_insert_space(left: Option<char>, right: Option<char>) -> bool {
    match (left, right) {
        (Some(' ' | '’'), _) | (_, Some(' ' | '’')) => false,
        (Some('\'' | '(' | '['), _) => false,
        (_, Some(')' | ']' | ',' | '.' | '…' | ':' | ';' | '!' | '?')) => false,
        _ => true,
    }
}
fn blank(n: &Node) -> bool {
    n.value().is_some_and(|v| v.trim().is_empty())
}
pub(super) fn css_spaces(n: &mut Node) {
    for i in 1..n.children.len() {
        let left = &n.children[i - 1];
        if !left.is("phrase")
            || !left.attrs().iter().any(|a| {
                matches!(
                    a.name.local.as_str(),
                    "direction" | "transform" | "letter-spacing"
                )
            })
            || !blank(&n.children[i])
        {
            continue;
        }
        let insert = should_insert_space(last(left), n.children.get(i + 1).and_then(first));
        n.children[i] = Node::text(if insert { " ".into() } else { String::new() });
    }
    n.children.retain(|n| n.value() != Some(""));
}
pub(super) fn trim_around(n: &mut Node, target: &str) {
    let mut previous = false;
    let mut next = false;
    let mut right = vec![false; n.children.len()];
    for (i, c) in n.children.iter().enumerate().rev() {
        right[i] = next;
        if !blank(c) {
            next = c.is(target)
        }
    }
    let mut i = 0;
    n.children.retain(|c| {
        let keep = if blank(c) {
            !previous && !right[i]
        } else {
            previous = c.is(target);
            true
        };
        i += 1;
        keep
    });
}

pub(super) fn breaks(n: &mut Node, preserve: bool) {
    let ordinals = super::url_reflow::removable_breaks(&n.children);
    let mut removed = ordinals.into_iter().peekable();
    let mut result: Vec<Node> = vec![];
    for (i, c) in std::mem::take(&mut n.children).into_iter().enumerate() {
        if removed.next_if_eq(&i).is_some() {
            continue;
        }
        if c.is("br") && !preserve {
            if !result
                .last()
                .and_then(last)
                .is_some_and(char::is_whitespace)
            {
                result.push(Node::text(" ".into()))
            } else {
                result.extend(c.children)
            }
        } else {
            result.push(c)
        }
    }
    n.children = result;
}
pub(super) fn phrases(n: &mut Node, bindings: &std::collections::BTreeMap<usize, Vec<usize>>) {
    trim_around(n, "phrase");
    let mut joined: Vec<Node> = vec![];
    for c in std::mem::take(&mut n.children) {
        if c.is("phrase")
            && c.attrs().len() == 1
            && let Some(role) = c.get(None, "role")
            && let Some(previous) = joined.last_mut()
            && previous.is("phrase")
            && previous.attrs().len() == 1
            && previous.get(None, "role") == Some(role)
            && {
                let left = bindings.get(&previous.id).map(Vec::as_slice).unwrap_or(&[]);
                let right = bindings.get(&c.id).map(Vec::as_slice).unwrap_or(&[]);
                left.len() == right.len()
                    && left.iter().all(|&i| {
                        right.iter().any(|&j| {
                            let p = &previous.namespaces[i];
                            let q = &c.namespaces[j];
                            p.prefix == q.prefix && p.uri == q.uri
                        })
                    })
            }
        {
            previous.children.extend(c.children);
        } else {
            joined.push(c)
        }
    }
    n.children = joined;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phrase_spacing_distinguishes_preceding_and_following_punctuation() {
        for (c, after, before) in [
            (' ', false, false),
            ('’', false, false),
            ('\'', false, true),
            ('(', false, true),
            ('[', false, true),
            (')', true, false),
            (']', true, false),
            ('.', true, false),
            (',', true, false),
            ('!', true, false),
            ('?', true, false),
            (':', true, false),
            (';', true, false),
            ('…', true, false),
            ('«', true, true),
            ('\u{a0}', true, true),
            ('\t', true, true),
        ] {
            assert_eq!(should_insert_space(Some(c), None), after, "after {c:?}");
            assert_eq!(should_insert_space(None, Some(c)), before, "before {c:?}");
        }
    }

    #[test]
    fn boundary_policy_separates_writer_cleanup_from_editorial_text() {
        assert_eq!(
            inline_text(" \n ", InlinePolicy::Preserve).as_deref(),
            Some(" \n ")
        );
        assert_eq!(inline_text(" \n ", InlinePolicy::Wrapper), None);
        assert_eq!(
            inline_text("a\n  b", InlinePolicy::Wrapper).as_deref(),
            Some("a  b")
        );
        for (left, right, expected) in [
            (Some('x'), Some('y'), true),
            (None, None, true),
            (Some('’'), Some('a'), false),
            (Some('x'), Some('!'), false),
            (Some('x'), Some('’'), false),
        ] {
            assert_eq!(should_insert_space(left, right), expected);
        }
        let mut para = Node::element("para");
        let mut span = Node::element("phrase");
        span.set("direction", "ltr".into());
        let mut inner = Node::element("emphasis");
        inner.children.push(Node::text("a".into()));
        span.children.push(inner);
        para.children = vec![span, Node::text("\n  ".into()), Node::text("word".into())];
        css_spaces(&mut para);
        assert_eq!(para.children[1].value(), Some(" "));
        para.children[2] = Node::text("…".into());
        css_spaces(&mut para);
        assert_eq!(para.children.len(), 2);
        assert_eq!(para.children[1].value(), Some("…"));
    }
}
