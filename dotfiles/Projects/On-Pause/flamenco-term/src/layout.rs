//! How a tab is divided into panes: a tree of splits.

use crate::anim::{Anim, Curve, Motion};
use std::time::Instant;

pub type Id = u64;

pub use flamenco_ui::render::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Side by side
    Row,
    /// One above the other
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug)]
pub enum Node {
    Leaf(Id),
    Split(Box<Split>),
}

#[derive(Debug)]
pub struct Split {
    pub id: Id,
    pub axis: Axis,
    /// The first kid's share
    ratio: Anim,
    kids: [Node; 2],
    /// The kid on its way out
    closing: Option<usize>,
}

pub struct Divider {
    pub split: Id,
    pub axis: Axis,
    pub line: Rect,
    /// What the split divides
    pub whole: Rect,
}

#[derive(Default)]
pub struct Layout {
    pub panes: Vec<(Id, Rect)>,
    pub dividers: Vec<Divider>,
}

impl Layout {
    pub fn pane(&self, id: Id) -> Option<Rect> {
        self.panes.iter().find(|p| p.0 == id).map(|p| p.1)
    }

    /// The closest pane in a direction, preferring ones straight ahead.
    pub fn neighbor(&self, from: Id, d: Direction) -> Option<Id> {
        let (x, y) = self.pane(from)?.center();
        self.panes
            .iter()
            .filter_map(|(id, r)| {
                let (cx, cy) = r.center();
                let (ahead, aside) = match d {
                    Direction::Left => (x - cx, cy - y),
                    Direction::Right => (cx - x, cy - y),
                    Direction::Up => (y - cy, cx - x),
                    Direction::Down => (cy - y, cx - x),
                };
                (*id != from && ahead > 1.0).then_some((*id, ahead + 2.0 * aside.abs()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }
}

impl Node {
    /// Where everything is at `now`, or with None, where it will come to rest.
    pub fn layout(&self, whole: Rect, gap: f32, now: Option<Instant>) -> Layout {
        let mut out = Layout::default();
        self.place(whole, gap, now, &mut out);
        out
    }

    fn place(&self, r: Rect, gap: f32, now: Option<Instant>, out: &mut Layout) {
        let s = match self {
            Node::Leaf(id) => return out.panes.push((*id, r)),
            Node::Split(s) => s,
        };
        if let (Some(k), None) = (s.closing, now) {
            return s.kids[1 - k].place(r, gap, now, out);
        }
        let ratio = now.map_or(s.ratio.target(), |n| s.ratio.get(n)).clamp(0.0, 1.0);
        let (a, line, b) = match s.axis {
            Axis::Row => {
                let w = ((r.w - gap) * ratio).round();
                (
                    Rect::new(r.x, r.y, w, r.h),
                    Rect::new(r.x + w, r.y, gap, r.h),
                    Rect::new(r.x + w + gap, r.y, (r.w - w - gap).max(0.0), r.h),
                )
            }
            Axis::Column => {
                let h = ((r.h - gap) * ratio).round();
                (
                    Rect::new(r.x, r.y, r.w, h),
                    Rect::new(r.x, r.y + h, r.w, gap),
                    Rect::new(r.x, r.y + h + gap, r.w, (r.h - h - gap).max(0.0)),
                )
            }
        };
        s.kids[0].place(a, gap, now, out);
        out.dividers.push(Divider { split: s.id, axis: s.axis, line, whole: r });
        s.kids[1].place(b, gap, now, out);
    }

    /// The panes that are staying, in order.
    pub fn leaves(&self) -> Vec<Id> {
        match self {
            Node::Leaf(id) => vec![*id],
            Node::Split(s) => (0..2).filter(|k| s.closing != Some(*k)).flat_map(|k| s.kids[k].leaves()).collect(),
        }
    }

    /// Give half of `target`'s space to `new`, which slides in from the far side.
    pub fn split(&mut self, target: Id, new: Id, id: Id, axis: Axis, now: Instant, m: &Motion) -> bool {
        match self {
            Node::Leaf(l) if *l == target => {
                let mut ratio = Anim::new(1.0);
                ratio.go(0.5, now, m.travel(320.0), m.curve(Curve::Decel));
                let kids = [Node::Leaf(target), Node::Leaf(new)];
                *self = Node::Split(Box::new(Split { id, axis, ratio, kids, closing: None }));
                true
            }
            Node::Leaf(_) => false,
            Node::Split(s) => s.kids.iter_mut().any(|k| k.split(target, new, id, axis, now, m)),
        }
    }

    /// Start closing a pane. False if it isn't inside a split.
    pub fn close(&mut self, target: Id, now: Instant, m: &Motion) -> bool {
        let Node::Split(s) = self else { return false };
        for k in 0..2 {
            if matches!(s.kids[k], Node::Leaf(l) if l == target) {
                s.closing = Some(k);
                s.ratio.go(k as f32, now, m.travel(240.0), m.curve(Curve::Standard));
                return true;
            }
        }
        s.kids.iter_mut().any(|k| k.close(target, now, m))
    }

    /// Drop panes that have finished closing (all closing ones with None); gives their ids.
    pub fn prune(&mut self, now: Option<Instant>) -> Vec<Id> {
        let Node::Split(s) = self else { return Vec::new() };
        let mut gone: Vec<Id> = s.kids.iter_mut().flat_map(|k| k.prune(now)).collect();
        if let Some(k) = s.closing.filter(|_| now.is_none_or(|n| !s.ratio.active(n))) {
            gone.extend(s.kids[k].leaves());
            *self = std::mem::replace(&mut s.kids[1 - k], Node::Leaf(0));
        }
        gone
    }

    pub fn moving(&self, now: Instant) -> bool {
        matches!(self, Node::Split(s) if s.closing.is_some() || s.ratio.active(now) || s.kids.iter().any(|k| k.moving(now)))
    }

    /// Put a divider somewhere, as when it's dragged.
    /// Move the nearest divider on this axis that bounds the focused pane.
    pub fn resize(&mut self, focus: Id, direction: Direction) -> bool {
        let Node::Split(s) = self else { return false };
        if s.closing.is_some() {
            return false;
        }
        let Some(child) = s.kids.iter_mut().find(|k| k.leaves().contains(&focus)) else { return false };
        if child.resize(focus, direction) {
            return true;
        }
        use Direction::*;
        let horizontal = matches!(direction, Left | Right);
        if horizontal != (s.axis == Axis::Row) {
            return false;
        }
        let by = if matches!(direction, Left | Up) { -0.05 } else { 0.05 };
        s.ratio = Anim::new((s.ratio.target() + by).clamp(0.1, 0.9));
        true
    }

    pub fn set_ratio(&mut self, id: Id, to: f32) {
        if let Node::Split(s) = self {
            if s.id == id && s.closing.is_none() {
                s.ratio = Anim::new(to.clamp(0.1, 0.9));
            } else {
                s.kids.iter_mut().for_each(|k| k.set_ratio(id, to));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Style;
    use std::time::Duration;

    const M: Motion = Motion { style: Style::Expressive, speed: 1.0 };
    const R: Rect = Rect { x: 0.0, y: 0.0, w: 201.0, h: 101.0 };

    /// 1 | 2 over 3
    fn tree(now: Instant) -> Node {
        let mut n = Node::Leaf(1);
        assert!(n.split(1, 2, 10, Axis::Row, now, &M));
        assert!(n.split(2, 3, 11, Axis::Column, now, &M));
        n
    }

    #[test]
    fn resize_moves_only_the_requested_axis() {
        let mut tree = tree(Instant::now());
        assert!(!tree.resize(1, Direction::Up));
        assert!(tree.resize(3, Direction::Right));
        assert!(tree.resize(3, Direction::Down));
        let l = tree.layout(R, 1.0, None);
        assert_eq!(l.pane(1).unwrap().w, 110.0);
        assert_eq!(l.pane(2).unwrap().h, 55.0);
    }

    #[test]
    fn splits_fill_the_space() {
        let l = tree(Instant::now()).layout(R, 1.0, None);
        assert_eq!(l.pane(1), Some(Rect::new(0.0, 0.0, 100.0, 101.0)));
        assert_eq!(l.pane(2), Some(Rect::new(101.0, 0.0, 100.0, 50.0)));
        assert_eq!(l.pane(3), Some(Rect::new(101.0, 51.0, 100.0, 50.0)));
        assert_eq!(l.neighbor(1, Direction::Right), Some(2));
        assert_eq!(l.neighbor(3, Direction::Up), Some(2));
        assert_eq!(l.neighbor(3, Direction::Left), Some(1));
        assert_eq!(l.neighbor(1, Direction::Left), None);
    }

    #[test]
    fn closing_shrinks_then_drops() {
        let t = Instant::now();
        let later = t + Duration::from_secs(5);
        let mut n = tree(t);
        assert!(n.close(2, later, &M));
        assert_eq!(n.leaves(), [1, 3]);
        assert!(n.prune(Some(later)).is_empty() && n.moving(later));
        assert_eq!(n.layout(R, 1.0, None).pane(3), Some(Rect::new(101.0, 0.0, 100.0, 101.0)));
        assert_eq!(n.prune(Some(later + Duration::from_secs(1))), [2]);
        assert_eq!(n.leaves(), [1, 3]);
        assert!(!n.moving(later + Duration::from_secs(1)));
    }

    #[test]
    fn last_pane_is_the_tabs_business() {
        assert!(!Node::Leaf(1).close(1, Instant::now(), &M));
    }
}
