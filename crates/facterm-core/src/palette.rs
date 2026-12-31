//! Command-palette scoring (baseline §9.8).

/// Lower-cases `text` onto `out`, char by char so that folding two texts in
/// a row equals folding them joined.
fn fold(text: &str, out: &mut Vec<char>) {
    for c in text.chars().flat_map(char::to_lowercase) {
        // Lower-casing a lone Σ gives σ, so a typed final ς has to meet it there.
        out.push(if c == 'ς' { 'σ' } else { c });
    }
}

fn folded(text: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(text.len());
    fold(text, &mut out);
    out
}

/// Scores folded text and reports the index of every matched char to `hit`.
/// What was reported means nothing when the score is 0.
fn scan(q: &[char], t: &[char], mut hit: impl FnMut(usize)) -> i32 {
    if q.is_empty() {
        return 1;
    }
    if let Some(i) = t.windows(q.len()).position(|w| w == q) {
        (i..i + q.len()).for_each(hit);
        let i = i32::try_from(i).unwrap_or(i32::MAX);
        return (100 - i).max(1) + if i == 0 { 20 } else { 0 };
    }
    let mut total = 0;
    let mut streak = 0;
    let mut ti = 0;
    for &qc in q {
        let mut found = false;
        while ti < t.len() {
            let c = t[ti];
            let word_start = ti == 0 || matches!(t[ti - 1], ' ' | '-' | '_' | '/' | '.');
            ti += 1;
            if c == qc {
                streak += 1;
                total += 1 + streak + if word_start { 2 } else { 0 };
                hit(ti - 1);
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

/// `folded` holds label, space, detail; the label is its first `label` chars.
fn scan_item(q: &[char], folded: &[char], label: usize) -> i32 {
    scan(q, &folded[..label], |_| {}).max(scan(q, folded, |_| {}) * 4 / 5)
}

/// How well `query` matches `text`: a substring scores 100 − index (+20 at
/// the start); otherwise a subsequence scores per hit, with streak and
/// word-start bonuses; 0 means no match. Case-insensitive.
pub fn score(query: &str, text: &str) -> i32 {
    scan(&folded(query), &folded(text), |_| {})
}

/// [`score`], with the positions (in chars of `text`, ascending) that matched.
pub fn score_positions(query: &str, text: &str) -> (i32, Vec<usize>) {
    let mut hits = Vec::new();
    let s = scan(&folded(query), &folded(text), |i| hits.push(i));
    if s == 0 {
        return (0, Vec::new());
    }
    // One char can fold to several ("İ"), so map folded positions back.
    let mut positions = Vec::with_capacity(hits.len());
    let mut hits = hits.into_iter().peekable();
    let mut end = 0;
    for (i, c) in text.chars().enumerate() {
        end += c.to_lowercase().count();
        let mut matched = false;
        while hits.next_if(|h| *h < end).is_some() {
            matched = true;
        }
        if matched {
            positions.push(i);
        }
    }
    (s, positions)
}

/// Score of an item: its label, or 80 % of label + detail, whichever is better.
pub fn score_item(query: &str, label: &str, detail: &str) -> i32 {
    let mut text = folded(label);
    let n = text.len();
    text.push(' ');
    fold(detail, &mut text);
    scan_item(&folded(query), &text, n)
}

/// The matched positions behind [`score_item`]: in the label, and in the detail.
pub fn item_positions(query: &str, label: &str, detail: &str) -> (Vec<usize>, Vec<usize>) {
    let (own, in_label) = score_positions(query, label);
    let (joined, all) = score_positions(query, &format!("{label} {detail}"));
    if own >= joined * 4 / 5 {
        return (in_label, Vec::new());
    }
    let n = label.chars().count();
    let split = all.partition_point(|&i| i < n);
    let in_detail = all[split..]
        .iter()
        .filter(|&&i| i > n)
        .map(|i| i - n - 1)
        .collect();
    (all[..split].to_vec(), in_detail)
}

/// Indices of matching `(label, detail)` items, best first; all items in
/// order for an empty query.
pub fn rank<'a>(query: &str, items: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<usize> {
    let q = folded(query.trim());
    if q.is_empty() {
        return (0..items.into_iter().count()).collect();
    }
    let mut text = Vec::new();
    let mut scored: Vec<(i32, usize)> = Vec::new();
    for (i, (label, detail)) in items.into_iter().enumerate() {
        text.clear();
        fold(label, &mut text);
        let n = text.len();
        text.push(' ');
        fold(detail, &mut text);
        let s = scan_item(&q, &text, n);
        if s > 0 {
            scored.push((s, i));
        }
    }
    scored.sort_unstable_by_key(|&(s, i)| (std::cmp::Reverse(s), i));
    scored.into_iter().map(|(_, i)| i).collect()
}
