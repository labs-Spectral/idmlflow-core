//! Adapted from transpect/mathtype-extension at ba260db714e8172458cd9e8e1c4bbc202014b47f.
//! In ruby/mathtype-0.0.7.5/lib, records3/tmpl.rb has SHA-256
//! 3d2202ae7f5fd7be72ba075ce1460247be997661e14c2a9bec5b2ab677721e13 and records5/tmpl.rb
//! has SHA-256 48d0fd58f693f2f5354d4d7c8eb67f416eb4cb0a0ef9c3e6bc06483fc9983c87.
//! See the accompanying LICENSE-mathtype.
const SELECTORS_3: &[&str] = &[
    "tmANGLE",
    "tmPAREN",
    "tmBRACE",
    "tmBRACK",
    "tmBAR",
    "tmDBAR",
    "tmFLOOR",
    "tmCEILING",
    "tmINTERVAL",
    "tmINTERVAL",
    "tmINTERVAL",
    "tmINTERVAL",
    "tmINTERVAL",
    "tmROOT",
    "tmFRACT",
    "tmSCRIPT",
    "tmUBAR",
    "tmOBAR",
    "tmARROW",
    "tmARROW",
    "tmARROW",
    "tmINTEG",
    "tmINTEG",
    "tmINTEG",
    "tmINTEG",
    "tmINTEG",
    "tmINTEG",
    "tmHBRACE",
    "tmHBRACE",
    "tmSUM",
    "tmSUM",
    "tmPROD",
    "tmPROD",
    "tmCOPROD",
    "tmCOPROD",
    "tmUNION",
    "tmUNION",
    "tmINTER",
    "tmINTER",
    "tmLIM",
    "tmLDIV",
    "tmFRACT",
    "tmINTOP",
    "tmSUMOP",
    "tmSCRIPT",
    "tmDIRAC",
    "tmVEC",
    "tmVEC",
    "tmBOX",
];
const SELECTORS_5: &[&str] = &[
    "tmANGLE",
    "tmPAREN",
    "tmBRACE",
    "tmBRACK",
    "tmBAR",
    "tmDBAR",
    "tmFLOOR",
    "tmCEILING",
    "tmOBRACK",
    "tmINTERVAL",
    "tmROOT",
    "tmFRACT",
    "tmUBAR",
    "tmOBAR",
    "tmARROW",
    "tmINTEG",
    "tmSUM",
    "tmPROD",
    "tmCOPROD",
    "tmUNION",
    "tmINTER",
    "tmINTOP",
    "tmSUMOP",
    "tmLIM",
    "tmHBRACE",
    "tmHBRACK",
    "tmLDIV",
    "tmSUB",
    "tmSUP",
    "tmSUBSUP",
    "tmDIRAC",
    "tmVEC",
    "tmTILDE",
    "tmHAT",
    "tmARC",
    "tmJSTATUS",
    "tmSTRIKE",
    "tmBOX",
];
pub(super) fn selector(version: u8, id: u8, variation: u16) -> Option<&'static str> {
    if version == 3 && matches!(id, 15 | 44) {
        return ["tmSUP", "tmSUB", "tmSUBSUP"]
            .get(usize::from(variation))
            .copied();
    }
    let names = if version == 3 {
        SELECTORS_3
    } else {
        SELECTORS_5
    };
    names.get(usize::from(id)).copied()
}

pub(super) fn variations3(id: u8, variant: u16) -> &'static [&'static str] {
    match (id, variant) {
        (0..=12, 0) => &["tvFENCE_L", "tvFENCE_R"],
        (0..=5, 1) => &["tvFENCE_L"],
        (0..=5, 2) => &["tvFENCE_R"],
        (13, 0) => &["tvROOT_SQ"],
        (13, 1) => &["tvROOT_NTH"],
        (14, 0) => &["tvFR_FULL"],
        (14, 1) => &["tvFR_SMALL"],
        (16, 0) | (17, 0) => &["tvBAR_SINGLE"],
        (16, 1) | (17, 1) => &["tvBAR_DOUBLE"],
        (18, 0) => &["tvAR_SINGLE", "tvAR_LEFT", "tvAR_TOP"],
        (18, 1) => &["tvAR_SINGLE", "tvAR_LEFT", "tvAR_BOTTOM"],
        (19, 0) | (19, 1) => &["tvAR_SINGLE", "tvAR_RIGHT", "tvAR_TOP"],
        (20, 0) | (20, 1) => &["tvAR_SINGLE", "tvAR_RIGHT", "tvAR_LEFT", "tvAR_TOP"],
        (21, 0) | (21, 3) => &["tvINT_1"],
        (21, 1) | (21, 4) => &["tvINT_1", "tvBO_LOWER"],
        (21, 2) => &["tvINT_1", "tvBO_LOWER", "tvBO_UPPER"],
        (22, 0) | (22, 3) => &["tvINT_2"],
        (22, 1) | (22, 4) => &["tvINT_2", "tvBO_LOWER"],
        (22, 2) => &["tvINT_2", "tvBO_LOWER", "tvBO_UPPER"],
        (23, 0) | (23, 3) => &["tvINT_3"],
        (23, 1) | (23, 4) => &["tvINT_3", "tvBO_LOWER"],
        (23, 2) => &["tvINT_3", "tvBO_LOWER", "tvBO_UPPER"],
        (24, 0) => &["tvINT_1", "tvBO_SUM", "tvBO_LOWER", "tvBO_UPPER"],
        (24, 1) | (24, 2) => &["tvINT_1", "tvBO_SUM", "tvBO_LOWER"],
        (25, 0) | (25, 1) => &["tvINT_2", "tvBO_SUM", "tvBO_LOWER"],
        (26, 0) | (26, 1) => &["tvINT_3", "tvBO_SUM", "tvBO_LOWER"],
        (27, 0) => &["tvHB_TOP"],
        (28, 0) => &["tvHB_BOT"],
        (29, 0) | (31, 0) | (33, 0) | (35, 0) | (37, 0) => &["tvBO_LOWER", "tvBO_SUM"],
        (29, 1) | (31, 1) | (33, 1) | (35, 1) | (37, 1) => {
            &["tvBO_LOWER", "tvBO_UPPER", "tvBO_SUM"]
        }
        (29, 2) | (31, 2) | (33, 2) | (35, 2) | (37, 2) => &["tvBO_SUM"],
        (30, 0) | (32, 0) | (34, 0) | (36, 0) | (38, 0) | (39, 1) | (42, 0) => &["tvBO_LOWER"],
        (30, 1) | (32, 1) | (34, 1) | (36, 1) | (38, 1) | (39, 2) | (42, 2) => {
            &["tvBO_LOWER", "tvBO_UPPER"]
        }
        (39, 0) | (42, 1) => &["tvBO_UPPER"],
        (40, 0) => &["tvLD_UPPER"],
        (41, 0) => &["tvFR_SLASH"],
        (41, 1) => &["tvFR_SLASH", "tvFR_BASE"],
        (41, 2) => &["tvFR_SLASH", "tvFR_SMALL"],
        (43, 0) => &["tvBO_SUM", "tvBO_LOWER"],
        (43, 1) => &["tvBO_SUM", "tvBO_UPPER"],
        (43, 2) => &["tvBO_SUM", "tvBO_LOWER", "tvBO_UPPER"],
        (44, 0) | (44, 1) | (44, 2) | (44, 3) => &["tvSU_PRECEDES"],
        (45, 0) => &["tvDI_LEFT", "tvDI_RIGHT"],
        (45, 1) => &["tvDI_LEFT"],
        (45, 2) => &["tvDI_RIGHT"],
        (46, 0) => &["tvVE_UNDER", "tvVE_LEFT"],
        (46, 1) => &["tvVE_UNDER", "tvVE_RIGHT"],
        (46, 2) => &["tvVE_UNDER", "tvVE_LEFT", "tvVE_RIGHT"],
        (47, 0) => &["tvVE_LEFT"],
        (47, 1) => &["tvVE_RIGHT"],
        (47, 2) => &["tvVE_LEFT", "tvVE_RIGHT"],
        _ => &[],
    }
}
// Keep declaration order. For a conditional rule the first matching alternative wins.
type Rule = (i16, &'static str, &'static [(i16, &'static str)]);
fn rules(id: u8) -> &'static [Rule] {
    match id {
        0..=8 => &[(1, "tvFENCE_L", &[]), (2, "tvFENCE_R", &[])],
        9 => &[
            (2, "", &[(32, "tvINTV_LBLB"), (16, "tvINTV_LBRP")]),
            (3, "", &[(48, "tvINTV_RBRB"), (32, "tvINTV_RBLB")]),
            (0, "", &[(48, "tvINTV_LPRB")]),
        ],
        10 => &[(0, "tvROOT_SQ", &[]), (1, "tvROOT_NTH", &[])],
        11 => &[
            (1, "tvFR_SMALL", &[]),
            (2, "tvFR_SLASH", &[]),
            (4, "tvFR_BASE", &[]),
        ],
        12 | 13 => &[(1, "tvBAR_DOUBLE", &[])],
        14 => &[
            (0, "tvAR_SINGLE", &[]),
            (1, "tvAR_DOUBLE", &[]),
            (
                16,
                "",
                &[(1, "tvAR_LOS"), (2, "tvAR_LOS"), (16, "tvAR_LEFT")],
            ),
            (
                32,
                "",
                &[(1, "tvAR_SOL"), (2, "tvAR_SOL"), (16, "tvAR_RIGHT")],
            ),
            (2, "tvAR_HARPOON", &[]),
            (4, "", &[(8, "tvAR_TOPBOTTOM"), (4, "tvAR_TOP")]),
            (8, "", &[(4, "tvAR_TOPBOTTOM"), (8, "tvAR_BOTTOM")]),
        ],
        15 => &[
            (1, "tvINT_1", &[]),
            (2, "tvINT_2", &[]),
            (3, "tvINT_3", &[]),
            (4, "tvINT_LOOP", &[]),
            (8, "tvINT_CW_LOOP", &[]),
            (12, "tvINT_CCW_LOOP", &[]),
            (256, "tvINT_EXPAND", &[]),
            (16, "tvBO_LOWER", &[]),
            (32, "tvBO_UPPER", &[]),
            (64, "tvBO_SUM", &[]),
            (-64, "tvBO_INT", &[]),
        ],
        16..=22 => &[
            (16, "tvBO_LOWER", &[]),
            (32, "tvBO_UPPER", &[]),
            (64, "tvBO_SUM", &[]),
            (-64, "tvBO_INT", &[]),
        ],
        23 => &[
            (16, "tvBO_LOWER", &[]),
            (32, "tvBO_UPPER", &[]),
            (64, "tvBO_SUM", &[]),
            (-64, "tvBO_INT", &[]),
            (0, "tvSUBAR", &[]),
            (1, "tvDUBAR", &[]),
        ],
        24 | 25 => &[(1, "tvHB_TOP", &[])],
        26 => &[(1, "tvLD_UPPER", &[])],
        27..=29 => &[(1, "tvSU_PRECEDES", &[])],
        30 => &[(1, "tvDI_LEFT", &[]), (2, "tvDI_RIGHT", &[])],
        31 => &[
            (1, "tvVE_LEFT", &[]),
            (2, "tvVE_RIGHT", &[]),
            (4, "tvVE_UNDER", &[]),
            (8, "tvVE_HARPOON", &[]),
        ],
        36 => &[
            (1, "tvST_HORIZ", &[]),
            (2, "tvST_UP", &[]),
            (4, "tvST_DOWN", &[]),
        ],
        37 => &[
            (1, "tvBX_ROUND", &[]),
            (2, "tvBX_LEFT", &[]),
            (4, "tvBX_RIGHT", &[]),
            (8, "tvBX_TOP", &[]),
            (16, "tvBX_BOTTOM", &[]),
        ],
        _ => &[],
    }
}
pub(super) fn variations5(id: u8, variant: u16) -> Vec<&'static str> {
    let matches = |flag: i16| {
        let mask = flag.unsigned_abs();
        let present = if id == 9 {
            let digit = if mask < 16 { 0x0f } else { 0xf0 };
            variant & digit == mask & digit
        } else if mask == 0 {
            variant & 0x0f == 0
        } else {
            variant & mask == mask
        };
        present == (flag >= 0)
    };
    let mut values = Vec::new();
    for &(flag, label, alternatives) in rules(id) {
        if matches(flag) {
            let value = alternatives
                .iter()
                .find(|(f, _)| matches(*f))
                .map_or(label, |(_, name)| *name);
            if !values.contains(&value) {
                values.push(value);
            }
        }
    }
    values
}
