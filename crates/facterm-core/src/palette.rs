//! Command-palette scoring (baseline §9.8).

/// How well `query` matches `text`: a substring scores 100 − index (+20 at
/// the start); otherwise a subsequence scores per hit, with streak and
/// word-start bonuses; 0 means no match. Case-insensitive.
pub fn score(query: &str, text: &str) -> i32 {
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    if q.is_empty() {
        return 1;
    }
    if q.len() <= t.len()
        && let Some(i) = t.windows(q.len()).position(|w| w == q.as_slice())
    {
        let i = i32::try_from(i).unwrap_or(i32::MAX);
        return (100 - i).max(1) + if i == 0 { 20 } else { 0 };
    }
    let mut total = 0;
    let mut streak = 0;
    let mut ti = 0;
    for qc in q {
        let mut found = false;
        while ti < t.len() {
            let c = t[ti];
            let word_start = ti == 0 || matches!(t[ti - 1], ' ' | '-' | '_' | '/' | '.');
            ti += 1;
            if c == qc {
                streak += 1;
                total += 1 + streak + if word_start { 2 } else { 0 };
                found = true;
                break;
            }
            streak = 0;
        }
        if !found {
            return 0;
        }
    }
    total
}

/// Score of an item: its label, or 80 % of label + detail, whichever is better.
pub fn score_item(query: &str, label: &str, detail: &str) -> i32 {
    let joined = format!("{label} {detail}");
    score(query, label).max(score(query, &joined) * 4 / 5)
}

/// Indices of matching items, best first; all items in order for an empty query.
pub fn rank(query: &str, items: &[(String, String)]) -> Vec<usize> {
    if query.trim().is_empty() {
        return (0..items.len()).collect();
    }
    let mut scored: Vec<(i32, usize)> = items
        .iter()
        .enumerate()
        .map(|(i, (l, d))| (score_item(query.trim(), l, d), i))
        .filter(|(s, _)| *s > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, i)| i).collect()
}
