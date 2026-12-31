//! Split-pane layout tree for one tab.

use crate::profile::SessionProfile;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PaneId(pub u64);

/// `Row` places children side by side; `Col` stacks them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDir {
    Row,
    Col,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

pub const MIN_RATIO: f32 = 0.08;
pub const MAX_RATIO: f32 = 0.92;

// Leaves carry the profile snapshot inline; trees are small, so boxing it
// would only add indirection.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "node", rename_all = "lowercase")]
pub enum PaneNode {
    Leaf {
        pane: PaneId,
        profile: SessionProfile,
    },
    Split {
        dir: SplitDir,
        ratio: f32,
        a: Box<PaneNode>,
        b: Box<PaneNode>,
    },
}

/// A rectangle in fractions of the pane area (0..1 on both axes).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect01 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect01 {
    pub const FULL: Rect01 = Rect01 {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    fn split(self, dir: SplitDir, ratio: f32) -> (Rect01, Rect01) {
        match dir {
            SplitDir::Row => {
                let w1 = self.w * ratio;
                (
                    Rect01 { w: w1, ..self },
                    Rect01 {
                        x: self.x + w1,
                        w: self.w - w1,
                        ..self
                    },
                )
            }
            SplitDir::Col => {
                let h1 = self.h * ratio;
                (
                    Rect01 { h: h1, ..self },
                    Rect01 {
                        y: self.y + h1,
                        h: self.h - h1,
                        ..self
                    },
                )
            }
        }
    }
}

/// A divider between the two children of a split, for drawing and dragging.
#[derive(Debug, Clone, PartialEq)]
pub struct Divider {
    /// Path from the root: `false` = child `a`, `true` = child `b`.
    pub path: Vec<bool>,
    pub dir: SplitDir,
    /// The area covered by the whole split.
    pub region: Rect01,
    pub ratio: f32,
}

impl PaneNode {
    /// Split the leaf `target` in `dir`, ratio 0.5. The new pane goes second
    /// (right/bottom) unless `fresh_first`. Returns false if `target` is absent.
    pub fn split(
        &mut self,
        target: PaneId,
        dir: SplitDir,
        new: PaneId,
        profile: SessionProfile,
        fresh_first: bool,
    ) -> bool {
        match self {
            PaneNode::Leaf { pane, .. } if *pane == target => {
                let old = std::mem::replace(
                    self,
                    PaneNode::Leaf {
                        pane: PaneId(0),
                        profile: profile.clone(),
                    },
                );
                let fresh = PaneNode::Leaf { pane: new, profile };
                let (a, b) = if fresh_first {
                    (fresh, old)
                } else {
                    (old, fresh)
                };
                *self = PaneNode::Split {
                    dir,
                    ratio: 0.5,
                    a: Box::new(a),
                    b: Box::new(b),
                };
                true
            }
            PaneNode::Leaf { .. } => false,
            PaneNode::Split { a, b, .. } => {
                a.split(target, dir, new, profile.clone(), fresh_first)
                    || b.split(target, dir, new, profile, fresh_first)
            }
        }
    }

    /// Remove `target`; its sibling takes over the space. `None` if the tree is now empty.
    pub fn remove(self, target: PaneId) -> Option<PaneNode> {
        match self {
            PaneNode::Leaf { pane, .. } if pane == target => None,
            leaf @ PaneNode::Leaf { .. } => Some(leaf),
            PaneNode::Split { dir, ratio, a, b } => match (a.remove(target), b.remove(target)) {
                (Some(a), Some(b)) => Some(PaneNode::Split {
                    dir,
                    ratio,
                    a: Box::new(a),
                    b: Box::new(b),
                }),
                (Some(x), None) | (None, Some(x)) => Some(x),
                (None, None) => None,
            },
        }
    }

    pub fn leaves(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.walk(&mut |p, _| out.push(p));
        out
    }

    pub fn contains(&self, target: PaneId) -> bool {
        self.profile(target).is_some()
    }

    pub fn profile(&self, target: PaneId) -> Option<&SessionProfile> {
        match self {
            PaneNode::Leaf { pane, profile } => (*pane == target).then_some(profile),
            PaneNode::Split { a, b, .. } => a.profile(target).or_else(|| b.profile(target)),
        }
    }

    fn walk(&self, f: &mut impl FnMut(PaneId, &SessionProfile)) {
        match self {
            PaneNode::Leaf { pane, profile } => f(*pane, profile),
            PaneNode::Split { a, b, .. } => {
                a.walk(f);
                b.walk(f);
            }
        }
    }

    /// Fractional rectangle of every leaf, in tree order.
    pub fn rects(&self, area: Rect01) -> Vec<(PaneId, Rect01)> {
        let mut out = Vec::new();
        self.rects_into(area, &mut out);
        out
    }

    fn rects_into(&self, area: Rect01, out: &mut Vec<(PaneId, Rect01)>) {
        match self {
            PaneNode::Leaf { pane, .. } => out.push((*pane, area)),
            PaneNode::Split { dir, ratio, a, b } => {
                let (ra, rb) = area.split(*dir, *ratio);
                a.rects_into(ra, out);
                b.rects_into(rb, out);
            }
        }
    }

    pub fn dividers(&self, area: Rect01) -> Vec<Divider> {
        let mut out = Vec::new();
        self.dividers_into(area, &mut Vec::new(), &mut out);
        out
    }

    fn dividers_into(&self, area: Rect01, path: &mut Vec<bool>, out: &mut Vec<Divider>) {
        if let PaneNode::Split { dir, ratio, a, b } = self {
            out.push(Divider {
                path: path.clone(),
                dir: *dir,
                region: area,
                ratio: *ratio,
            });
            let (ra, rb) = area.split(*dir, *ratio);
            path.push(false);
            a.dividers_into(ra, path, out);
            path.pop();
            path.push(true);
            b.dividers_into(rb, path, out);
            path.pop();
        }
    }

    /// Set the ratio of the split at `path`, clamped to [0.08, 0.92].
    pub fn set_ratio(&mut self, path: &[bool], ratio: f32) {
        if let PaneNode::Split { ratio: r, a, b, .. } = self {
            match path.split_first() {
                None => *r = ratio.clamp(MIN_RATIO, MAX_RATIO),
                Some((false, rest)) => a.set_ratio(rest, ratio),
                Some((true, rest)) => b.set_ratio(rest, ratio),
            }
        }
    }

    /// Visit every leaf's pane id mutably, in tree order.
    pub fn for_each_pane_mut(&mut self, f: &mut impl FnMut(&mut PaneId)) {
        match self {
            PaneNode::Leaf { pane, .. } => f(pane),
            PaneNode::Split { a, b, .. } => {
                a.for_each_pane_mut(f);
                b.for_each_pane_mut(f);
            }
        }
    }

    /// Trade the places of two panes; the splits keep their shape.
    pub fn swap(&mut self, x: PaneId, y: PaneId) -> bool {
        let (Some(px), Some(py)) = (self.profile(x).cloned(), self.profile(y).cloned()) else {
            return false;
        };
        self.for_each_leaf_mut(&mut |pane, profile| {
            if *pane == x {
                (*pane, *profile) = (y, py.clone());
            } else if *pane == y {
                (*pane, *profile) = (x, px.clone());
            }
        });
        true
    }

    /// Take `pane` out of its place and split `target` with it in `dir`
    /// (before `target` when `first`). False when either is missing.
    pub fn move_beside(
        &mut self,
        pane: PaneId,
        target: PaneId,
        dir: SplitDir,
        first: bool,
    ) -> bool {
        if pane == target || !self.contains(target) {
            return false;
        }
        let Some(profile) = self.profile(pane).cloned() else {
            return false;
        };
        let Some(mut rest) = self.clone().remove(pane) else {
            return false;
        };
        if !rest.split(target, dir, pane, profile, first) {
            return false;
        }
        *self = rest;
        true
    }

    fn for_each_leaf_mut(&mut self, f: &mut impl FnMut(&mut PaneId, &mut SessionProfile)) {
        match self {
            PaneNode::Leaf { pane, profile } => f(pane, profile),
            PaneNode::Split { a, b, .. } => {
                a.for_each_leaf_mut(f);
                b.for_each_leaf_mut(f);
            }
        }
    }

    /// Replace the profile of a leaf (e.g. after the saved profile is edited).
    pub fn set_profile(&mut self, target: PaneId, new: SessionProfile) -> bool {
        match self {
            PaneNode::Leaf { pane, profile } if *pane == target => {
                *profile = new;
                true
            }
            PaneNode::Leaf { .. } => false,
            PaneNode::Split { a, b, .. } => {
                a.set_profile(target, new.clone()) || b.set_profile(target, new)
            }
        }
    }
}

const EPS: f32 = 1e-4;

/// The pane next to `from` in `dir` (baseline §9.6): among panes on that side
/// that overlap `from` on the perpendicular axis, the smallest gap wins, then
/// the largest overlap.
pub fn neighbour(rects: &[(PaneId, Rect01)], from: PaneId, dir: Direction) -> Option<PaneId> {
    let (_, cur) = rects.iter().find(|(p, _)| *p == from)?;
    let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| a1.min(b1) - a0.max(b0);
    let mut best: Option<(f32, f32, PaneId)> = None;
    for (id, r) in rects {
        if *id == from {
            continue;
        }
        let (gap, ov) = match dir {
            Direction::Right => (
                r.x - (cur.x + cur.w),
                overlap(cur.y, cur.y + cur.h, r.y, r.y + r.h),
            ),
            Direction::Left => (
                cur.x - (r.x + r.w),
                overlap(cur.y, cur.y + cur.h, r.y, r.y + r.h),
            ),
            Direction::Down => (
                r.y - (cur.y + cur.h),
                overlap(cur.x, cur.x + cur.w, r.x, r.x + r.w),
            ),
            Direction::Up => (
                cur.y - (r.y + r.h),
                overlap(cur.x, cur.x + cur.w, r.x, r.x + r.w),
            ),
        };
        if gap < -EPS || ov <= EPS {
            continue;
        }
        let better = match best {
            None => true,
            Some((bg, bo, _)) => gap < bg - EPS || ((gap - bg).abs() <= EPS && ov > bo),
        };
        if better {
            best = Some((gap, ov, *id));
        }
    }
    best.map(|(_, _, id)| id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::SessionProfile;

    fn leaf(id: u64) -> PaneNode {
        PaneNode::Leaf {
            pane: PaneId(id),
            profile: SessionProfile::local_default(),
        }
    }
    fn ids(n: &PaneNode) -> Vec<u64> {
        n.leaves().into_iter().map(|p| p.0).collect()
    }

    /// 1 | (2 over 3), each pane named after its id.
    fn three() -> PaneNode {
        let named = |n: u64| SessionProfile {
            name: format!("s{n}"),
            ..SessionProfile::local_default()
        };
        let mut root = PaneNode::Leaf {
            pane: PaneId(1),
            profile: named(1),
        };
        root.split(PaneId(1), SplitDir::Row, PaneId(2), named(2), false);
        root.split(PaneId(2), SplitDir::Col, PaneId(3), named(3), false);
        root
    }

    #[test]
    fn swap_moves_panes_with_their_sessions() {
        let mut root = three();
        assert!(root.swap(PaneId(1), PaneId(3)));
        assert_eq!(ids(&root), vec![3, 2, 1]);
        assert_eq!(root.profile(PaneId(1)).unwrap().name, "s1");
        assert_eq!(root.profile(PaneId(3)).unwrap().name, "s3");
        let before = root.clone();
        assert!(!root.swap(PaneId(1), PaneId(9)));
        assert_eq!(root, before);
    }

    #[test]
    fn move_beside_takes_the_pane_out_and_splits_the_target() {
        let mut root = three();
        assert!(root.move_beside(PaneId(3), PaneId(1), SplitDir::Col, true));
        assert_eq!(ids(&root), vec![3, 1, 2]);
        assert_eq!(root.profile(PaneId(3)).unwrap().name, "s3");
        let before = root.clone();
        assert!(!root.move_beside(PaneId(3), PaneId(3), SplitDir::Row, false));
        assert!(!root.move_beside(PaneId(9), PaneId(1), SplitDir::Row, false));
        assert!(!root.move_beside(PaneId(1), PaneId(9), SplitDir::Row, false));
        assert_eq!(root, before, "a refused move changes nothing");
        let mut one = leaf(1);
        assert!(!one.move_beside(PaneId(1), PaneId(1), SplitDir::Row, false));
    }

    #[test]
    fn split_right_puts_new_second() {
        let mut root = leaf(1);
        assert!(root.split(
            PaneId(1),
            SplitDir::Row,
            PaneId(2),
            SessionProfile::local_default(),
            false
        ));
        assert_eq!(ids(&root), vec![1, 2]);
        match &root {
            PaneNode::Split { ratio, dir, .. } => {
                assert_eq!(*ratio, 0.5);
                assert_eq!(*dir, SplitDir::Row);
            }
            _ => panic!("expected split"),
        }
    }

    #[test]
    fn split_fresh_first_puts_new_first() {
        let mut root = leaf(1);
        root.split(
            PaneId(1),
            SplitDir::Col,
            PaneId(2),
            SessionProfile::local_default(),
            true,
        );
        assert_eq!(ids(&root), vec![2, 1]);
    }

    #[test]
    fn split_unknown_target_returns_false() {
        let mut root = leaf(1);
        assert!(!root.split(
            PaneId(9),
            SplitDir::Row,
            PaneId(2),
            SessionProfile::local_default(),
            false
        ));
        assert_eq!(ids(&root), vec![1]);
    }

    #[test]
    fn remove_collapses_to_sibling() {
        let mut root = leaf(1);
        root.split(
            PaneId(1),
            SplitDir::Row,
            PaneId(2),
            SessionProfile::local_default(),
            false,
        );
        let root = root.remove(PaneId(2)).expect("sibling remains");
        assert!(matches!(
            root,
            PaneNode::Leaf {
                pane: PaneId(1),
                ..
            }
        ));
    }

    #[test]
    fn remove_nested_keeps_structure() {
        let mut root = leaf(1);
        root.split(
            PaneId(1),
            SplitDir::Row,
            PaneId(2),
            SessionProfile::local_default(),
            false,
        );
        root.split(
            PaneId(2),
            SplitDir::Col,
            PaneId(3),
            SessionProfile::local_default(),
            false,
        );
        let root = root.remove(PaneId(1)).unwrap();
        assert_eq!(ids(&root), vec![2, 3]);
    }

    #[test]
    fn remove_last_returns_none() {
        assert!(leaf(1).remove(PaneId(1)).is_none());
    }

    #[test]
    fn rects_row_split_halves() {
        let mut root = leaf(1);
        root.split(
            PaneId(1),
            SplitDir::Row,
            PaneId(2),
            SessionProfile::local_default(),
            false,
        );
        let r = root.rects(Rect01::FULL);
        assert_eq!(
            r[0],
            (
                PaneId(1),
                Rect01 {
                    x: 0.0,
                    y: 0.0,
                    w: 0.5,
                    h: 1.0
                }
            )
        );
        assert_eq!(
            r[1],
            (
                PaneId(2),
                Rect01 {
                    x: 0.5,
                    y: 0.0,
                    w: 0.5,
                    h: 1.0
                }
            )
        );
    }

    #[test]
    fn set_ratio_clamps() {
        let mut root = leaf(1);
        root.split(
            PaneId(1),
            SplitDir::Row,
            PaneId(2),
            SessionProfile::local_default(),
            false,
        );
        root.set_ratio(&[], 0.99);
        assert!(matches!(root, PaneNode::Split { ratio, .. } if (ratio - 0.92).abs() < 1e-6));
        root.set_ratio(&[], 0.0);
        assert!(matches!(root, PaneNode::Split { ratio, .. } if (ratio - 0.08).abs() < 1e-6));
    }

    fn grid() -> PaneNode {
        // 1 | 2
        // --+--
        // 3 | 4
        let mut root = leaf(1);
        root.split(
            PaneId(1),
            SplitDir::Col,
            PaneId(3),
            SessionProfile::local_default(),
            false,
        );
        root.split(
            PaneId(1),
            SplitDir::Row,
            PaneId(2),
            SessionProfile::local_default(),
            false,
        );
        root.split(
            PaneId(3),
            SplitDir::Row,
            PaneId(4),
            SessionProfile::local_default(),
            false,
        );
        root
    }

    #[test]
    fn neighbour_right_and_none() {
        let rects = grid().rects(Rect01::FULL);
        assert_eq!(
            neighbour(&rects, PaneId(1), Direction::Right),
            Some(PaneId(2))
        );
        assert_eq!(
            neighbour(&rects, PaneId(1), Direction::Down),
            Some(PaneId(3))
        );
        assert_eq!(neighbour(&rects, PaneId(4), Direction::Up), Some(PaneId(2)));
        assert_eq!(neighbour(&rects, PaneId(1), Direction::Left), None);
    }

    #[test]
    fn contains_and_profile_lookup() {
        let root = grid();
        assert!(root.contains(PaneId(4)));
        assert!(!root.contains(PaneId(5)));
        assert!(root.profile(PaneId(3)).is_some());
    }
}
