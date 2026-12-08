use super::*;
fn incomplete(n: &Node) -> bool {
    match n.name.as_str() {
        "msub" | "msup" => elements(n) == 1,
        "msubsup" => elements(n) <= 2,
        _ => false,
    }
}
fn missing_pre_base(n: &Node) -> bool {
    n.name == "mmultiscripts"
        && n.kids
            .iter()
            .take_while(|c| c.name != "mprescripts")
            .filter(|c| element(c))
            .count()
            % 2
            == 0
}
fn protected(n: &Node) -> bool {
    matches!(
        n.name.as_str(),
        "mfrac"
            | "mroot"
            | "msub"
            | "msup"
            | "msubsup"
            | "munder"
            | "mover"
            | "munderover"
            | "mmultiscripts"
    )
}
fn copy(n: &Node, fuel: &mut Fuel) -> R<Node> {
    fn measure(n: &Node, fuel: &mut Fuel, depth: u64) -> R<()> {
        if depth == 0 {
            return Err(limit());
        }
        fuel.charge(
            48 + n.name.len()
                + n.value.len()
                + n.attrs
                    .iter()
                    .map(|(k, v)| k.len() + v.len() + 16)
                    .sum::<usize>(),
        )?;
        for child in &n.kids {
            measure(child, fuel, depth - 1)?
        }
        Ok(())
    }
    measure(n, fuel, MAX_TREE_DEPTH - 1)?;
    Ok(n.clone())
}
// Evaluate keep/next-match against immutable input positions. In particular a borrowed
// base can itself select its following sibling; detaching it loses that relationship.
struct Position<'a> {
    node: &'a Node,
    parent: Option<usize>,
    previous: Option<usize>,
    next: Option<usize>,
    children: Vec<usize>,
}
struct Repair<'a, 'b> {
    positions: Vec<Position<'a>>,
    fuel: &'b mut Fuel,
}
impl<'a> Repair<'a, '_> {
    fn index(&mut self, node: &'a Node, parent: Option<usize>) -> R<usize> {
        self.fuel
            .charge(64 + node.kids.len() * std::mem::size_of::<usize>())?;
        let index = self.positions.len();
        self.positions.push(Position {
            node,
            parent,
            previous: None,
            next: None,
            children: Vec::with_capacity(node.kids.len()),
        });
        let mut previous: Option<usize> = None;
        for child in &node.kids {
            let i = self.index(child, Some(index))?;
            self.positions[index].children.push(i);
            if element(child) {
                if let Some(p) = previous {
                    self.positions[p].next = Some(i);
                }
                self.positions[i].previous = previous;
                previous = Some(i);
            }
        }
        Ok(index)
    }
    fn matches(&self, i: Option<usize>, p: impl FnOnce(&Node) -> bool) -> bool {
        i.is_some_and(|i| p(self.positions[i].node))
    }
    fn children(&mut self, i: usize, depth: u64) -> R<Vec<Node>> {
        let mut out = Vec::new();
        for k in 0..self.positions[i].children.len() {
            let child = self.positions[i].children[k];
            if let Some(n) = self.evaluate(child, false, true, depth + 1)? {
                out.push(n)
            }
        }
        Ok(out)
    }
    fn evaluate(&mut self, i: usize, keep: bool, triples: bool, depth: u64) -> R<Option<Node>> {
        if depth > MAX_TREE_DEPTH {
            return Err(limit());
        }
        self.fuel.charge(24)?;
        let pos = &self.positions[i];
        let n = pos.node;
        let prev = pos.previous;
        let next = pos.next;
        let parent = pos.parent;
        let multiscript = |c: &Node| c.name == "mmultiscripts";
        let postscript = |c: &Node| c.name.starts_with("msu");
        if triples && element(n) {
            // The two empty priority-2 rules follow the joining rule in the stylesheet.
            if multiscript(n) && self.matches(next.and_then(|j| self.positions[j].next), postscript)
                || postscript(n)
                    && self.matches(prev.and_then(|j| self.positions[j].previous), multiscript)
            {
                return Ok(None);
            }
            if self.matches(prev, multiscript) && self.matches(next, postscript) {
                let mut args = self
                    .evaluate(i, true, false, depth + 1)?
                    .into_iter()
                    .collect::<Vec<_>>();
                let post = self.positions[next.unwrap()].node;
                if post.name == "msup" {
                    args.push(el("mrow", vec![]))
                }
                for child in &post.kids {
                    args.push(copy(child, self.fuel)?)
                }
                if post.name == "msub" {
                    args.push(el("mrow", vec![]))
                }
                args.push(el("mprescripts", vec![]));
                for child in self.positions[prev.unwrap()]
                    .node
                    .kids
                    .iter()
                    .skip_while(|c| c.name != "mprescripts")
                    .skip(1)
                {
                    args.push(copy(child, self.fuel)?)
                }
                return Ok(Some(el("mmultiscripts", args)));
            }
        }
        if element(n) && !keep {
            let followed_by_incomplete = self.matches(next, |c| {
                incomplete(c)
                    || c.name == "mrow"
                        && c.kids.iter().find(|k| element(k)).is_some_and(incomplete)
            });
            if followed_by_incomplete && !self.matches(parent, protected)
                || self.matches(prev, missing_pre_base)
            {
                return Ok(None);
            }
        }
        if incomplete(n) || missing_pre_base(n) {
            let base = if incomplete(n) {
                prev.or_else(|| {
                    parent
                        .filter(|&p| {
                            self.positions[p].node.name == "mrow"
                                && !self.matches(self.positions[p].parent, protected)
                        })
                        .and_then(|p| self.positions[p].previous)
                })
            } else {
                next
            };
            let mut args = match base {
                Some(j) => self
                    .evaluate(j, true, true, depth + 1)?
                    .into_iter()
                    .collect(),
                None => vec![el("mrow", vec![])],
            };
            args.extend(self.children(i, depth)?);
            return Ok(Some(el(&n.name, args)));
        }
        self.fuel.charge(
            n.name.len()
                + n.value.len()
                + n.attrs
                    .iter()
                    .map(|(k, v)| k.len() + v.len() + 16)
                    .sum::<usize>(),
        )?;
        Ok(Some(Node {
            id: n.id,
            name: n.name.clone(),
            attrs: n.attrs.clone(),
            value: n.value.clone(),
            kids: self.children(i, depth)?,
        }))
    }
}
pub(in crate::math) fn repair(n: &mut Node, fuel: &mut Fuel) -> R<()> {
    let mut ctx = Repair {
        positions: vec![],
        fuel,
    };
    let root = ctx.index(n, None)?;
    let repaired = ctx
        .evaluate(root, true, true, 1)?
        .ok_or_else(|| invalid("Missing repaired equation"))?;
    *n = repaired;
    Ok(())
}
pub(in crate::math) fn cleanup(n: &mut Node) -> R<()> {
    fn rows(n: &mut Node) {
        let single = n.name == "mrow" && n.kids.len() == 1;
        for mut c in std::mem::take(&mut n.kids) {
            rows(&mut c);
            if single && c.name == "mrow" {
                n.kids.append(&mut c.kids)
            } else {
                n.kids.push(c)
            }
        }
    }
    fn clean(n: &mut Node) {
        let only_row = n.name != "mrow" && elements(n) == 1;
        for mut c in std::mem::take(&mut n.kids) {
            if c.name == "mtext" && c.scalar() == "\u{ef0a}" {
                continue;
            }
            let dissolve = c.name == "mrow" && (only_row || elements(&c) == 1);
            if c.get("mathsize") == "100%" {
                c.attrs.remove("mathsize");
            }
            if c.get("columnalign") == "center" {
                c.attrs.remove("columnalign");
            }
            let variant = c.get("mathvariant");
            if (matches!(c.name.as_str(), "mtext" | "mo" | "mn") && variant == "normal")
                || (c.name == "mi"
                    && match c.scalar().chars().count() {
                        1 => variant == "italic",
                        2.. => variant == "normal",
                        _ => false,
                    })
            {
                c.attrs.remove("mathvariant");
            }
            let mut base_only = false;
            if matches!(c.name.as_str(), "munderover" | "msubsup") {
                let sub = c.name == "msubsup";
                let mut elems = c.kids.iter().filter(|k| element(k)).skip(1);
                let no_lower = elems.next().is_none_or(|k| k.kids.is_empty());
                let no_upper = elems.next().is_none_or(|k| k.kids.is_empty());
                if no_lower && no_upper {
                    c.kids.truncate(1);
                    base_only = true
                } else if no_lower {
                    c.name = if sub { "msup" } else { "mover" }.into();
                    if c.kids.len() > 1 {
                        c.kids.remove(1);
                    }
                } else if no_upper {
                    c.name = if sub { "msub" } else { "munder" }.into();
                    c.kids.truncate(2)
                }
            }
            clean(&mut c);
            if dissolve || base_only {
                n.kids.append(&mut c.kids)
            } else if c.name == "malignmark"
                && let Some(i) = n.kids.iter().rposition(element)
            {
                n.kids.insert(i, c)
            } else {
                n.kids.push(c)
            }
        }
    }
    rows(n);
    clean(n);
    Ok(())
}
