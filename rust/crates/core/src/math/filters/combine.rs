use super::*;
const FUNCTIONS: &str = "arccos|arcsin|arctan|arg|cos|cosh|cot|coth|cov|csc|deg|det|dim|exp|gcd|glb|hom|lm|inf|int|ker|lg|lim|ln|log|lub|max|min|mod|Pr|Re|sev|sgn|sin|sinh|sup|tan|tanh|var";
static FUNCTION_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(FUNCTIONS).unwrap());
static LETTER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}+").unwrap());
fn tokens(n: &Node, regex: &Regex, fuel: &mut Fuel) -> R<Vec<Node>> {
    let mut out = vec![];
    let mut start = 0;
    let s = n.scalar();
    for m in regex.find_iter(s) {
        if start < m.start() {
            out.push(fuel.copy_token(n, "mn", &s[start..m.start()])?)
        }
        out.push(fuel.copy_token(n, "mi", m.as_str())?);
        start = m.end();
    }
    if start < s.len() {
        out.push(fuel.copy_token(n, "mn", &s[start..])?)
    }
    Ok(out)
}
pub(in crate::math) fn split(root: &mut Node, fuel: &mut Fuel) -> R<()> {
    rewrite(root, &mut |n| {
        if n.name == "mn" && LETTER_RE.is_match(n.scalar()) {
            Ok(vec![el("mrow", tokens(&n, &LETTER_RE, fuel)?)])
        } else {
            Ok(vec![n])
        }
    })
}
#[derive(Clone, Copy)]
enum Pass {
    Numbers,
    Identifiers,
    Text,
}
fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\n' | '\r' | '\t')
}
fn group(n: &mut Node, pass: Pass) -> R<()> {
    let kids = std::mem::take(&mut n.kids);
    let count = |k: &str| kids.iter().filter(|c| c.name == k).count();
    let active = match pass {
        Pass::Numbers => count("mn") >= 2,
        Pass::Identifiers => kids.iter().any(|c| {
            c.name == "mi" && c.scalar().chars().count() == 1 && c.scalar().contains(xml_space)
        }),
        Pass::Text => {
            count("mtext") >= 2
                || kids
                    .iter()
                    .filter(|c| c.name == "mi" && c.get("mathvariant") == "normal")
                    .count()
                    >= 2
        }
    };
    if !active {
        n.kids = kids;
        return Ok(());
    }
    let mut keys = Vec::with_capacity(kids.len());
    let mut prev: Option<&Node> = None;
    let mut next = kids.iter().filter(|c| element(c)).peekable();
    for c in &kids {
        if element(c) {
            next.next();
        }
        let key = match pass {
            Pass::Numbers => c.name == "mn",
            Pass::Identifiers | Pass::Text => {
                let eligible = match pass {
                    Pass::Identifiers => c.name == "mi" && !c.attrs.contains_key("mathvariant"),
                    _ => {
                        matches!(c.name.as_str(), "mi" | "mtext")
                            && (c.get("mathvariant") == "normal"
                                || c.name == "mtext" && !c.attrs.contains_key("mathvariant"))
                    }
                };
                eligible
                    && (prev.is_none_or(|p| {
                        p.name != "mi" && (matches!(pass, Pass::Identifiers) || p.name != "mtext")
                    }) || c
                        .attrs
                        .iter()
                        .filter(|(k, _)| *k != "mathvariant")
                        .all(|(_, v)| {
                            prev.into_iter()
                                .chain(next.peek().copied())
                                .any(|p| p.attrs.values().any(|value| value == v))
                        }))
            }
        };
        keys.push(if key { c.name.as_str() } else { "" });
        if element(c) {
            prev = Some(c)
        }
    }
    let mut groups = vec![];
    let mut i = 0;
    while i < keys.len() {
        let k = keys[i];
        let end = i + 1 + keys[i + 1..].iter().take_while(|&v| *v == k).count();
        groups.push((!k.is_empty(), end - i));
        i = end;
    }
    let mut it = kids.into_iter();
    for (key, len) in groups {
        let mut g = it.by_ref().take(len).collect::<Vec<_>>();
        if !key
            || matches!(pass, Pass::Identifiers)
                && !g.iter().any(|c| c.scalar().contains(xml_space))
        {
            n.kids.append(&mut g);
            continue;
        }
        let s = g.iter().map(Node::scalar).collect::<String>();
        let mut first = g.into_iter().next().unwrap();
        first.kids = vec![text(&s)];
        if matches!(pass, Pass::Identifiers) {
            first = first.attr("mathvariant", "italic")
        }
        if matches!(pass, Pass::Numbers) && first.attrs.remove("start-function").is_some() {
            first.name = "mi".into();
            first
                .attrs
                .entry("mathvariant".into())
                .or_insert("normal".into());
        }
        n.kids.push(first);
    }
    Ok(())
}
pub(in crate::math) fn combine(n: &mut Node, fuel: &mut Fuel) -> R<()> {
    fn scripts(n: &mut Node) {
        let active = ["msub", "msup"]
            .iter()
            .any(|name| n.children(name).take(2).count() == 2);
        let mut kids = std::mem::take(&mut n.kids).into_iter().peekable();
        while let Some(mut child) = kids.next() {
            let eligible =
                |c: &Node| matches!(c.name.as_str(), "msub" | "msup") && elements(c) <= 1;
            let dissolve = matches!(n.name.as_str(), "msub" | "msup")
                && child.name == "mrow"
                && elements(&child) == 1;
            let join = active
                && eligible(&child)
                && kids
                    .peek()
                    .is_some_and(|c| eligible(c) && c.name == child.name);
            scripts(&mut child);
            if join {
                let mut joined = child.kids;
                while kids
                    .peek()
                    .is_some_and(|c| eligible(c) && c.name == child.name)
                {
                    let mut member = kids.next().unwrap();
                    scripts(&mut member);
                    joined.append(&mut member.kids);
                }
                n.kids.push(el(&child.name, vec![el("mrow", joined)]));
            } else if dissolve {
                n.kids.append(&mut child.kids)
            } else {
                n.kids.push(child)
            }
        }
    }
    scripts(n);
    for pass in [Pass::Numbers, Pass::Identifiers, Pass::Text] {
        walk(n, &mut |c| group(c, pass))?;
    }
    rewrite(n, &mut |mut c| {
        if matches!(c.name.as_str(), "mi" | "mn") {
            c.attrs.remove("start-function");
        }
        if c.name == "mn" {
            tokens(&c, &FUNCTION_RE, fuel)
        } else {
            Ok(vec![c])
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn joins_adjacent_scripts_using_their_original_parent_context() {
        let script = |value| el("msub", vec![el("mrow", vec![value])]);
        let mut m = el(
            "math",
            vec![script(token("mi", "λ")), script(script(token("mi", "λ")))],
        );
        combine(&mut m, &mut Fuel(10000)).unwrap();
        let children = &m.kids[0].kids[0].kids;
        assert_eq!(children[0].name, "mi");
        assert_eq!(children[1].name, "msub");
        assert_eq!(children[1].kids[0].name, "mi");
    }
}
