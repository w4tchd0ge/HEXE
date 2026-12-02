//! The one fuzzy matcher: a small dependency-free subsequence matcher shared
//! by the command palette, the project picker and the operation catalog
//! search ([`crate::ops::OpRegistry::search`]).

/// Case-insensitive subsequence match of `query` (whitespace ignored) in
/// `text`. Returns a score (higher is better) and the matched char indices
/// of `text`, or `None` if `query` is not a subsequence.
///
/// Scoring: every matched char scores, consecutive matches and matches at a
/// word start score extra, gaps cost. Every start position of the first
/// query char is tried and the best alignment kept, so `rep` prefers the
/// word `Recast` over scattered letters.
pub fn fuzzy_match(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    let t: Vec<char> = text.chars().collect();
    let lower: Vec<char> = t
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let Some(&first) = q.first() else {
        return Some((0, Vec::new()));
    };
    let word_start = |i: usize| -> bool {
        i == 0
            || t.get(i.wrapping_sub(1))
                .is_some_and(|p| !p.is_alphanumeric())
    };
    let mut best: Option<(i32, Vec<usize>)> = None;
    for start in (0..lower.len()).filter(|&i| lower.get(i) == Some(&first)) {
        let mut idx = vec![start];
        let mut pos = start + 1;
        let mut ok = true;
        for qc in q.iter().skip(1) {
            let next = (pos..lower.len()).find(|&i| lower.get(i) == Some(qc));
            match next {
                Some(i) => {
                    idx.push(i);
                    pos = i + 1;
                }
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            break; // later starts cannot match either
        }
        let mut score: i32 = 0;
        let mut prev: Option<usize> = None;
        for &i in &idx {
            score += 1;
            if word_start(i) {
                score += 6;
            }
            match prev {
                Some(p) if i == p + 1 => score += 6,
                Some(p) => {
                    score -= i32::try_from(i - p - 1)
                        .unwrap_or(i32::MAX)
                        .min(5)
                        .saturating_mul(3)
                }
                None => score -= i32::try_from(i).unwrap_or(i32::MAX).min(10) / 2,
            }
            prev = Some(i);
        }
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, idx));
        }
    }
    best
}
