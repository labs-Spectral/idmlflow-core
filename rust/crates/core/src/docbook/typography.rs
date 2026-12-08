//! Each pass reads the preceding pass's text. Replacements never feed back into
//! the same pass, and the shared text allowance is settled once per node.
use super::unicode_props::{decimal, whitespace};
use crate::EngineError;
use std::{borrow::Cow, ops::Range};

const NARROW_SPACE: &str = "\u{202f}";

#[derive(Clone, Copy)]
enum Pass {
    Cleanup,
    Punctuation,
    Colon(bool),
    Thousands,
    OpenQuote,
    CloseQuote,
    Degree,
    Ellipsis,
}

impl Pass {
    /// Visit the disjoint source byte ranges to replace, in source order.
    fn edits(self, input: &str, mut replace: impl FnMut(Range<usize>, &'static str)) {
        match self {
            Self::Cleanup => {
                for (i, c) in input.char_indices() {
                    let text = match c {
                        '\u{ad}' => "",
                        '\u{a0}'
                        | '\u{1680}'
                        | '\u{180e}'
                        | '\u{2000}'..='\u{200b}'
                        | '\u{202f}'
                        | '\u{205f}'
                        | '\u{3000}' => " ",
                        _ => continue,
                    };
                    replace(i..i + c.len_utf8(), text);
                }
            }
            Self::Punctuation | Self::Colon(_) | Self::CloseQuote => {
                for (i, c) in input.char_indices() {
                    let separator = match (self, c) {
                        (Self::Punctuation, '!' | '?' | ';' | '€' | '$' | '%') => NARROW_SPACE,
                        (Self::Colon(false), ':') => "\u{a0}",
                        (Self::Colon(true), ':') | (Self::CloseQuote, '»') => NARROW_SPACE,
                        _ => continue,
                    };
                    let start = input[..i].trim_end_matches(whitespace).len();
                    if start < i || c == '»' {
                        replace(start..i, separator);
                    }
                }
            }
            Self::Thousands => {
                let mut chars = input.chars();
                while let Some(c) = chars.next() {
                    if !decimal(c) {
                        continue;
                    }
                    let gap = chars.as_str();
                    let digits = gap.trim_start_matches(whitespace);
                    if digits.len() == gap.len() {
                        continue;
                    }
                    let mut group = digits.chars();
                    if (0..3).all(|_| group.next().is_some_and(decimal)) {
                        replace(
                            input.len() - gap.len()..input.len() - digits.len(),
                            NARROW_SPACE,
                        );
                        chars = group;
                    }
                }
            }
            Self::OpenQuote => {
                for (i, quote) in input.match_indices('«') {
                    let start = i + quote.len();
                    let rest = input[start..].trim_start_matches(whitespace);
                    replace(start..input.len() - rest.len(), NARROW_SPACE);
                }
            }
            Self::Degree => {
                let mut chars = input.chars();
                while let Some(predecessor) = chars.next() {
                    if predecessor.is_ascii_digit() {
                        continue;
                    }
                    if let Some(gap) = chars.as_str().strip_prefix('°') {
                        let rest = gap.trim_start_matches(whitespace);
                        replace(
                            input.len() - gap.len()..input.len() - rest.len(),
                            NARROW_SPACE,
                        );
                        chars = rest.chars();
                    }
                }
            }
            Self::Ellipsis => {
                for (i, triple) in input.match_indices("...") {
                    replace(i..i + triple.len(), "…");
                }
            }
        }
    }

    fn apply(self, input: &str, limit: u64) -> Result<Option<String>, EngineError> {
        // Measure the complete pass before copying. A change near the end can
        // fund earlier growth within this pass, but never in a preceding pass.
        let mut size = input.len() as u128;
        let mut changed = false;
        self.edits(input, |range, text| {
            size = size - range.len() as u128 + text.len() as u128;
            changed |= &input[range] != text;
        });
        if size > u128::from(limit) || size > isize::MAX as u128 {
            return Err(EngineError::limit("DocBook typography text"));
        }
        if !changed {
            return Ok(None);
        }

        let mut output = String::with_capacity(size as usize);
        let mut copied = 0;
        self.edits(input, |range, text| {
            output.push_str(&input[copied..range.start]);
            output.push_str(text);
            copied = range.end;
        });
        output.push_str(&input[copied..]);
        Ok(Some(output))
    }
}

pub(super) fn rewrite(input: &str, thin: bool, remaining: &mut u64) -> Result<String, EngineError> {
    let original = input.len() as u64;
    let limit = original.saturating_add(*remaining);
    let mut text = Cow::Borrowed(input);
    for pass in [
        Pass::Cleanup,
        Pass::Punctuation,
        Pass::Colon(thin),
        Pass::Thousands,
        Pass::OpenQuote,
        Pass::CloseQuote,
        Pass::Degree,
        Pass::Ellipsis,
    ] {
        if let Some(next) = pass.apply(&text, limit)? {
            text = Cow::Owned(next);
        }
    }
    *remaining = limit - text.len() as u64;
    Ok(text.into_owned())
}

#[cfg(test)]
mod tests;
