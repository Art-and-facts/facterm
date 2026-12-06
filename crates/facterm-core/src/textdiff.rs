//! Line diff (Myers, linear space) and unified-diff rendering.
//!
//! Implemented here rather than pulling in a crate: the input is config
//! files and command output, compared line by line. Lines are interned to
//! integers first, common prefix/suffix are trimmed, then the middle-snake
//! divide and conquer of Myers' "An O(ND) Difference Algorithm" (§4b) runs
//! in O((N+M)·D) time and O(N+M) memory. To bound the time on unrelated
//! inputs, a single middle-snake search gives up after [`MAX_D`] edit steps
//! and that region is reported as a plain delete + insert (still a correct,
//! if not minimal, diff).

use std::collections::HashMap;

/// Edit-distance budget for one middle-snake search.
const MAX_D: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tag {
    Equal,
    Delete,
    Insert,
}

/// One line of a diff. `old`/`new` are 0-based line indexes in each side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub tag: Tag,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
}

/// Line-level diff of `a` against `b` (`\r\n` and `\n` both end a line).
pub fn line_diff(a: &str, b: &str) -> Vec<DiffLine> {
    let la: Vec<&str> = a.lines().collect();
    let lb: Vec<&str> = b.lines().collect();
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let ia = intern(&mut ids, &la);
    let ib = intern(&mut ids, &lb);

    let mut ops = Vec::new();
    let max_d = (ia.len() + ib.len()).div_ceil(2) + 1;
    let mut vf = V::new(max_d);
    let mut vb = V::new(max_d);
    conquer(
        &ia,
        0,
        ia.len(),
        &ib,
        0,
        ib.len(),
        &mut vf,
        &mut vb,
        &mut ops,
    );

    let mut out = Vec::with_capacity(la.len().max(lb.len()));
    for op in ops {
        match op {
            Op::Equal(x, y, n) => {
                for i in 0..n {
                    out.push(DiffLine {
                        tag: Tag::Equal,
                        old: Some(x + i),
                        new: Some(y + i),
                        text: la.get(x + i).copied().unwrap_or("").to_string(),
                    });
                }
            }
            Op::Delete(x, n) => {
                for i in 0..n {
                    out.push(DiffLine {
                        tag: Tag::Delete,
                        old: Some(x + i),
                        new: None,
                        text: la.get(x + i).copied().unwrap_or("").to_string(),
                    });
                }
            }
            Op::Insert(y, n) => {
                for i in 0..n {
                    out.push(DiffLine {
                        tag: Tag::Insert,
                        old: None,
                        new: Some(y + i),
                        text: lb.get(y + i).copied().unwrap_or("").to_string(),
                    });
                }
            }
        }
    }
    // Within each changed run, list deletions before insertions.
    let mut i = 0;
    while i < out.len() {
        if out[i].tag == Tag::Equal {
            i += 1;
            continue;
        }
        let j = out[i..]
            .iter()
            .position(|l| l.tag == Tag::Equal)
            .map_or(out.len(), |p| i + p);
        out[i..j].sort_by_key(|l| l.tag == Tag::Insert);
        i = j;
    }
    out
}

fn intern<'a>(ids: &mut HashMap<&'a str, u32>, lines: &[&'a str]) -> Vec<u32> {
    lines
        .iter()
        .map(|s| {
            let next = ids.len() as u32;
            *ids.entry(*s).or_insert(next)
        })
        .collect()
}

/// `true` when the two texts have the same lines.
pub fn is_same(a: &str, b: &str) -> bool {
    a.lines().eq(b.lines())
}

/// A unified diff (`---`/`+++` headers, `@@` hunks) with `context` lines
/// around each change. Empty string when there is no difference.
pub fn unified(a: &str, b: &str, a_label: &str, b_label: &str, context: usize) -> String {
    let lines = line_diff(a, b);
    if lines.iter().all(|l| l.tag == Tag::Equal) {
        return String::new();
    }
    let mut out = format!("--- {a_label}\n+++ {b_label}\n");
    let changes: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.tag != Tag::Equal)
        .map(|(i, _)| i)
        .collect();
    // Group changes whose context windows touch.
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for &c in &changes {
        let start = c.saturating_sub(context);
        let end = (c + context + 1).min(lines.len());
        match hunks.last_mut() {
            Some(h) if start <= h.1 => h.1 = end,
            _ => hunks.push((start, end)),
        }
    }
    for (s, e) in hunks {
        let slice = &lines[s..e];
        let old_len = slice.iter().filter(|l| l.tag != Tag::Insert).count();
        let new_len = slice.iter().filter(|l| l.tag != Tag::Delete).count();
        // Lines of each side before the hunk.
        let old_before = lines[..s].iter().filter(|l| l.tag != Tag::Insert).count();
        let new_before = lines[..s].iter().filter(|l| l.tag != Tag::Delete).count();
        let os = if old_len == 0 {
            old_before
        } else {
            old_before + 1
        };
        let ns = if new_len == 0 {
            new_before
        } else {
            new_before + 1
        };
        out.push_str(&format!("@@ -{os},{old_len} +{ns},{new_len} @@\n"));
        for l in slice {
            let p = match l.tag {
                Tag::Equal => ' ',
                Tag::Delete => '-',
                Tag::Insert => '+',
            };
            out.push(p);
            out.push_str(&l.text);
            out.push('\n');
        }
    }
    out
}

enum Op {
    Equal(usize, usize, usize),
    Delete(usize, usize),
    Insert(usize, usize),
}

fn push(ops: &mut Vec<Op>, op: Op) {
    match (ops.last_mut(), &op) {
        (Some(Op::Equal(_, _, n)), Op::Equal(_, _, m)) => *n += m,
        (Some(Op::Delete(_, n)), Op::Delete(_, m)) => *n += m,
        (Some(Op::Insert(_, n)), Op::Insert(_, m)) => *n += m,
        _ => ops.push(op),
    }
}

/// Diagonal-indexed vector (k may be negative).
struct V {
    off: isize,
    v: Vec<usize>,
}

impl V {
    fn new(max_d: usize) -> V {
        V {
            off: max_d as isize + 2,
            v: vec![0; 2 * max_d + 5],
        }
    }
    fn get(&self, k: isize) -> usize {
        self.v.get((k + self.off) as usize).copied().unwrap_or(0)
    }
    fn set(&mut self, k: isize, x: usize) {
        if let Some(s) = self.v.get_mut((k + self.off) as usize) {
            *s = x;
        }
    }
}

fn prefix_len(a: &[u32], b: &[u32]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

fn suffix_len(a: &[u32], b: &[u32]) -> usize {
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

#[allow(clippy::too_many_arguments)]
fn conquer(
    a: &[u32],
    mut alo: usize,
    mut ahi: usize,
    b: &[u32],
    mut blo: usize,
    mut bhi: usize,
    vf: &mut V,
    vb: &mut V,
    ops: &mut Vec<Op>,
) {
    let p = prefix_len(&a[alo..ahi], &b[blo..bhi]);
    if p > 0 {
        push(ops, Op::Equal(alo, blo, p));
    }
    alo += p;
    blo += p;
    let s = suffix_len(&a[alo..ahi], &b[blo..bhi]);
    ahi -= s;
    bhi -= s;

    if alo == ahi && blo == bhi {
    } else if blo == bhi {
        push(ops, Op::Delete(alo, ahi - alo));
    } else if alo == ahi {
        push(ops, Op::Insert(blo, bhi - blo));
    } else if let Some((x, y)) = middle_snake(a, alo, ahi, b, blo, bhi, vf, vb)
        && (x, y) != (alo, blo)
        && (x, y) != (ahi, bhi)
    {
        conquer(a, alo, x, b, blo, y, vf, vb, ops);
        conquer(a, x, ahi, b, y, bhi, vf, vb, ops);
    } else {
        push(ops, Op::Delete(alo, ahi - alo));
        push(ops, Op::Insert(blo, bhi - blo));
    }

    if s > 0 {
        push(ops, Op::Equal(ahi, bhi, s));
    }
}

#[allow(clippy::too_many_arguments)]
fn middle_snake(
    a: &[u32],
    alo: usize,
    ahi: usize,
    b: &[u32],
    blo: usize,
    bhi: usize,
    vf: &mut V,
    vb: &mut V,
) -> Option<(usize, usize)> {
    let n = ahi - alo;
    let m = bhi - blo;
    let delta = n as isize - m as isize;
    let odd = delta & 1 == 1;
    vf.set(1, 0);
    vb.set(1, 0);
    let d_max = ((n + m).div_ceil(2) + 1).min(MAX_D);
    for d in 0..d_max as isize {
        let mut k = d;
        while k >= -d {
            let mut x = if k == -d || (k != d && vf.get(k - 1) < vf.get(k + 1)) {
                vf.get(k + 1)
            } else {
                vf.get(k - 1) + 1
            };
            let y = (x as isize - k) as usize;
            let (x0, y0) = (x, y);
            if x < n && y < m {
                x += prefix_len(&a[alo + x..ahi], &b[blo + y..bhi]);
            }
            vf.set(k, x);
            if odd && (k - delta).abs() < d && vf.get(k) + vb.get(-(k - delta)) >= n {
                return Some((alo + x0, blo + y0));
            }
            k -= 2;
        }
        let mut k = d;
        while k >= -d {
            let mut x = if k == -d || (k != d && vb.get(k - 1) < vb.get(k + 1)) {
                vb.get(k + 1)
            } else {
                vb.get(k - 1) + 1
            };
            let mut y = (x as isize - k) as usize;
            if x < n && y < m {
                let adv = suffix_len(&a[alo..alo + n - x], &b[blo..blo + m - y]);
                x += adv;
                y += adv;
            }
            vb.set(k, x);
            if !odd && (k - delta).abs() <= d && vb.get(k) + vf.get(-(k - delta)) >= n {
                return Some((alo + n - x, blo + m - y));
            }
            k -= 2;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(a: &str, d: &[DiffLine]) -> (String, String) {
        let _ = a;
        let old: Vec<&str> = d
            .iter()
            .filter(|l| l.tag != Tag::Insert)
            .map(|l| l.text.as_str())
            .collect();
        let new: Vec<&str> = d
            .iter()
            .filter(|l| l.tag != Tag::Delete)
            .map(|l| l.text.as_str())
            .collect();
        (old.join("\n"), new.join("\n"))
    }

    #[test]
    fn reconstructs_both_sides() {
        let cases = [
            ("", ""),
            ("a", ""),
            ("", "a"),
            ("a\nb\nc", "a\nb\nc"),
            ("a\nb\nc\nd", "a\nx\nc\ny\nd"),
            ("1\n2\n3\n4\n5\n6", "6\n5\n4\n3\n2\n1"),
            ("a\nb\na\nb\na", "b\na\nb"),
            ("x\ny", "y\nx\ny\nx"),
        ];
        for (a, b) in cases {
            let d = line_diff(a, b);
            let (o, n) = apply(a, &d);
            assert_eq!(o, a.lines().collect::<Vec<_>>().join("\n"), "{a:?} {b:?}");
            assert_eq!(n, b.lines().collect::<Vec<_>>().join("\n"), "{a:?} {b:?}");
        }
    }

    #[test]
    fn minimal_for_simple_edit() {
        let d = line_diff("a\nb\nc\nd\ne", "a\nb\nX\nd\ne");
        let edits: Vec<_> = d.iter().filter(|l| l.tag != Tag::Equal).collect();
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[0].tag, Tag::Delete);
        assert_eq!(edits[0].text, "c");
        assert_eq!(edits[1].tag, Tag::Insert);
        assert_eq!(edits[1].text, "X");
    }

    #[test]
    fn pseudo_random_inputs_reconstruct() {
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) as usize
        };
        for _ in 0..200 {
            let la = rnd() % 30;
            let lb = rnd() % 30;
            let a: Vec<String> = (0..la).map(|_| (rnd() % 5).to_string()).collect();
            let b: Vec<String> = (0..lb).map(|_| (rnd() % 5).to_string()).collect();
            let (a, b) = (a.join("\n"), b.join("\n"));
            let d = line_diff(&a, &b);
            let (o, n) = apply(&a, &d);
            assert_eq!(o, a);
            assert_eq!(n, b);
        }
    }

    #[test]
    fn unified_format() {
        let a = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\n";
        let b = "l1\nl2\nl3\nl4\nCHANGED\nl6\nl7\nl8\nl9\nl10\n";
        let u = unified(a, b, "a.cfg", "b.cfg", 2);
        assert_eq!(
            u,
            "--- a.cfg\n+++ b.cfg\n@@ -3,7 +3,8 @@\n l3\n l4\n-l5\n+CHANGED\n l6\n l7\n l8\n l9\n+l10\n"
        );
        let u = unified(a, b, "a.cfg", "b.cfg", 1);
        assert_eq!(
            u,
            "--- a.cfg\n+++ b.cfg\n@@ -4,3 +4,3 @@\n l4\n-l5\n+CHANGED\n l6\n@@ -9,1 +9,2 @@\n l9\n+l10\n"
        );
        assert_eq!(unified(a, a, "x", "y", 3), "");
        assert_eq!(
            unified("", "a\n", "x", "y", 3),
            "--- x\n+++ y\n@@ -0,0 +1,1 @@\n+a\n"
        );
    }
}
