//! The split layout of one tab: a binary tree whose leaves are panes.
//!
//! All geometry is in fractions of the tab area, so it does not depend on pixels.

use serde::{Deserialize, Serialize};

pub type PaneId = u64;

/// Share of a split that each side keeps at least.
const MIN_RATIO: f32 = 0.08;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    /// Side by side.
    Horizontal,
    /// On top of each other.
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const FULL: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };

    fn split(self, axis: Axis, ratio: f32) -> (Rect, Rect) {
        match axis {
            Axis::Horizontal => {
                let width = self.width * ratio;
                (
                    Rect { width, ..self },
                    Rect {
                        x: self.x + width,
                        width: self.width - width,
                        ..self
                    },
                )
            }
            Axis::Vertical => {
                let height = self.height * ratio;
                (
                    Rect { height, ..self },
                    Rect {
                        y: self.y + height,
                        height: self.height - height,
                        ..self
                    },
                )
            }
        }
    }
}

/// The line between the two sides of a split.
#[derive(Clone, Debug, PartialEq)]
pub struct Divider {
    /// Which side to take at each split from the root to reach this one.
    pub path: Vec<bool>,
    pub axis: Axis,
    /// The area of the whole split.
    pub area: Rect,
    pub ratio: f32,
}

#[derive(Debug)]
pub enum Tree {
    Pane(PaneId),
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<Tree>,
        second: Box<Tree>,
    },
}

impl Tree {
    /// Two layouts next to each other. The ratio may come from a file.
    pub fn join(axis: Axis, ratio: f32, first: Tree, second: Tree) -> Tree {
        Tree::Split {
            axis,
            ratio: if ratio.is_finite() {
                clamp_ratio(ratio)
            } else {
                0.5
            },
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    pub fn panes(&self) -> Vec<(PaneId, Rect)> {
        let mut result = Vec::new();
        self.collect(Rect::FULL, &mut result);
        result
    }

    fn collect(&self, area: Rect, result: &mut Vec<(PaneId, Rect)>) {
        match self {
            Tree::Pane(id) => result.push((*id, area)),
            Tree::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let (a, b) = area.split(*axis, *ratio);
                first.collect(a, result);
                second.collect(b, result);
            }
        }
    }

    pub fn dividers(&self) -> Vec<Divider> {
        let mut result = Vec::new();
        self.collect_dividers(Rect::FULL, &mut Vec::new(), &mut result);
        result
    }

    fn collect_dividers(&self, area: Rect, path: &mut Vec<bool>, result: &mut Vec<Divider>) {
        if let Tree::Split {
            axis,
            ratio,
            first,
            second,
        } = self
        {
            result.push(Divider {
                path: path.clone(),
                axis: *axis,
                area,
                ratio: *ratio,
            });
            let (a, b) = area.split(*axis, *ratio);
            path.push(false);
            first.collect_dividers(a, path, result);
            path.pop();
            path.push(true);
            second.collect_dividers(b, path, result);
            path.pop();
        }
    }

    pub fn contains(&self, pane: PaneId) -> bool {
        match self {
            Tree::Pane(id) => *id == pane,
            Tree::Split { first, second, .. } => first.contains(pane) || second.contains(pane),
        }
    }

    /// Puts `new` to the right of or below `target`.
    pub fn split(&mut self, target: PaneId, axis: Axis, new: PaneId) -> bool {
        match self {
            Tree::Pane(id) if *id == target => {
                *self = Tree::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(Tree::Pane(target)),
                    second: Box::new(Tree::Pane(new)),
                };
                true
            }
            Tree::Pane(_) => false,
            Tree::Split { first, second, .. } => {
                first.split(target, axis, new) || second.split(target, axis, new)
            }
        }
    }

    /// Removes a pane, its sibling takes the space. `None` when it was the last one.
    pub fn without(self, target: PaneId) -> Option<Tree> {
        match self {
            Tree::Pane(id) if id == target => None,
            Tree::Pane(_) => Some(self),
            Tree::Split {
                axis,
                ratio,
                first,
                second,
            } => match (first.without(target), second.without(target)) {
                (Some(first), Some(second)) => Some(Tree::Split {
                    axis,
                    ratio,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (rest, None) | (None, rest) => rest,
            },
        }
    }

    /// The pane next to `from`, preferring the one that shares the longest edge.
    pub fn neighbor(&self, from: PaneId, direction: Direction) -> Option<PaneId> {
        const TOLERANCE: f32 = 1e-3;
        let panes = self.panes();
        let origin = panes.iter().find(|(id, _)| *id == from)?.1;
        let overlap = |a: f32, a_length: f32, b: f32, b_length: f32| {
            (a + a_length).min(b + b_length) - a.max(b)
        };
        panes
            .into_iter()
            .filter(|(id, _)| *id != from)
            .filter_map(|(id, rect)| {
                let (gap, shared) = match direction {
                    Direction::Left => (
                        origin.x - (rect.x + rect.width),
                        overlap(origin.y, origin.height, rect.y, rect.height),
                    ),
                    Direction::Right => (
                        rect.x - (origin.x + origin.width),
                        overlap(origin.y, origin.height, rect.y, rect.height),
                    ),
                    Direction::Up => (
                        origin.y - (rect.y + rect.height),
                        overlap(origin.x, origin.width, rect.x, rect.width),
                    ),
                    Direction::Down => (
                        rect.y - (origin.y + origin.height),
                        overlap(origin.x, origin.width, rect.x, rect.width),
                    ),
                };
                (gap.abs() < TOLERANCE && shared > TOLERANCE).then_some((id, shared))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// Moves the nearest divider around `pane` on the matching axis.
    pub fn nudge(&mut self, pane: PaneId, direction: Direction, amount: f32) -> bool {
        let Tree::Split {
            axis,
            ratio,
            first,
            second,
        } = self
        else {
            return false;
        };
        if first.nudge(pane, direction, amount) || second.nudge(pane, direction, amount) {
            return true;
        }
        let (wanted, sign) = match direction {
            Direction::Left => (Axis::Horizontal, -1.0),
            Direction::Right => (Axis::Horizontal, 1.0),
            Direction::Up => (Axis::Vertical, -1.0),
            Direction::Down => (Axis::Vertical, 1.0),
        };
        if *axis != wanted || !(first.contains(pane) || second.contains(pane)) {
            return false;
        }
        *ratio = clamp_ratio(*ratio + sign * amount);
        true
    }

    pub fn set_ratio(&mut self, path: &[bool], new_ratio: f32) {
        if let Tree::Split {
            ratio,
            first,
            second,
            ..
        } = self
        {
            match path.split_first() {
                None => *ratio = clamp_ratio(new_ratio),
                Some((false, rest)) => first.set_ratio(rest, new_ratio),
                Some((true, rest)) => second.set_ratio(rest, new_ratio),
            }
        }
    }
}

fn clamp_ratio(ratio: f32) -> f32 {
    ratio.clamp(MIN_RATIO, 1.0 - MIN_RATIO)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 on the left, 2 above 3 on the right.
    fn sample() -> Tree {
        let mut tree = Tree::Pane(1);
        assert!(tree.split(1, Axis::Horizontal, 2));
        assert!(tree.split(2, Axis::Vertical, 3));
        tree
    }

    #[test]
    fn panes_fill_the_area() {
        let panes = sample().panes();
        assert_eq!(
            panes,
            [
                (
                    1,
                    Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 0.5,
                        height: 1.0
                    }
                ),
                (
                    2,
                    Rect {
                        x: 0.5,
                        y: 0.0,
                        width: 0.5,
                        height: 0.5
                    }
                ),
                (
                    3,
                    Rect {
                        x: 0.5,
                        y: 0.5,
                        width: 0.5,
                        height: 0.5
                    }
                ),
            ]
        );
    }

    #[test]
    fn neighbors() {
        let tree = sample();
        assert_eq!(tree.neighbor(2, Direction::Left), Some(1));
        assert_eq!(tree.neighbor(3, Direction::Left), Some(1));
        assert_eq!(tree.neighbor(2, Direction::Down), Some(3));
        assert_eq!(tree.neighbor(3, Direction::Up), Some(2));
        assert_eq!(tree.neighbor(1, Direction::Left), None);
        assert!(matches!(tree.neighbor(1, Direction::Right), Some(2 | 3)));
    }

    #[test]
    fn removing_gives_the_space_to_the_sibling() {
        let tree = sample().without(2).unwrap();
        assert_eq!(
            tree.panes()[1],
            (
                3,
                Rect {
                    x: 0.5,
                    y: 0.0,
                    width: 0.5,
                    height: 1.0
                }
            )
        );
        let tree = tree.without(1).unwrap();
        assert_eq!(tree.panes(), [(3, Rect::FULL)]);
        assert!(tree.without(3).is_none());
    }

    #[test]
    fn removing_an_unknown_pane_changes_nothing() {
        assert_eq!(sample().without(99).unwrap().panes(), sample().panes());
    }

    #[test]
    fn nudge_moves_the_nearest_matching_divider() {
        let mut tree = sample();
        assert!(tree.nudge(3, Direction::Right, 0.1));
        assert!((tree.panes()[0].1.width - 0.6).abs() < 1e-6);
        assert!(tree.nudge(3, Direction::Up, 0.1));
        assert!((tree.panes()[1].1.height - 0.4).abs() < 1e-6);
        assert!(!tree.nudge(1, Direction::Up, 0.1));
    }

    #[test]
    fn ratios_stay_usable() {
        let mut tree = sample();
        tree.set_ratio(&[], 5.0);
        assert_eq!(tree.dividers()[0].ratio, 1.0 - MIN_RATIO);
        tree.set_ratio(&[true], -1.0);
        assert_eq!(tree.dividers()[1].ratio, MIN_RATIO);
        assert_eq!(tree.dividers()[1].path, [true]);
    }
}
