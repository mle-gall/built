// SPDX-License-Identifier: GPL-3.0-or-later
//! References into a Repeat's copies (docs/audit/modelling.md M16).
//!
//! Copy `k` of Repeat `R` is the placement `built:repeat:v1:R:k` under the
//! Repeat's assembly; a member inside a copy of a group is its source
//! member's uid derived again from the copy's (`freeze_children`). An
//! address names the copy by its Repeat and ordinal, and the member by its
//! path in the source (`part`, empty when the source is the member). The
//! ordinal of a copy stays while the Repeat's count or spacing changes, so
//! what is bound to a surviving copy stays bound; a copy the Repeat no
//! longer has is reported (`copy_gone`), never replaced by another.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Address {
    pub repeat: String,
    pub copy: u64,
    pub part: Vec<String>,
}

pub(crate) fn copy_uid(repeat: &str, k: u64) -> String {
    eid::derived_uid(&format!("built:repeat:v1:{repeat}:{k}"))
}

/// The placement inside `copy` that is `part` of the source.
pub(crate) fn part_uid(copy: &str, part: &[String]) -> String {
    part.iter().fold(copy.to_owned(), |parent, uid| {
        eid::derived_uid(&format!("built:repeat:v1:{parent}:{uid}"))
    })
}

/// The source's member an address names (in the source, not the copy).
pub(crate) fn source_member(t: &LiveTable, repeat: &str, part: &[String]) -> Option<String> {
    part.last()
        .cloned()
        .or_else(|| t.rows.get(repeat)?.source.clone())
}

/// The copy's member: its placement uid, or the state to report.
pub(crate) fn member(t: &LiveTable, repeat: &str, k: u64, part: &[String]) -> Result<String, &'static str> {
    t.rows
        .get(repeat)
        .filter(|r| r.kind == "repeat")
        .ok_or("ref_lost")?;
    let uid = part_uid(&copy_uid(repeat, k), part);
    if t.groups.contains_key(&uid) {
        Ok(uid)
    } else {
        Err("copy_gone")
    }
}

/// The world transform that carries the source's member onto the copy's.
pub(crate) fn carry(t: &LiveTable, repeat: &str, k: u64, part: &[String]) -> Result<DMat4, &'static str> {
    let copy = member(t, repeat, k, part)?;
    let source = source_member(t, repeat, part)
        .and_then(|s| t.groups.get(&s).copied())
        .ok_or("ref_lost")?;
    Ok(reference::frame(t.groups[&copy]) * reference::frame(source).inverse())
}

pub(in crate::live) fn ordinal(t: &LiveTable, repeat: &Row, copy: &str) -> Option<u64> {
    if let Some(layout) = t.stock.get(&repeat.uid).and_then(|s| s.layout.as_ref()) {
        if let Some((i, _, _)) = layout
            .poses
            .iter()
            .find(|(i, _, _)| copy_uid(&repeat.uid, *i as u64) == copy)
        {
            return Some(*i as u64);
        }
    }
    (0..=20_000u64).find(|i| copy_uid(&repeat.uid, *i) == copy)
}

/// Where the placement `uid` sits in a Repeat's copy: the innermost copy
/// holding it. None for anything else (the source itself, a placement
/// outside every copy, a nested Repeat's own first member).
pub(crate) fn address(t: &LiveTable, uid: &str) -> Option<Address> {
    address_in(&doc::lock(), t, uid)
}

/// As `address`, with the document already locked.
pub(crate) fn address_in(d: &doc::Doc, t: &LiveTable, uid: &str) -> Option<Address> {
    let mut key = *t.groups.get(uid)?;
    let mut current = uid.to_owned();
    let mut below = Vec::new();
    for _ in 0..256 {
        let parent = *d.node(key)?.owners.first()?;
        let Data::Placement(pp) = &d.node(parent)?.data else {
            return None;
        };
        let parent_uid = pp.uid.clone()?;
        let repeat = t
            .owners
            .get(&parent_uid)
            .and_then(|id| t.rows.get(id))
            .filter(|r| r.kind == "repeat" && t.groups.get(&r.owner) == Some(&parent));
        if let Some(r) = repeat {
            let k = ordinal(t, r, &current)?;
            below.reverse();
            let mut source = *t.groups.get(r.source.as_ref()?)?;
            let mut copied = current;
            let mut part = Vec::with_capacity(below.len());
            for derived in below {
                let (child, uid) = d.node(source)?.children.iter().find_map(|&c| {
                    let Data::Placement(cp) = &d.node(c)?.data else { return None };
                    let uid = cp.uid.as_ref()?;
                    (part_uid(&copied, std::slice::from_ref(uid)) == derived).then(|| (c, uid.clone()))
                })?;
                part.push(uid);
                copied = derived;
                source = child;
            }
            return Some(Address {
                repeat: r.uid.clone(),
                copy: k,
                part,
            });
        }
        below.push(current);
        current = parent_uid;
        key = parent;
    }
    None
}

/// The Repeat assembly of the outermost Repeat whose copies hold `key`:
/// what is placed for a member inside a copy goes beside it, never into
/// the copy (copies are laid out again whenever the Repeat runs).
pub(crate) fn outermost_assembly(t: &LiveTable, key: u64) -> Option<u64> {
    let d = doc::lock();
    let mut found = None;
    let mut at = key;
    for _ in 0..256 {
        let Some(parent) = d.node(at).and_then(|n| n.owners.first().copied()) else { break };
        let Some(Data::Placement(p)) = d.node(parent).map(|n| &n.data) else { break };
        if p
            .uid
            .as_ref()
            .and_then(|u| t.owners.get(u))
            .and_then(|id| t.rows.get(id))
            .is_some_and(|r| r.kind == "repeat" && t.groups.get(&r.owner) == Some(&parent))
        {
            found = Some(parent);
        }
        at = parent;
    }
    found
}

/// A reference picked on `path` (an occurrence) made by `of` from a
/// placement path: through a Repeat's copy it becomes that copy's
/// reference to the source's member.
pub(crate) fn picked(
    scene: &Obj<'_>,
    path: &[String],
    of: impl Fn(Vec<String>) -> serde_json::Value,
) -> PyResult<serde_json::Value> {
    let plain = || of(path.to_vec());
    let Some(last) = path.last() else { return Ok(plain()) };
    let Some(t) = current(scene.py(), root(scene)?) else { return Ok(plain()) };
    let Some(a) = address(&t, last) else { return Ok(plain()) };
    let Some(source) = source_member(&t, &a.repeat, &a.part).and_then(|s| group(scene.py(), &t, &s)) else {
        return Ok(plain());
    };
    let source_path: Vec<String> = scene.call_method1("occurrence_path", (source,))?.extract()?;
    Ok(serde_json::json!({"repeat": a.repeat, "copy": a.copy, "part": a.part, "of": of(source_path)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_in_a_copy_is_its_source_uid_derived_from_the_copy() {
        let copy = copy_uid("00000000000000a8", 3);
        assert_eq!(copy, eid::derived_uid("built:repeat:v1:00000000000000a8:3"));
        assert_eq!(part_uid(&copy, &[]), copy);
        let inner = eid::derived_uid(&format!("built:repeat:v1:{copy}:aaaa"));
        assert_eq!(part_uid(&copy, &["aaaa".into()]), inner);
        assert_eq!(
            part_uid(&copy, &["aaaa".into(), "bbbb".into()]),
            eid::derived_uid(&format!("built:repeat:v1:{inner}:bbbb"))
        );
    }
}
