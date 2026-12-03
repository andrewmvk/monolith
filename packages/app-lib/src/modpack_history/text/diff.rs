use crate::modpack_history::MAX_EDIT_DISTANCE;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub base: Range<usize>,
    pub other: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditDistanceExceeded;

pub fn diff(
    base: &[String],
    other: &[String],
) -> Result<Vec<Region>, EditDistanceExceeded> {
    diff_with_cap(base, other, MAX_EDIT_DISTANCE)
}

pub fn diff_with_cap(
    base: &[String],
    other: &[String],
    cap: usize,
) -> Result<Vec<Region>, EditDistanceExceeded> {
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let a = intern(&mut ids, base);
    let b = intern(&mut ids, other);
    regions(&a, &b, cap)
}

fn intern<'a>(
    ids: &mut HashMap<&'a str, u32>,
    lines: &'a [String],
) -> Vec<u32> {
    lines
        .iter()
        .map(|line| {
            let next = ids.len() as u32;
            *ids.entry(line.as_str()).or_insert(next)
        })
        .collect()
}

fn regions(
    a: &[u32],
    b: &[u32],
    cap: usize,
) -> Result<Vec<Region>, EditDistanceExceeded> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let max_suffix = a.len().min(b.len()) - prefix;
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(max_suffix)
        .take_while(|(x, y)| x == y)
        .count();
    let middle_a = &a[prefix..a.len() - suffix];
    let middle_b = &b[prefix..b.len() - suffix];
    let matches = myers_matches(middle_a, middle_b, cap)?;

    let mut regions = Vec::new();
    let (mut next_a, mut next_b) = (0usize, 0usize);
    for (x, y) in matches {
        if x > next_a || y > next_b {
            regions.push(Region {
                base: prefix + next_a..prefix + x,
                other: prefix + next_b..prefix + y,
            });
        }
        next_a = x + 1;
        next_b = y + 1;
    }
    if middle_a.len() > next_a || middle_b.len() > next_b {
        regions.push(Region {
            base: prefix + next_a..prefix + middle_a.len(),
            other: prefix + next_b..prefix + middle_b.len(),
        });
    }
    Ok(regions)
}

struct Trace {
    layers: Vec<Vec<isize>>,
}

impl Trace {
    fn value(&self, d: isize, k: isize) -> isize {
        self.layers[d as usize][((k + d) / 2) as usize]
    }
}

fn myers_matches(
    a: &[u32],
    b: &[u32],
    cap: usize,
) -> Result<Vec<(usize, usize)>, EditDistanceExceeded> {
    if a.is_empty() || b.is_empty() {
        return Ok(Vec::new());
    }
    let n = a.len() as isize;
    let m = b.len() as isize;
    let max = (n + m).min(cap as isize);
    let offset = max + 1;
    let mut v = vec![0isize; (2 * max + 3) as usize];
    let mut trace = Trace { layers: Vec::new() };

    for d in 0..=max {
        for k in (-d..=d).step_by(2) {
            let index = (k + offset) as usize;
            let mut x = if k == -d || (k != d && v[index - 1] < v[index + 1]) {
                v[index + 1]
            } else {
                v[index - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[index] = x;
            if x >= n && y >= m {
                return Ok(backtrack(&trace, d, n, m));
            }
        }
        let layer = (-d..=d)
            .step_by(2)
            .map(|k| v[(k + offset) as usize])
            .collect();
        trace.layers.push(layer);
    }
    Err(EditDistanceExceeded)
}

fn backtrack(
    trace: &Trace,
    last: isize,
    n: isize,
    m: isize,
) -> Vec<(usize, usize)> {
    let mut matches = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..=last).rev() {
        let k = x - y;
        let previous_k = if k == -d
            || (k != d && trace.value(d - 1, k - 1) < trace.value(d - 1, k + 1))
        {
            k + 1
        } else {
            k - 1
        };
        let previous_x = trace.value(d - 1, previous_k);
        let previous_y = previous_x - previous_k;
        while x > previous_x && y > previous_y {
            x -= 1;
            y -= 1;
            matches.push((x as usize, y as usize));
        }
        x = previous_x;
        y = previous_y;
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        matches.push((x as usize, y as usize));
    }
    matches.reverse();
    matches
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack_history::text::lines::TextLines;

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn region(base: Range<usize>, other: Range<usize>) -> Region {
        Region { base, other }
    }

    #[test]
    fn insert_in_the_middle() {
        let a = lines(&["a", "c"]);
        let b = lines(&["a", "b", "c"]);
        assert_eq!(diff(&a, &b).unwrap(), [region(1..1, 1..2)]);
    }

    #[test]
    fn two_separate_changes() {
        let a = lines(&["a", "b", "c", "d", "e"]);
        let b = lines(&["a", "B", "c", "d", "E", "f"]);
        assert_eq!(
            diff(&a, &b).unwrap(),
            [region(1..2, 1..2), region(4..5, 4..6)]
        );
    }

    #[test]
    fn crlf_and_missing_trailing_newline_compare_as_lines() {
        let a = TextLines::parse("a\r\nb\r\nc").lines;
        let b = TextLines::parse("a\nb\nc\n").lines;
        assert_eq!(diff(&a, &b).unwrap(), []);
        let c = TextLines::parse("a\nB\nc").lines;
        assert_eq!(diff(&a, &c).unwrap(), [region(1..2, 1..2)]);
    }

    #[test]
    fn cap_exceeded_is_an_error() {
        let a: Vec<String> = (0..20).map(|i| format!("a{i}")).collect();
        let b: Vec<String> = (0..20).map(|i| format!("b{i}")).collect();
        assert_eq!(diff_with_cap(&a, &b, 5), Err(EditDistanceExceeded));
        assert!(diff_with_cap(&a, &b, 40).is_ok());
    }
}
