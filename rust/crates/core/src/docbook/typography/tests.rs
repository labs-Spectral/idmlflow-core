use super::{Pass, rewrite};

fn check(pass: Pass, input: &str, expected: &str) {
    let output = pass.apply(input, 1024).unwrap();
    assert_eq!(output.as_deref().unwrap_or(input), expected, "{input:?}");
}

#[test]
fn cleanup_maps_only_the_selected_scalars() {
    for code in [
        0x00a0, 0x1680, 0x180e, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2007,
        0x2008, 0x2009, 0x200a, 0x200b, 0x202f, 0x205f, 0x3000,
    ] {
        let scalar = char::from_u32(code).unwrap();
        check(Pass::Cleanup, &format!("a{scalar}b"), "a b");
    }
    check(Pass::Cleanup, "\u{ad}x\u{ad}\u{ad}", "x");
    for code in [
        0x00ac, 0x00ae, 0x009f, 0x00a1, 0x167f, 0x1681, 0x180d, 0x180f, 0x1fff, 0x200c, 0x202e,
        0x2030, 0x205e, 0x2060, 0x2fff, 0x3001, 0xfeff, 0x2028, 0x0009,
    ] {
        let scalar = char::from_u32(code).unwrap();
        let text = format!("a{scalar}b");
        check(Pass::Cleanup, &text, &text);
    }
    check(Pass::Cleanup, r"a\s+   b", r"a\s+   b");
}

#[test]
fn punctuation_requires_whitespace_and_colon_has_its_own_policy() {
    check(
        Pass::Punctuation,
        "a !a\u{85}?a\u{2028};a\t€a  $a\n%a :a!a\u{feff}?",
        "a\u{202f}!a\u{202f}?a\u{202f};a\u{202f}€a\u{202f}$a\u{202f}%a :a!a\u{feff}?",
    );
    check(Pass::Colon(false), "a\t :b:c !", "a\u{a0}:b:c !");
    check(Pass::Colon(true), "a\t :b:c !", "a\u{202f}:b:c !");
}

#[test]
fn numeric_matches_consume_three_trailing_decimal_digits_and_resume() {
    for (input, expected) in [
        ("1 234 567", "1\u{202f}234 567"),
        ("1 2345 678", "1\u{202f}2345\u{202f}678"),
        ("x\u{11bf3}\t\u{2028}١２३z", "x\u{11bf3}\u{202f}١２३z"),
        ("² 123|Ⅲ 456|1 2²4|1 23", "² 123|Ⅲ 456|1 2²4|1 23"),
    ] {
        check(Pass::Thousands, input, expected);
    }
}

#[test]
fn quote_passes_cover_empty_interiors_and_neighboring_quotes() {
    check(
        Pass::OpenQuote,
        "«» «\n «x",
        "«\u{202f}» «\u{202f}«\u{202f}x",
    );
    check(Pass::CloseQuote, "»\t »»", "\u{202f}»\u{202f}»\u{202f}»");
    check(Pass::CloseQuote, "«\u{202f}»", "«\u{202f}»");
}

#[test]
fn degree_matches_consume_the_predecessor_and_trailing_whitespace() {
    for (input, expected) in [
        ("°x1°  z", "°x1°  z"),
        ("٣°x²°", "٣°\u{202f}x²°\u{202f}"),
        ("x° °y", "x°\u{202f}°y"),
        ("x°°°y", "x°\u{202f}°°\u{202f}y"),
        ("\n°\r", "\n°\u{202f}"),
    ] {
        check(Pass::Degree, input, expected);
    }
}

#[test]
fn ellipses_preserve_each_short_remainder() {
    for (input, expected) in [
        ("..", ".."),
        ("...", "…"),
        ("....", "…."),
        (".....", "….."),
        ("......", "……"),
        (".......", "……."),
    ] {
        check(Pass::Ellipsis, input, expected);
    }
}

#[test]
fn each_pass_observes_its_complete_utf8_output_size() {
    let input = "x !      ?";
    // The first separator grows while the second shrinks in this same pass.
    let expected = "x\u{202f}!\u{202f}?";
    assert_eq!(
        Pass::Punctuation.apply(input, 9).unwrap().as_deref(),
        Some(expected)
    );
    let error = Pass::Punctuation.apply(input, 8).unwrap_err();
    assert_eq!(error.code(), "limit_exceeded");
    assert_eq!(
        error.diagnostic().unwrap().message,
        "DocBook typography text"
    );
}

#[test]
fn intermediate_growth_refuses_before_later_shrinkage() {
    for (input, exact, expected) in [
        ("x !      :", 2, "x\u{202f}!\u{a0}:"),
        ("x !      »", 2, "x\u{202f}!\u{202f}»"),
        ("x :      »", 1, "x\u{a0}:\u{202f}»"),
        ("1 234      »", 2, "1\u{202f}234\u{202f}»"),
        ("«x      »", 3, "«\u{202f}x\u{202f}»"),
    ] {
        let mut remaining = exact - 1;
        let error = rewrite(input, false, &mut remaining).unwrap_err();
        assert_eq!(error.diagnostic().unwrap().phase, "open");
        assert_eq!(
            error.diagnostic().unwrap().message,
            "DocBook typography text"
        );
        assert_eq!(remaining, exact - 1);
        remaining = exact;
        assert_eq!(rewrite(input, false, &mut remaining).unwrap(), expected);
        assert_eq!(
            remaining,
            exact + input.len() as u64 - expected.len() as u64
        );
    }
}

#[test]
fn earlier_text_nodes_fund_later_growth_only_after_success() {
    let mut remaining = 0;
    assert!(rewrite("«»", false, &mut remaining).is_err());
    assert_eq!(remaining, 0);
    assert_eq!(
        rewrite("x\u{ad}\u{ad}", false, &mut remaining).unwrap(),
        "x"
    );
    assert_eq!(remaining, 4);
    assert_eq!(rewrite("«»", false, &mut remaining).unwrap(), "«\u{202f}»");
    assert_eq!(remaining, 1);
    assert!(rewrite("!", false, &mut remaining).is_ok());
    assert_eq!(remaining, 1);
}

#[test]
fn successful_nodes_settle_against_the_available_ceiling() {
    let max = u64::MAX;
    for (input, allowance, expected_text, expected_remaining) in [
        ("x", max - 2, "x", max - 2),
        ("x !", max - 4, "x\u{202f}!", max - 6),
        ("x\u{ad}", max - 4, "x", max - 2),
        ("x", max - 1, "x", max - 1),
        ("x", max, "x", max - 1),
        ("x !", max, "x\u{202f}!", max - 5),
        ("x\u{ad}", max, "x", max - 1),
    ] {
        let mut remaining = allowance;
        assert_eq!(
            rewrite(input, false, &mut remaining).unwrap(),
            expected_text
        );
        assert_eq!(remaining, expected_remaining, "{input:?} at {allowance}");
    }
}
