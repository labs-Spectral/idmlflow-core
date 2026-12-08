//! Use the same Unicode data as the locked matcher for DocBook text decisions.
use regex_syntax::hir::{Class, ClassUnicode, HirKind};
use std::sync::LazyLock;

pub(super) use regex_syntax::is_word_character as word;

fn class(pattern: &str) -> ClassUnicode {
    match regex_syntax::parse(pattern)
        .expect("built-in Unicode property")
        .into_kind()
    {
        HirKind::Class(Class::Unicode(ranges)) => ranges,
        _ => unreachable!("single Unicode property must resolve to a scalar class"),
    }
}

fn contains(class: &ClassUnicode, c: char) -> bool {
    let ranges = class.ranges();
    let index = ranges.partition_point(|range| range.end() < c);
    ranges.get(index).is_some_and(|range| range.start() <= c)
}

pub(super) fn whitespace(c: char) -> bool {
    static SPACE: LazyLock<ClassUnicode> = LazyLock::new(|| class(r"\s"));
    contains(&SPACE, c)
}

pub(super) fn decimal(c: char) -> bool {
    static DECIMAL: LazyLock<ClassUnicode> = LazyLock::new(|| class(r"\d"));
    contains(&DECIMAL, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_boundaries_include_marks_connectors_and_join_controls() {
        for c in ['α', '\u{301}', '‿', '\u{200c}', '\u{200d}', '٢'] {
            assert!(word(c), "{c:?}");
        }
        for c in ['×', '²', '\u{e000}'] {
            assert!(!word(c), "{c:?}");
        }
    }

    #[test]
    fn decimal_class_includes_mixed_scripts_and_unicode_16_digits() {
        for c in ['4', '٤', '４', '\u{11bf3}'] {
            assert!(decimal(c), "{c:?}");
        }
        for c in ['²', 'Ⅲ', '\u{11bfa}'] {
            assert!(!decimal(c), "{c:?}");
        }
    }

    #[test]
    fn whitespace_distinguishes_controls_and_format_characters() {
        for c in ['\t', '\u{85}', '\u{200a}', '\u{2028}', '\u{202f}'] {
            assert!(whitespace(c), "{c:?}");
        }
        for c in ['\u{180e}', '\u{200b}', '\u{feff}'] {
            assert!(!whitespace(c), "{c:?}");
        }
    }
}
