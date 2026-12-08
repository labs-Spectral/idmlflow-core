use super::*;

pub(super) fn select(
    run: &mut EditorialRun,
    events: &mut Vec<EditorialEvent>,
    budget: &mut u64,
) -> Result<()> {
    if !run.text.contains('\u{feff}') {
        return Ok(());
    }
    reserve_source(budget, &run.source.part, run.source.native_id.as_deref())?;
    let start = run.range.map_or(0, |r| idx(r.start));
    run.removed_feff = run
        .text
        .chars()
        .enumerate()
        .filter(|(_, c)| *c == '\u{feff}')
        .map(|(i, _)| safe(start + i))
        .collect();
    run.text.retain(|c| c != '\u{feff}');
    let mut change = event(
        "removed-feff",
        run.source.clone(),
        Some(run.placement),
        run.removed_feff.len(),
        0,
    );
    change.offsets = run.removed_feff.clone();
    events.push(change);
    Ok(())
}
pub(super) fn mapped(
    run: &EditorialRun,
    profile: &MappingProfile,
    technical: bool,
    events: &mut Vec<EditorialEvent>,
    budget: &mut u64,
) -> Result<String> {
    crate::xml::charge(budget, run.text.len() as u64, "Mapped text construction")?;
    if technical {
        return Ok(run.text.clone());
    }
    let spaces_count = if profile.idml_space_policy == IdmlSpacePolicy::IndesignThinToNnbspV1 {
        run.text.matches('\u{2009}').count()
    } else {
        0
    };
    let soft_count = if profile.soft_hyphen_policy == SoftHyphenPolicy::Remove {
        run.text.matches('\u{ad}').count()
    } else {
        0
    };
    if spaces_count == 0 && soft_count == 0 {
        return Ok(run.text.clone());
    }
    for count in [spaces_count, soft_count].into_iter().filter(|n| *n > 0) {
        let bytes = (count as u64)
            .saturating_mul(8)
            .saturating_add(256)
            .saturating_add(run.source.part.len() as u64)
            .saturating_add(run.source.native_id.as_ref().map_or(0, String::len) as u64);
        crate::xml::charge(
            budget,
            bytes,
            "Mapped normalization provenance construction",
        )?;
    }
    let mut text = String::with_capacity(run.text.len());
    let mut spaces = Vec::with_capacity(spaces_count);
    let mut soft = Vec::with_capacity(soft_count);
    let mut offset = run.range.map_or(0, |r| idx(r.start));
    let mut removed = run.removed_feff.iter().peekable();
    for ch in run.text.chars() {
        while removed.next_if(|n| idx(**n) == offset).is_some() {
            offset += 1;
        }
        match ch {
            '\u{2009}' if profile.idml_space_policy == IdmlSpacePolicy::IndesignThinToNnbspV1 => {
                text.push('\u{202f}');
                spaces.push(safe(offset));
            }
            '\u{ad}' if profile.soft_hyphen_policy == SoftHyphenPolicy::Remove => {
                soft.push(safe(offset))
            }
            _ => text.push(ch),
        }
        offset += 1;
    }
    for (reason, offsets) in [
        ("indesign-thin-to-nnbsp-v1", spaces),
        ("removed-soft-hyphen", soft),
    ] {
        if !offsets.is_empty() {
            let mut e = event(
                reason,
                run.source.clone(),
                Some(run.placement),
                offsets.len(),
                0,
            );
            e.offsets = offsets;
            events.push(e);
        }
    }
    Ok(text)
}
