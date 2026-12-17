use super::diff::{EditDistanceExceeded, Region, diff};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Mine,
    Theirs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub index: usize,
    pub base: Range<usize>,
    pub theirs: Range<usize>,
    pub mine: Range<usize>,
    pub base_lines: Vec<String>,
    pub theirs_lines: Vec<String>,
    pub mine_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Lines(Vec<String>),
    Conflict(Hunk),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merge3 {
    pub segments: Vec<Segment>,
}

impl Merge3 {
    pub fn hunks(&self) -> Vec<&Hunk> {
        self.segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Conflict(hunk) => Some(hunk),
                Segment::Lines(_) => None,
            })
            .collect()
    }

    pub fn resolve(&self, pick: impl Fn(usize) -> Pick) -> Vec<String> {
        let mut out = Vec::new();
        for segment in &self.segments {
            match segment {
                Segment::Lines(lines) => out.extend_from_slice(lines),
                Segment::Conflict(hunk) => match pick(hunk.index) {
                    Pick::Mine => out.extend_from_slice(&hunk.mine_lines),
                    Pick::Theirs => out.extend_from_slice(&hunk.theirs_lines),
                },
            }
        }
        out
    }
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => a.start == b.start,
        (true, false) => b.start < a.start && a.start < b.end,
        (false, true) => a.start < b.start && b.start < a.end,
        (false, false) => a.start < b.end && b.start < a.end,
    }
}

fn order_key(region: &Region) -> (usize, usize) {
    (region.base.start, usize::from(!region.base.is_empty()))
}

fn side_text(
    base: &[String],
    other: &[String],
    regions: &[&Region],
    range: &Range<usize>,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut position = range.start;
    for region in regions {
        out.extend_from_slice(&base[position..region.base.start]);
        out.extend_from_slice(&other[region.other.clone()]);
        position = region.base.end;
    }
    out.extend_from_slice(&base[position..range.end]);
    out
}

fn shifted(start: usize, shift: isize) -> usize {
    start.checked_add_signed(shift).unwrap_or(0)
}

pub fn merge3(
    base: &[String],
    theirs: &[String],
    mine: &[String],
) -> Result<Merge3, EditDistanceExceeded> {
    let theirs_regions = diff(base, theirs)?;
    let mine_regions = diff(base, mine)?;
    let (mut next_theirs, mut next_mine) = (0usize, 0usize);
    let mut position = 0usize;
    let (mut theirs_shift, mut mine_shift) = (0isize, 0isize);
    let mut segments = Vec::new();
    let mut resolved: Vec<String> = Vec::new();
    let mut hunk_index = 0usize;

    loop {
        let first_theirs = theirs_regions.get(next_theirs);
        let first_mine = mine_regions.get(next_mine);
        let take_theirs = match (first_theirs, first_mine) {
            (None, None) => break,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (Some(t), Some(m)) => order_key(t) <= order_key(m),
        };
        let mut theirs_cluster: Vec<&Region> = Vec::new();
        let mut mine_cluster: Vec<&Region> = Vec::new();
        let start = if take_theirs {
            next_theirs += 1;
            theirs_cluster.push(&theirs_regions[next_theirs - 1]);
            theirs_cluster[0].base.clone()
        } else {
            next_mine += 1;
            mine_cluster.push(&mine_regions[next_mine - 1]);
            mine_cluster[0].base.clone()
        };
        let mut range = start;
        loop {
            let mut grew = false;
            if let Some(region) = theirs_regions.get(next_theirs)
                && overlaps(&range, &region.base)
            {
                range = range.start.min(region.base.start)
                    ..range.end.max(region.base.end);
                theirs_cluster.push(region);
                next_theirs += 1;
                grew = true;
            }
            if let Some(region) = mine_regions.get(next_mine)
                && overlaps(&range, &region.base)
            {
                range = range.start.min(region.base.start)
                    ..range.end.max(region.base.end);
                mine_cluster.push(region);
                next_mine += 1;
                grew = true;
            }
            if !grew {
                break;
            }
        }

        resolved.extend_from_slice(&base[position..range.start]);
        let theirs_text = side_text(base, theirs, &theirs_cluster, &range);
        let mine_text = side_text(base, mine, &mine_cluster, &range);
        if theirs_cluster.is_empty() {
            resolved.extend(mine_text.iter().cloned());
        } else if mine_cluster.is_empty() || theirs_text == mine_text {
            resolved.extend(theirs_text.iter().cloned());
        } else {
            if !resolved.is_empty() {
                segments.push(Segment::Lines(std::mem::take(&mut resolved)));
            }
            let theirs_start = shifted(range.start, theirs_shift);
            let mine_start = shifted(range.start, mine_shift);
            segments.push(Segment::Conflict(Hunk {
                index: hunk_index,
                base: range.clone(),
                theirs: theirs_start..theirs_start + theirs_text.len(),
                mine: mine_start..mine_start + mine_text.len(),
                base_lines: base[range.clone()].to_vec(),
                theirs_lines: theirs_text.clone(),
                mine_lines: mine_text.clone(),
            }));
            hunk_index += 1;
        }
        theirs_shift += theirs_text.len() as isize - range.len() as isize;
        mine_shift += mine_text.len() as isize - range.len() as isize;
        position = range.end;
    }
    resolved.extend_from_slice(&base[position..]);
    if !resolved.is_empty() {
        segments.push(Segment::Lines(resolved));
    }
    Ok(Merge3 { segments })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(items: &str) -> Vec<String> {
        items
            .split_whitespace()
            .map(std::borrow::ToOwned::to_owned)
            .collect()
    }

    fn mine_text(base: &str, theirs: &str, mine: &str) -> (Vec<String>, usize) {
        let merged =
            merge3(&lines(base), &lines(theirs), &lines(mine)).unwrap();
        (merged.resolve(|_| Pick::Mine), merged.hunks().len())
    }

    #[test]
    fn clean_merge_of_distant_changes() {
        let (text, conflicts) =
            mine_text("a b c d e", "a B c d e", "a b c d E");
        assert_eq!(text, lines("a B c d E"));
        assert_eq!(conflicts, 0);
    }

    #[test]
    fn overlapping_changes_conflict() {
        let merged =
            merge3(&lines("a b c"), &lines("a X c"), &lines("a Y c")).unwrap();
        let hunks = merged.hunks();
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].base_lines, lines("b"));
        assert_eq!(hunks[0].theirs_lines, lines("X"));
        assert_eq!(hunks[0].mine_lines, lines("Y"));
        assert_eq!(hunks[0].base, 1..2);
        assert_eq!(hunks[0].theirs, 1..2);
        assert_eq!(hunks[0].mine, 1..2);
        assert_eq!(merged.resolve(|_| Pick::Mine), lines("a Y c"));
        assert_eq!(merged.resolve(|_| Pick::Theirs), lines("a X c"));
    }

    #[test]
    fn identical_insert_at_the_same_point_is_applied_once() {
        let (text, conflicts) = mine_text("a b", "a x b", "a x b");
        assert_eq!(text, lines("a x b"));
        assert_eq!(conflicts, 0);
        let (text, conflicts) = mine_text("a b", "a x b c", "a x b");
        assert_eq!(text, lines("a x b c"));
        assert_eq!(conflicts, 0);
    }

    #[test]
    fn different_inserts_at_the_same_point_conflict() {
        let merged =
            merge3(&lines("a b"), &lines("a x b"), &lines("a y b")).unwrap();
        assert_eq!(merged.hunks().len(), 1);
        assert_eq!(merged.resolve(|_| Pick::Mine), lines("a y b"));
        assert_eq!(merged.resolve(|_| Pick::Theirs), lines("a x b"));
    }

    #[test]
    fn touching_regions_do_not_conflict() {
        let (text, conflicts) = mine_text("a b c d", "a X c d", "a b Y d");
        assert_eq!(text, lines("a X Y d"));
        assert_eq!(conflicts, 0);
        let (text, conflicts) = mine_text("a b c", "a b x c", "a Y c");
        assert_eq!(conflicts, 0);
        assert_eq!(text.len(), 4);
        assert!(
            text.contains(&"x".to_owned()) && text.contains(&"Y".to_owned())
        );
    }

    #[test]
    fn deleting_a_line_the_other_side_edited_conflicts() {
        let merged =
            merge3(&lines("a b c"), &lines("a c"), &lines("a B c")).unwrap();
        assert_eq!(merged.hunks().len(), 1);
        assert_eq!(merged.resolve(|_| Pick::Mine), lines("a B c"));
        assert_eq!(merged.resolve(|_| Pick::Theirs), lines("a c"));
    }

    #[test]
    fn hunk_indexes_are_stable_and_in_order() {
        let base = lines("a b c d e f g");
        let theirs = lines("a X c Y e Z g");
        let mine = lines("a P c Q e R g");
        let first = merge3(&base, &theirs, &mine).unwrap();
        let second = merge3(&base, &theirs, &mine).unwrap();
        assert_eq!(first, second);
        let indexes: Vec<usize> =
            first.hunks().iter().map(|hunk| hunk.index).collect();
        assert_eq!(indexes, [0, 1, 2]);
    }

    #[test]
    fn each_hunk_has_its_own_choice() {
        let merged = merge3(
            &lines("a b c d e"),
            &lines("a X c Y e"),
            &lines("a P c Q e"),
        )
        .unwrap();
        let text =
            merged.resolve(
                |index| {
                    if index == 0 { Pick::Theirs } else { Pick::Mine }
                },
            );
        assert_eq!(text, lines("a X c Q e"));
    }

    #[test]
    fn hunk_ranges_follow_each_side() {
        let merged = merge3(
            &lines("a b c d"),
            &lines("a x1 x2 b c Y d"),
            &lines("a b c Z d"),
        )
        .unwrap();
        let hunks = merged.hunks();
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].base, 3..3);
        assert_eq!(hunks[0].theirs, 5..6);
        assert_eq!(hunks[0].mine, 3..4);
    }
}
