//! Select direct-child break ordinals on the derived DocBook tree.
use super::{serialize::Node, unicode_props};
use std::str::Chars;

fn bare_break(node: &Node) -> bool {
    node.is("br") && node.children.is_empty() && node.attrs().is_empty()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token {
    Scalar(char),
    Break,
    Barrier,
}

impl Token {
    fn word(self) -> bool {
        matches!(self, Self::Scalar(c) if unicode_props::word(c))
    }
}

// The current text is borrowed. A checkpoint copies only a sibling index and
// an iterator, even if a host traverses many adjacent Text and CDATA nodes.
#[derive(Clone)]
struct Cursor<'a> {
    children: &'a [Node],
    next_child: usize,
    text: Chars<'a>,
}

impl Iterator for Cursor<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        loop {
            if let Some(c) = self.text.next() {
                return Some(Token::Scalar(c));
            }
            let child = self.children.get(self.next_child)?;
            self.next_child += 1;
            if let Some(value) = child.value() {
                self.text = value.chars();
            } else if bare_break(child) {
                return Some(Token::Break);
            } else {
                return Some(Token::Barrier);
            }
        }
    }
}

impl Cursor<'_> {
    fn consume(&mut self, token: Token) -> bool {
        let mut after = self.clone();
        if after.next() != Some(token) {
            return false;
        }
        *self = after;
        true
    }

    fn take_scalar(&mut self, accepts: fn(char) -> bool) -> Option<char> {
        let mut after = self.clone();
        if let Some(Token::Scalar(c)) = after.next()
            && accepts(c)
        {
            *self = after;
            Some(c)
        } else {
            None
        }
    }

    // The caller has consumed the initial 'h'. A failed probe leaves the
    // search cursor there so later schemes inside malformed input are found.
    fn scheme(mut self) -> Option<Self> {
        if !"ttp".chars().all(|c| self.next() == Some(Token::Scalar(c))) {
            return None;
        }
        self.consume(Token::Scalar('s'));
        "://"
            .chars()
            .all(|c| self.next() == Some(Token::Scalar(c)))
            .then_some(self)
    }

    fn url_end(mut self) -> Option<Self> {
        let mut suffix = None;
        let mut has_host = false;
        while let Some(c) = self.take_scalar(host_char) {
            if c == '.'
                && has_host
                && matches!(self.clone().next(), Some(Token::Scalar(s)) if suffix_char(s))
            {
                suffix = Some(self.clone());
            }
            has_host = true;
            self.consume(Token::Break);
        }

        let mut end = suffix?;
        let mut last = end.take_scalar(suffix_char)?;
        for _ in 1..6 {
            let Some(c) = end.take_scalar(suffix_char) else {
                break;
            };
            last = c;
        }
        let mut previous_word = unicode_props::word(last);
        while end
            .clone()
            .next()
            .is_some_and(|next| next.word() != previous_word)
        {
            while end.take_scalar(tail_char).is_some() {}
            if !end.consume(Token::Break) {
                break;
            }
            previous_word = false;
        }
        Some(end)
    }
}

fn base_char(c: char) -> bool {
    matches!(c, 'A'..='z' | 'À'..='ÿ' | '0'..='9')
}

fn host_char(c: char) -> bool {
    base_char(c) || matches!(c, '.' | '-' | ':' | '@' | '%' | '+' | '~' | '#' | '=')
}

fn suffix_char(c: char) -> bool {
    base_char(c) || matches!(c, '(' | ')')
}

fn tail_char(c: char) -> bool {
    host_char(c) || matches!(c, '(' | ')' | '/' | '?' | '&' | ';')
}

pub(super) fn removable_breaks(children: &[Node]) -> Vec<usize> {
    let mut removed = Vec::new();
    if !children.iter().any(bare_break) {
        return removed;
    }
    let mut cursor = Cursor {
        children,
        next_child: 0,
        text: "".chars(),
    };
    while cursor.any(|token| token == Token::Scalar('h')) {
        let Some(host) = cursor.clone().scheme() else {
            continue;
        };
        let start = host.next_child;
        if let Some(end) = host.url_end() {
            // Only text can be partly consumed. Each break between these
            // sibling offsets belongs entirely to this accepted span.
            for (i, node) in children[start..end.next_child].iter().enumerate() {
                if bare_break(node) {
                    removed.push(start + i);
                }
            }
            cursor = end;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_removed(input: &str, expected: &[usize]) {
        let mut children = Vec::new();
        for (i, text) in input.split('|').enumerate() {
            if i > 0 {
                children.push(Node::element("br"));
            }
            children.push(Node::text(text.into()));
        }
        assert_eq!(removable_breaks(&children), expected, "{input:?}");
    }

    #[test]
    fn finds_contiguous_schemes_and_host_breaks_in_source_order() {
        assert_removed("多😀 prefixhttps://ab|cd|.ef/path", &[1, 3]);
        assert_removed("xhttp://a|.b", &[1]);
        assert_removed("http://ac.|://http://y|.z", &[3]);
        assert_removed("ht|tp://a.b HTTP://x|.b http://|x.b http://x.|ab", &[]);
        assert_removed(
            "|http://x.b||z http://ab|cd|ef.org/path|other||end|",
            &[3, 7, 9, 11, 13],
        );
    }

    #[test]
    fn chooses_the_rightmost_viable_dot_and_caps_the_greedy_suffix() {
        assert_removed(
            "http://x.b.abcdefg/p|z http://x.b..c|/z http://a.b|c.d|/e",
            &[3, 5, 7],
        );
        assert_removed("http://x.(|/end http://x.é|/end http://x.×|/end", &[3]);
    }

    #[test]
    fn requires_a_word_transition_for_each_tail_stretch() {
        assert_removed("http://x.b|/next| http://x.b|alpha|", &[1, 5, 7]);
        assert_removed("http://x.b/path|z http://x.b'|z http://x.b\u{200d}|z", &[1]);
    }

    #[test]
    fn literal_private_scalars_and_markup_keep_breaks_outside_the_match() {
        assert_removed("http://ab\u{e000}cd.org|/x http://ab|\u{10fffd}cd.org", &[]);
        let mut children = vec![
            Node::text("http://a".into()),
            Node::element("br"),
            Node::element("phrase"),
            Node::text(".b".into()),
            Node::text("http://ex".into()),
            Node::leaf(crate::XmlNodeKind::Cdata { value: "am".into() }),
            Node::element("br"),
            Node::text("ple.org".into()),
        ];
        assert_eq!(removable_breaks(&children), &[6]);
        children[6].set("role", "ink".into());
        assert!(removable_breaks(&children).is_empty());
    }
}
