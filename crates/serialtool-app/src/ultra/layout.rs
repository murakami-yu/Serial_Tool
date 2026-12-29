use egui::{Pos2, Rect, Vec2, vec2};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Zone {
    Left,
    Right,
    Top,
    Bottom,
    Swap,
}
impl Zone {
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "放到左侧",
            Self::Right => "放到右侧",
            Self::Top => "放到上方",
            Self::Bottom => "放到下方",
            Self::Swap => "交换位置",
        }
    }
}

// Use identical rectangles for painting and hit testing. Side strips always span
// the whole height, including the two corners of a wide horizontal pane.
pub(super) fn zones(r: Rect) -> [(Zone, Rect); 5] {
    let x = r.width() * 0.3;
    let y = r.height() * 0.3;
    let middle = r.shrink2(vec2(x, 0.));
    [
        (Zone::Left, r.split_left_right_at_fraction(0.3).0),
        (Zone::Right, r.split_left_right_at_fraction(0.7).1),
        (Zone::Top, middle.split_top_bottom_at_fraction(0.3).0),
        (Zone::Bottom, middle.split_top_bottom_at_fraction(0.7).1),
        (Zone::Swap, middle.shrink2(vec2(0., y))),
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(super) enum Tree {
    Leaf(usize),
    Split {
        horizontal: bool,
        ratio: f32,
        first: Box<Tree>,
        second: Box<Tree>,
    },
}
use Tree::{Leaf, Split};

fn pair(horizontal: bool, a: Tree, b: Tree, ratio: f32) -> Tree {
    Split {
        horizontal,
        ratio,
        first: Box::new(a),
        second: Box::new(b),
    }
}
fn row(a: Tree, b: Tree) -> Tree {
    pair(true, a, b, 0.5)
}
fn column(a: Tree, b: Tree) -> Tree {
    pair(false, a, b, 0.5)
}
fn three(horizontal: bool, a: usize, b: usize, c: usize) -> Tree {
    pair(
        horizontal,
        Leaf(a),
        pair(horizontal, Leaf(b), Leaf(c), 0.5),
        1. / 3.,
    )
}
pub(super) fn presets(n: usize) -> Vec<(&'static str, Tree)> {
    match n {
        2 => vec![
            ("左右并排", row(Leaf(0), Leaf(1))),
            ("上下排列", column(Leaf(0), Leaf(1))),
        ],
        3 => vec![
            ("左一右二", row(Leaf(0), column(Leaf(1), Leaf(2)))),
            ("左二右一", row(column(Leaf(0), Leaf(1)), Leaf(2))),
            ("上一下二", column(Leaf(0), row(Leaf(1), Leaf(2)))),
            ("三列", three(true, 0, 1, 2)),
        ],
        _ => vec![
            (
                "四宫格",
                column(row(Leaf(0), Leaf(1)), row(Leaf(2), Leaf(3))),
            ),
            ("左一右三", row(Leaf(0), three(false, 1, 2, 3))),
            ("左三右一", row(three(false, 0, 1, 2), Leaf(3))),
            ("上三下一", column(three(true, 0, 1, 2), Leaf(3))),
        ],
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct WorkspaceLayout {
    pub count: usize,
    pub(super) trees: [Tree; 3],
}
impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            count: 2,
            trees: std::array::from_fn(|i| presets(i + 2).remove(0).1),
        }
    }
}
impl WorkspaceLayout {
    pub fn validate(&mut self) {
        self.count = self.count.clamp(2, 4);
        for (i, tree) in self.trees.iter_mut().enumerate() {
            if !tree.valid(i + 2) {
                *tree = presets(i + 2).remove(0).1;
            }
        }
    }
    pub(super) fn current(&self) -> &Tree {
        &self.trees[self.count - 2]
    }
    pub(super) fn current_mut(&mut self) -> &mut Tree {
        &mut self.trees[self.count - 2]
    }
}

pub(super) const GAP: f32 = 10.;
impl Tree {
    fn valid(&self, count: usize) -> bool {
        fn visit(t: &Tree, seen: &mut [bool]) -> bool {
            match t {
                Leaf(i) => seen
                    .get_mut(*i)
                    .is_some_and(|item| !std::mem::replace(item, true)),
                Split {
                    ratio,
                    first,
                    second,
                    ..
                } => (0.01..=0.99).contains(ratio) && visit(first, seen) && visit(second, seen),
            }
        }
        let mut seen = vec![false; count];
        visit(self, &mut seen) && seen.iter().all(|x| *x)
    }
    fn without(self, id: usize) -> Option<Self> {
        match self {
            Leaf(i) => (i != id).then_some(self),
            Split {
                horizontal,
                ratio,
                first,
                second,
            } => match (first.without(id), second.without(id)) {
                (Some(a), Some(b)) => Some(pair(horizontal, a, b, ratio)),
                (a, b) => a.or(b),
            },
        }
    }
    fn replace(&mut self, f: &impl Fn(usize) -> Self) {
        match self {
            Leaf(i) => *self = f(*i),
            Split { first, second, .. } => {
                first.replace(f);
                second.replace(f);
            }
        }
    }
    pub fn dock(&self, from: usize, to: usize, zone: Zone) -> Self {
        if from == to {
            return self.clone();
        }
        let mut next = self.clone();
        if zone == Zone::Swap {
            next.replace(&|i| {
                Leaf(if i == from {
                    to
                } else if i == to {
                    from
                } else {
                    i
                })
            });
        } else {
            let Some(mut remainder) = next.without(from) else {
                return self.clone();
            };
            remainder.replace(&|i| {
                if i != to {
                    Leaf(i)
                } else {
                    match zone {
                        Zone::Left => row(Leaf(from), Leaf(to)),
                        Zone::Right => row(Leaf(to), Leaf(from)),
                        Zone::Top => column(Leaf(from), Leaf(to)),
                        Zone::Bottom => column(Leaf(to), Leaf(from)),
                        Zone::Swap => unreachable!(),
                    }
                }
            });
            next = remainder;
        }
        if (2..=4).any(|n| self.valid(n) && next.valid(n)) {
            next
        } else {
            self.clone()
        }
    }
    pub fn neighbor(&self, slot: usize) -> Option<(usize, bool)> {
        let Split {
            first,
            second,
            horizontal,
            ..
        } = self
        else {
            return None;
        };
        if let (Leaf(a), Leaf(b)) = (&**first, &**second) {
            if *a == slot {
                return Some((*b, *horizontal));
            }
            if *b == slot {
                return Some((*a, *horizontal));
            }
        }
        first.neighbor(slot).or_else(|| second.neighbor(slot))
    }
    pub fn min_size(&self) -> Vec2 {
        match self {
            Leaf(_) => vec2(324., 226.),
            Split {
                horizontal,
                first,
                second,
                ..
            } => {
                let a = first.min_size();
                let b = second.min_size();
                if *horizontal {
                    vec2(a.x + b.x + GAP, a.y.max(b.y))
                } else {
                    vec2(a.x.max(b.x), a.y + b.y + GAP)
                }
            }
        }
    }
}
pub(super) fn target(
    tiles: &[(usize, Rect)],
    layout: &Tree,
    from: usize,
    start: Pos2,
    pos: Pos2,
) -> Option<(usize, Zone, Rect, bool)> {
    let &(id, r) = tiles.iter().find(|(_, r)| r.contains(pos))?;
    if id != from {
        return zones(r)
            .into_iter()
            .find(|(_, zone)| zone.contains(pos))
            .map(|(z, _)| (id, z, r, false));
    }
    let (other, horizontal) = layout.neighbor(from)?;
    let delta = if horizontal {
        pos.y - start.y
    } else {
        pos.x - start.x
    };
    if delta.abs() < 22. {
        return None;
    }
    let z = if horizontal && r.split_top_bottom_at_fraction(0.3).0.contains(pos) {
        Zone::Top
    } else if horizontal && r.split_top_bottom_at_fraction(0.7).1.contains(pos) {
        Zone::Bottom
    } else if !horizontal && r.split_left_right_at_fraction(0.3).0.contains(pos) {
        Zone::Left
    } else if !horizontal && r.split_left_right_at_fraction(0.7).1.contains(pos) {
        Zone::Right
    } else {
        return None;
    };
    Some((other, z, r, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corners_of_short_wide_panes_restore_original_columns() {
        let original = presets(4).remove(0).1;
        let stacked = original.dock(1, 0, Zone::Top);
        let r = Rect::from_min_size(egui::pos2(0., 160.), vec2(1093., 156.));
        let tiles = [(0, r)];
        for y in [0.01, 0.09, 0.5, 0.95, 0.999] {
            let at = r.min + vec2(r.width() * 0.85, r.height() * y);
            let (to, zone, _, _) = target(&tiles, &stacked, 1, Pos2::ZERO, at).unwrap();
            assert_eq!(zone, Zone::Right);
            assert_eq!(stacked.dock(1, to, zone), original);
        }
        let (_, zone, _, same) = target(&tiles, &stacked, 0, r.center(), r.left_top()).unwrap();
        assert!(same);
        assert_eq!(zone, Zone::Left);
        assert_eq!(stacked.dock(0, 1, zone), original);
    }
    #[test]
    fn every_drop_preserves_each_device_exactly_once() {
        for n in 2..=4 {
            for (_, layout) in presets(n) {
                for a in 0..n {
                    for b in 0..n {
                        for (z, _) in zones(Rect::ZERO) {
                            let moved = layout.dock(a, b, z);
                            assert!(moved.valid(n));
                            if z == Zone::Swap {
                                assert_eq!(moved.dock(a, b, z), layout);
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn invalid_layout_is_replaced_before_drawing() {
        let mut s = WorkspaceLayout {
            count: 100,
            ..Default::default()
        };
        s.trees[2] = row(Leaf(2), Leaf(2));
        s.validate();
        assert!(s.current().valid(4));
    }
}
