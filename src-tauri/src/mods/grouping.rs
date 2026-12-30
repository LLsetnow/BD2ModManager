use std::collections::{BTreeMap, HashMap, HashSet};

use crate::mods::{
    types::{BD2ModError, BD2ModGroup},
    BD2Mod, BD2ModType,
};

#[derive(Clone, Debug)]
struct DatingCandidate {
    name: String,
    display_name: String,
    parent_dir: String,
    author: Option<String>,
    real_id: String,
    part_num: u32,
}

fn parse_dating_part_number(dating_id: &str, real_id: &str, allow_bare_as_one: bool) -> Option<u32> {
    if real_id == dating_id {
        return allow_bare_as_one.then_some(1);
    }
    let suffix = real_id.strip_prefix(dating_id)?.strip_prefix('_')?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    suffix.parse::<u32>().ok().filter(|&n| n > 0)
}

fn parent_directory(mod_name: &str) -> String {
    match mod_name.rsplit_once('/') {
        Some((parent, _)) => parent.to_ascii_lowercase(),
        None => String::new(),
    }
}

fn trim_trailing_separators(s: &str) -> &str {
    s.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '·' | '.' | '/' | '\\'))
}

fn strip_trailing_bracketed_part(s: &str) -> Option<&str> {
    let trimmed = s.trim_end();
    const PAIRS: [(&str, &str); 4] = [("(", ")"), ("（", "）"), ("[", "]"), ("【", "】")];
    for (open, close) in PAIRS {
        if let Some(without_close) = trimmed.strip_suffix(close) {
            if let Some(idx) = without_close.rfind(open) {
                let inner = &without_close[idx + open.len()..];
                if is_part_marker(inner) {
                    return Some(trim_trailing_separators(&trimmed[..idx]));
                }
            }
        }
    }
    None
}

fn is_part_marker(raw: &str) -> bool {
    let normalized: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .collect();
    matches!(
        normalized.as_str(),
        "parta"
            | "partb"
            | "partc"
            | "partd"
            | "part1"
            | "part2"
            | "part3"
            | "part4"
            | "pta"
            | "ptb"
            | "pt1"
            | "pt2"
            | "stage1"
            | "stage2"
            | "p1"
            | "p2"
            | "a"
            | "b"
            | "1"
            | "2"
            | "上"
            | "下"
            | "上半"
            | "下半"
            | "上半部分"
            | "下半部分"
            | "第一部分"
            | "第二部分"
            | "前篇"
            | "后篇"
            | "後篇"
    )
}

fn strip_trailing_part_token(s: &str) -> Option<&str> {
    let trimmed = trim_trailing_separators(s);
    if trimmed.is_empty() {
        return None;
    }

    if let Some(stripped) = strip_trailing_bracketed_part(trimmed) {
        if !stripped.is_empty() {
            return Some(stripped);
        }
    }

    const SUFFIXES: &[&str] = &[
        "第一部分",
        "第二部分",
        "上半部分",
        "下半部分",
        "上半",
        "下半",
        "前篇",
        "后篇",
        "後篇",
        "stage 1",
        "stage 2",
        "stage_1",
        "stage_2",
        "stage-1",
        "stage-2",
        "stage1",
        "stage2",
        "part a",
        "part b",
        "part c",
        "part d",
        "part 1",
        "part 2",
        "part 3",
        "part 4",
        "part_a",
        "part_b",
        "part_1",
        "part_2",
        "part-a",
        "part-b",
        "part-1",
        "part-2",
        "parta",
        "partb",
        "part1",
        "part2",
        "pt a",
        "pt b",
        "pt 1",
        "pt 2",
        "pt_a",
        "pt_b",
        "pt_1",
        "pt_2",
        "pta",
        "ptb",
        "pt1",
        "pt2",
        " p1",
        " p2",
        "_p1",
        "_p2",
        "-p1",
        "-p2",
        " a",
        " b",
        "_a",
        "_b",
        "-a",
        "-b",
        " 1",
        " 2",
        "_1",
        "_2",
        "-1",
        "-2",
        "上",
        "下",
    ];

    let lower = trimmed.to_ascii_lowercase();
    for suffix in SUFFIXES {
        if lower.ends_with(suffix) {
            let cut = trimmed.len() - suffix.len();
            if trimmed.is_char_boundary(cut) {
                let prefix = trim_trailing_separators(&trimmed[..cut]);
                if !prefix.is_empty() {
                    return Some(prefix);
                }
            }
        }
    }

    None
}

fn clean_group_display_name(items: &[&DatingCandidate]) -> String {
    let stripped: Vec<&str> = items
        .iter()
        .filter_map(|item| strip_trailing_part_token(&item.display_name))
        .collect();
    if stripped.len() == items.len() {
        let first = stripped[0];
        if stripped.iter().all(|s| s.eq_ignore_ascii_case(first)) {
            return first.to_string();
        }
    }

    // If all parts live inside a shared subfolder and display_names are just part markers (e.g. Author/Part A, Author/Part B),
    // use the shared parent folder's display name.
    if !items[0].parent_dir.is_empty()
        && items.iter().all(|item| item.parent_dir == items[0].parent_dir)
    {
        if let Some(parent_leaf) = items[0].name.rsplit('/').nth(1) {
            if !parent_leaf.is_empty()
                && items
                    .iter()
                    .all(|item| is_part_marker(&item.display_name) || strip_trailing_part_token(&item.display_name).is_some())
            {
                return parent_leaf.to_string();
            }
        }
    }

    // Fall back to longest character-aligned common prefix trimmed cleanly, or first display_name.
    let first_chars: Vec<char> = items[0].display_name.chars().collect();
    let mut prefix_len = first_chars.len();
    for item in &items[1..] {
        let chars: Vec<char> = item.display_name.chars().collect();
        let common = first_chars
            .iter()
            .zip(chars.iter())
            .take_while(|(a, b)| a.to_ascii_lowercase() == b.to_ascii_lowercase())
            .count();
        prefix_len = prefix_len.min(common);
    }
    let common_prefix: String = first_chars[..prefix_len].iter().collect();
    let common_trimmed = trim_trailing_separators(&common_prefix);
    if common_trimmed.chars().count() >= 3 {
        return common_trimmed.to_string();
    }

    items[0].display_name.clone()
}

fn normalized_base_name(display_name: &str) -> String {
    let base = strip_trailing_part_token(display_name).unwrap_or_else(|| trim_trailing_separators(display_name));
    base.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_' | '·' | '.'))
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn authors_compatible(items: &[&DatingCandidate]) -> bool {
    let authors: Vec<&str> = items
        .iter()
        .filter_map(|item| item.author.as_deref().map(str::trim).filter(|a| !a.is_empty()))
        .collect();
    authors
        .first()
        .map(|first| authors.iter().all(|a| a.eq_ignore_ascii_case(first)))
        .unwrap_or(true)
}

fn commit_group(
    mods: &mut HashMap<String, BD2Mod>,
    assigned: &mut HashSet<String>,
    dating_id: &str,
    group_counter: &mut usize,
    mut members: Vec<&DatingCandidate>,
) {
    members.sort_by(|a, b| a.part_num.cmp(&b.part_num).then_with(|| a.name.cmp(&b.name)));
    let part_count = members.len();
    if part_count < 2 {
        return;
    }

    let group_id = format!("dating:{}:{}", dating_id, *group_counter);
    *group_counter += 1;
    let group_name = clean_group_display_name(&members);

    for (index, member) in members.iter().enumerate() {
        assigned.insert(member.name.clone());
        if let Some(entry) = mods.get_mut(&member.name) {
            entry.mod_group = Some(BD2ModGroup {
                id: group_id.clone(),
                name: group_name.clone(),
                part_index: index,
                part_count,
                part_label: member.real_id.clone(),
            });
        }
    }
}

fn try_unique_parts<'a>(candidates: &[&'a DatingCandidate]) -> Option<Vec<&'a DatingCandidate>> {
    if candidates.len() < 2 {
        return None;
    }
    let mut by_part: BTreeMap<u32, Vec<&DatingCandidate>> = BTreeMap::new();
    for &item in candidates {
        by_part.entry(item.part_num).or_default().push(item);
    }
    if by_part.len() >= 2 && by_part.values().all(|bucket| bucket.len() == 1) {
        Some(by_part.into_values().flatten().collect())
    } else {
        None
    }
}

pub fn assign_mod_groups(mods: &mut HashMap<String, BD2Mod>) {
    for entry in mods.values_mut() {
        entry.mod_group = None;
    }

    let mut dating_by_id: HashMap<String, Vec<(&str, &BD2Mod, String, String)>> = HashMap::new();
    for (name, bd2_mod) in mods.iter() {
        if bd2_mod.errors.contains(&BD2ModError::Unmanaged) {
            continue;
        }
        if let Some(BD2ModType::Dating { id, real_id }) = &bd2_mod.mod_type {
            dating_by_id
                .entry(id.clone())
                .or_default()
                .push((name.as_str(), bd2_mod, id.clone(), real_id.clone()));
        }
    }

    let mut pending_groups: Vec<(String, Vec<DatingCandidate>)> = Vec::new();
    for (dating_id, entries) in dating_by_id {
        let has_explicit_one = entries
            .iter()
            .any(|(_, _, id, real_id)| parse_dating_part_number(id, real_id, false) == Some(1));
        let has_explicit_multi = entries
            .iter()
            .any(|(_, _, id, real_id)| parse_dating_part_number(id, real_id, false).is_some_and(|n| n >= 2));
        let allow_bare = !has_explicit_one && has_explicit_multi;

        let candidates: Vec<DatingCandidate> = entries
            .into_iter()
            .filter_map(|(name, bd2_mod, id, real_id)| {
                let part_num = parse_dating_part_number(&id, &real_id, allow_bare)?;
                Some(DatingCandidate {
                    name: name.to_string(),
                    display_name: bd2_mod.display_name.clone(),
                    parent_dir: parent_directory(name),
                    author: bd2_mod.author.clone(),
                    real_id,
                    part_num,
                })
            })
            .collect();

        if candidates.len() >= 2 {
            pending_groups.push((dating_id, candidates));
        }
    }

    pending_groups.sort_by(|a, b| a.0.cmp(&b.0));

    let mut group_counter = 0usize;
    let mut assigned = HashSet::new();

    for (dating_id, candidates) in &pending_groups {
        let candidate_refs: Vec<&DatingCandidate> = candidates.iter().collect();

        // Fast-path: exactly one mod per complementary part number under this dating_id.
        if let Some(group) = try_unique_parts(&candidate_refs) {
            commit_group(mods, &mut assigned, dating_id, &mut group_counter, group);
            continue;
        }

        // Priority 1: mods grouped inside the same non-empty parent subfolder.
        let mut by_parent: BTreeMap<&str, Vec<&DatingCandidate>> = BTreeMap::new();
        for &cand in &candidate_refs {
            if !cand.parent_dir.is_empty() {
                by_parent.entry(cand.parent_dir.as_str()).or_default().push(cand);
            }
        }
        for (_, bucket) in by_parent {
            if let Some(group) = try_unique_parts(&bucket) {
                if authors_compatible(&group) {
                    commit_group(mods, &mut assigned, dating_id, &mut group_counter, group);
                }
            }
        }

        // Priority 2: normalized display name (stripped of part suffix) within the same parent dir.
        let mut by_name: BTreeMap<(String, String), Vec<&DatingCandidate>> = BTreeMap::new();
        for &cand in &candidate_refs {
            if assigned.contains(&cand.name) {
                continue;
            }
            let base = normalized_base_name(&cand.display_name);
            if base.is_empty() {
                continue;
            }
            by_name
                .entry((cand.parent_dir.clone(), base))
                .or_default()
                .push(cand);
        }
        for (_, bucket) in by_name {
            if let Some(group) = try_unique_parts(&bucket) {
                if authors_compatible(&group) {
                    commit_group(mods, &mut assigned, dating_id, &mut group_counter, group);
                }
            }
        }

        // Priority 3: if remaining unmatched candidates now form a unique complementary pair, group them.
        let remaining: Vec<&DatingCandidate> = candidate_refs
            .into_iter()
            .filter(|c| !assigned.contains(&c.name))
            .collect();
        if let Some(group) = try_unique_parts(&remaining) {
            if authors_compatible(&group) {
                commit_group(mods, &mut assigned, dating_id, &mut group_counter, group);
            }
        }
    }
}

pub fn expand_mod_names_with_groups(
    mods: &HashMap<String, BD2Mod>,
    mod_names: &[String],
) -> Vec<String> {
    let mut group_members: HashMap<&str, Vec<&BD2Mod>> = HashMap::new();
    for entry in mods.values() {
        if let Some(group) = &entry.mod_group {
            group_members.entry(group.id.as_str()).or_default().push(entry);
        }
    }
    for members in group_members.values_mut() {
        members.sort_by(|a, b| {
            let idx_a = a.mod_group.as_ref().map_or(0, |g| g.part_index);
            let idx_b = b.mod_group.as_ref().map_or(0, |g| g.part_index);
            idx_a.cmp(&idx_b).then_with(|| a.name.cmp(&b.name))
        });
    }

    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for name in mod_names {
        let Some(entry) = mods.get(name) else {
            if seen.insert(name.clone()) {
                result.push(name.clone());
            }
            continue;
        };

        if let Some(group) = &entry.mod_group {
            if let Some(members) = group_members.get(group.id.as_str()) {
                for member in members {
                    if seen.insert(member.name.clone()) {
                        result.push(member.name.clone());
                    }
                }
                continue;
            }
        }

        if seen.insert(entry.name.clone()) {
            result.push(entry.name.clone());
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dating_mod(name: &str, id: &str, real_id: &str, author: Option<&str>) -> BD2Mod {
        let display_name = name.rsplit('/').next().unwrap_or(name).to_string();
        BD2Mod {
            path: PathBuf::from(format!("C:/mods/{name}")),
            name: name.to_string(),
            display_name,
            mod_type: Some(BD2ModType::Dating {
                id: id.to_string(),
                real_id: real_id.to_string(),
            }),
            author: author.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn pairs_single_author_part_a_and_part_b() {
        let mut mods = HashMap::from([
            (
                "mods/Luvencia卢班希亚逾矩圣诞 心契之约Part A".into(),
                dating_mod("mods/Luvencia卢班希亚逾矩圣诞 心契之约Part A", "23", "23_1", None),
            ),
            (
                "mods/Luvencia卢班希亚逾矩圣诞 心契之约Part B".into(),
                dating_mod("mods/Luvencia卢班希亚逾矩圣诞 心契之约Part B", "23", "23_2", None),
            ),
        ]);

        assign_mod_groups(&mut mods);

        let a = &mods["mods/Luvencia卢班希亚逾矩圣诞 心契之约Part A"];
        let b = &mods["mods/Luvencia卢班希亚逾矩圣诞 心契之约Part B"];
        let group_a = a.mod_group.as_ref().unwrap();
        let group_b = b.mod_group.as_ref().unwrap();
        assert_eq!(group_a.id, group_b.id);
        assert_eq!(group_a.name, "Luvencia卢班希亚逾矩圣诞 心契之约");
        assert_eq!(group_a.part_index, 0);
        assert_eq!(group_b.part_index, 1);
        assert_eq!(group_a.part_count, 2);

        let expanded = expand_mod_names_with_groups(
            &mods,
            &["mods/Luvencia卢班希亚逾矩圣诞 心契之约Part B".to_string()],
        );
        assert_eq!(
            expanded,
            vec![
                "mods/Luvencia卢班希亚逾矩圣诞 心契之约Part A",
                "mods/Luvencia卢班希亚逾矩圣诞 心契之约Part B",
            ]
        );
    }

    #[test]
    fn disambiguates_multiple_sets_by_name_and_parent_dir() {
        let mut mods = HashMap::from([
            ("Author1/A".into(), dating_mod("Author1/A", "23", "23_1", None)),
            ("Author1/B".into(), dating_mod("Author1/B", "23", "23_2", None)),
            ("Luvencia Set2 Part A".into(), dating_mod("Luvencia Set2 Part A", "23", "23_1", Some("Bob"))),
            ("Luvencia Set2 Part B".into(), dating_mod("Luvencia Set2 Part B", "23", "23_2", Some("Bob"))),
            ("Luvencia Set3 Part 1".into(), dating_mod("Luvencia Set3 Part 1", "23", "23_1", Some("Carol"))),
            ("Luvencia Set3 Part 2".into(), dating_mod("Luvencia Set3 Part 2", "23", "23_2", Some("Carol"))),
        ]);

        assign_mod_groups(&mut mods);

        assert_eq!(
            mods["Author1/A"].mod_group.as_ref().unwrap().id,
            mods["Author1/B"].mod_group.as_ref().unwrap().id
        );
        assert_eq!(
            mods["Luvencia Set2 Part A"].mod_group.as_ref().unwrap().id,
            mods["Luvencia Set2 Part B"].mod_group.as_ref().unwrap().id
        );
        assert_eq!(
            mods["Luvencia Set3 Part 1"].mod_group.as_ref().unwrap().id,
            mods["Luvencia Set3 Part 2"].mod_group.as_ref().unwrap().id
        );
        assert_ne!(
            mods["Author1/A"].mod_group.as_ref().unwrap().id,
            mods["Luvencia Set2 Part A"].mod_group.as_ref().unwrap().id
        );
        assert_ne!(
            mods["Luvencia Set2 Part A"].mod_group.as_ref().unwrap().id,
            mods["Luvencia Set3 Part 1"].mod_group.as_ref().unwrap().id
        );
    }

    #[test]
    fn does_not_pair_censored_variant_or_ambiguous_mods() {
        let mut mods = HashMap::from([
            ("OlivierBase".into(), dating_mod("OlivierBase", "16", "16", None)),
            ("OlivierCensored".into(), dating_mod("OlivierCensored", "16", "16_c", None)),
            ("X_A1".into(), dating_mod("X_A1", "22", "22_1", None)),
            ("Y_A2".into(), dating_mod("Y_A2", "22", "22_1", None)),
            ("Z_B".into(), dating_mod("Z_B", "22", "22_2", None)),
        ]);

        assign_mod_groups(&mut mods);

        assert!(mods["OlivierBase"].mod_group.is_none());
        assert!(mods["OlivierCensored"].mod_group.is_none());
        assert!(mods["X_A1"].mod_group.is_none());
        assert!(mods["Y_A2"].mod_group.is_none());
        assert!(mods["Z_B"].mod_group.is_none());
    }
}
