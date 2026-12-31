//! Auto-arrange groups: a group that keeps its members arranged inside a
//! frame on the mat.
//!
//! The value lives on the group ([`crate::nodes::GroupNode::auto_arrange`]).
//! It holds the frame, the settings and what the last arrange worked out:
//! which members it turned and which do not fit. The engine
//! does the arranging; this module only keeps the value, its choices,
//! ranges and defaults.

use std::ops::RangeInclusive;

use kurbo::Rect;
use serde::{Deserialize, Serialize};

use crate::document::ObjectId;

/// The spacing between members and to the frame, mm.
pub const SPACING_MM: RangeInclusive<f64> = 0.0..=100.0;
/// The spacing of a new Auto-arrange group, mm.
pub const DEFAULT_SPACING_MM: f64 = 5.0;
/// The smallest width and height of a frame, mm.
pub const MIN_FRAME_MM: f64 = 1.0;
/// How far from the mat grid's 0,0 a frame's top-left may lie, mm (1 km,
/// the limit of every position).
pub const MAX_FRAME_POS_MM: f64 = 1e6;

/// How the members fill the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// As many as fit, as close as the spacing allows.
    #[default]
    Pack,
    /// Rows and columns of equal cells.
    Grid,
}

impl Layout {
    /// The key in files and commands.
    pub fn key(self) -> &'static str {
        match self {
            Self::Pack => "pack",
            Self::Grid => "grid",
        }
    }

    /// The name people see.
    pub fn label(self) -> &'static str {
        match self {
            Self::Pack => "Pack tight",
            Self::Grid => "Grid",
        }
    }
}

/// What objects are packed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// Their boxes.
    #[default]
    Boxes,
    /// Their real shapes, where that is better than by their boxes.
    Shapes,
}

impl Fit {
    /// The key in files and commands.
    pub fn key(self) -> &'static str {
        match self {
            Self::Boxes => "boxes",
            Self::Shapes => "shapes",
        }
    }

    /// The name people see.
    pub fn label(self) -> &'static str {
        match self {
            Self::Boxes => "By boxes",
            Self::Shapes => "By shape",
        }
    }
}

/// Why a packing that was asked for by shape is the one by boxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhyBoxes {
    /// By shape is not shorter and leaves as many over, or more.
    NotBetter,
    /// There are so many pieces that the work allowed ended before all of them
    /// were packed once.
    TooMuchWork,
    /// Somebody stopped it.
    Stopped,
    /// The design is flipped as a whole when it is cut, so it goes to one
    /// place without earlier cuts.
    AsOne,
    /// More of its objects would come too near to an earlier cut than by
    /// boxes.
    NearEarlierCuts,
    /// Only its weeding lines would.
    WeedingNearEarlierCuts,
}

impl WhyBoxes {
    pub const ALL: [Self; 6] = [
        Self::NotBetter,
        Self::TooMuchWork,
        Self::Stopped,
        Self::AsOne,
        Self::NearEarlierCuts,
        Self::WeedingNearEarlierCuts,
    ];

    /// The one that [`WhyBoxes::said`] says as `text`.
    pub fn of_said(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|why| why.said() == text)
    }

    /// For an answer: a sentence.
    pub fn said(self) -> &'static str {
        match self {
            Self::NotBetter => "By shape saved nothing here, so I kept the result by boxes.",
            Self::TooMuchWork => {
                "There are too many shapes to pack them by shape, so I packed them by boxes. Fewer at once may work."
            }
            Self::Stopped => "Packing by shape was stopped, so I kept the result by boxes.",
            Self::AsOne => {
                "Whole layout mirrors the design as one, so next to earlier cuts I pack it by boxes."
            }
            Self::NearEarlierCuts => {
                "By shape the design would come too near to an earlier cut, so I kept the result by boxes."
            }
            Self::WeedingNearEarlierCuts => {
                "By shape the weeding lines would come too near to an earlier cut, so I kept the result by boxes."
            }
        }
    }
}

/// Where each row sits across the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Across {
    #[default]
    Left,
    Centre,
    Right,
    /// From edge to edge with equal gaps.
    Spread,
}

impl Across {
    /// The key in files and commands.
    pub fn key(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Centre => "centre",
            Self::Right => "right",
            Self::Spread => "spread",
        }
    }

    /// The name people see.
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Centre => "Centre",
            Self::Right => "Right",
            Self::Spread => "Spread",
        }
    }
}

/// Where the rows sit down the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Down {
    #[default]
    Top,
    Middle,
    Bottom,
    /// From the top edge to the bottom edge with equal gaps.
    Spread,
}

impl Down {
    /// The key in files and commands.
    pub fn key(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Middle => "middle",
            Self::Bottom => "bottom",
            Self::Spread => "spread",
        }
    }

    /// The name people see.
    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Middle => "Middle",
            Self::Bottom => "Bottom",
            Self::Spread => "Spread",
        }
    }
}

/// The most units an Auto-copy group holds, the source included.
pub const MAX_AUTO_COPIES: u32 = 500;

/// What makes a group an Auto-copy group: the unit it copies and how many
/// units it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoCopies {
    /// The unit the group copies: a direct child, an object or a nested
    /// group.
    pub source: ObjectId,
    /// How many units the group holds, the source included, from 1 to
    /// [`MAX_AUTO_COPIES`]. `None` means as many as fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

/// The Auto-arrange value of a group: its frame, its settings and what the
/// last arrange worked out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoArrange {
    /// The frame on the mat, mm.
    pub frame: Rect,
    pub layout: Layout,
    pub across: Across,
    pub down: Down,
    pub spacing_mm: f64,
    pub allow_turning: bool,
    pub around_others: bool,
    /// The units (objects or nested groups, children of the group) the group turned by 90 degrees.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turned: Vec<ObjectId>,
    /// The units it turned by 180 degrees, which only By shape does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turned_180: Vec<ObjectId>,
    /// The units it turned by 270 degrees, which only By shape does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turned_270: Vec<ObjectId>,
    /// The units that do not fit, worked out at every arrange.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overflow: Vec<ObjectId>,
    /// Set for an Auto-copy group: the group fills its frame with linked
    /// copies of one unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copies: Option<AutoCopies>,
    /// What Pack tight packs by. New in 0.6.0: older projects are by boxes. An
    /// Auto-copy group is always by boxes.
    #[serde(default, skip_serializing_if = "is_boxes")]
    pub fit: Fit,
    /// Why the last arrange was by boxes although `fit` asks for shapes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_boxes: Option<WhyBoxes>,
    /// How large the group was when packing it by shape was too much work. It
    /// is by boxes until it is smaller ([`GroupSize::is_smaller_than`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub too_much: Option<GroupSize>,
}

/// What makes packing a group by shape more or less work.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GroupSize {
    /// The visible objects in it.
    pub objects: usize,
    /// The lines and curves of them and of what lies near the frame.
    pub lines: usize,
    /// Width and height of every unit, added up, mm.
    pub sides_mm: f64,
    pub spacing_mm: f64,
    /// Its objects may turn, so there is more to try.
    #[serde(default)]
    pub turning: bool,
    /// The width of the frame, mm: a wider one is filled in fewer rows.
    #[serde(default)]
    pub width_mm: f64,
    /// The limit of work it was too much for.
    #[serde(default)]
    pub limit: u64,
}

impl GroupSize {
    /// True when there is less to do than for `was` in anything, or more may be
    /// done. Less than 0.01 mm of the sides or of the frame is only rounding.
    pub fn is_smaller_than(&self, was: &Self) -> bool {
        self.objects < was.objects
            || self.lines < was.lines
            || self.sides_mm < was.sides_mm - 0.01
            || self.spacing_mm < was.spacing_mm
            || (was.turning && !self.turning)
            || self.width_mm > was.width_mm + 0.01
            || self.limit > was.limit
    }
}

fn is_boxes(fit: &Fit) -> bool {
    *fit == Fit::Boxes
}

impl AutoArrange {
    /// A new Auto-arrange value for `frame`: Pack tight, Left, Top, the
    /// default spacing, turning allowed, around other objects, nothing
    /// turned and nothing left over yet, no copies.
    pub fn new(frame: Rect) -> Self {
        Self {
            frame,
            layout: Layout::default(),
            across: Across::default(),
            down: Down::default(),
            spacing_mm: DEFAULT_SPACING_MM,
            allow_turning: true,
            around_others: true,
            turned: Vec::new(),
            turned_180: Vec::new(),
            turned_270: Vec::new(),
            overflow: Vec::new(),
            copies: None,
            fit: Fit::default(),
            why_boxes: None,
            too_much: None,
        }
    }

    /// True when it packs by shape: only Pack tight does, and no Auto-copy
    /// group.
    pub fn by_shape(&self) -> bool {
        self.fit == Fit::Shapes && self.layout == Layout::Pack && self.copies.is_none()
    }

    /// By how many degrees clockwise the group turned `unit`: 0, 90, 180 or
    /// 270.
    pub fn turn_of(&self, unit: ObjectId) -> f64 {
        if self.turned.contains(&unit) {
            90.0
        } else if self.turned_180.contains(&unit) {
            180.0
        } else if self.turned_270.contains(&unit) {
            270.0
        } else {
            0.0
        }
    }

    /// Notes that the group turned `unit` by `deg` (see [`Self::turn_of`]).
    pub fn set_turn(&mut self, unit: ObjectId, deg: f64) {
        self.keep_turned(|u| *u != unit);
        if deg == 90.0 {
            self.turned.push(unit);
        } else if deg == 180.0 {
            self.turned_180.push(unit);
        } else if deg == 270.0 {
            self.turned_270.push(unit);
        }
    }

    /// Forgets the turn of every unit that `keep` says no to.
    pub fn keep_turned(&mut self, keep: impl Fn(&ObjectId) -> bool) {
        for list in [&mut self.turned, &mut self.turned_180, &mut self.turned_270] {
            list.retain(&keep);
        }
    }

    /// True when the group turned some unit.
    pub fn has_turned(&self) -> bool {
        !(self.turned.is_empty() && self.turned_180.is_empty() && self.turned_270.is_empty())
    }

    /// The value for a copy of the group whose units `copy_of` names. One
    /// without a copy is left out.
    pub fn for_copies(&self, copy_of: impl Fn(ObjectId) -> Option<ObjectId>) -> Self {
        let named = |ids: &[ObjectId]| ids.iter().filter_map(|id| copy_of(*id)).collect();
        Self {
            turned: named(&self.turned),
            turned_180: named(&self.turned_180),
            turned_270: named(&self.turned_270),
            overflow: named(&self.overflow),
            copies: self.copies.map(|c| AutoCopies {
                source: copy_of(c.source).unwrap_or(c.source),
                ..c
            }),
            ..self.clone()
        }
    }

    /// True when the value can be used: the frame is finite, at least
    /// [`MIN_FRAME_MM`] wide and high, its top-left within
    /// [`MAX_FRAME_POS_MM`] of 0,0, the spacing is finite and in
    /// [`SPACING_MM`], and a set copy count is from 1 to
    /// [`MAX_AUTO_COPIES`]. A project file with anything else is damaged.
    pub fn is_valid(&self) -> bool {
        let f = self.frame;
        [f.x0, f.y0, f.x1, f.y1].iter().all(|v| v.is_finite())
            && f.x0.abs() <= MAX_FRAME_POS_MM
            && f.y0.abs() <= MAX_FRAME_POS_MM
            && f.width() >= MIN_FRAME_MM
            && f.height() >= MIN_FRAME_MM
            && self.spacing_mm.is_finite()
            && SPACING_MM.contains(&self.spacing_mm)
            && self
                .copies
                .is_none_or(|c| c.count.is_none_or(|n| (1..=MAX_AUTO_COPIES).contains(&n)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new one does not compile here before it is in `ALL`, and none is said
    /// like another.
    #[test]
    fn every_reason_is_in_all_and_is_found_by_its_sentence() {
        for (n, why) in WhyBoxes::ALL.into_iter().enumerate() {
            let place = match why {
                WhyBoxes::NotBetter => 0,
                WhyBoxes::TooMuchWork => 1,
                WhyBoxes::Stopped => 2,
                WhyBoxes::AsOne => 3,
                WhyBoxes::NearEarlierCuts => 4,
                WhyBoxes::WeedingNearEarlierCuts => 5,
            };
            assert_eq!(place, n);
            assert_eq!(WhyBoxes::of_said(why.said()), Some(why));
        }
        assert_eq!(WhyBoxes::ALL.len(), 6);
    }

    #[test]
    fn a_new_auto_arrange_has_the_spec_defaults() {
        let a = AutoArrange::new(Rect::new(0.0, 0.0, 100.0, 50.0));
        assert_eq!(
            (a.layout, a.across, a.down),
            (Layout::Pack, Across::Left, Down::Top)
        );
        assert_eq!(a.spacing_mm, 5.0);
        assert!(a.allow_turning && a.around_others);
        assert!(a.turned.is_empty() && a.overflow.is_empty());
    }

    #[test]
    fn a_value_is_valid_only_with_a_usable_frame_and_spacing() {
        let ok = AutoArrange::new(Rect::new(10.0, 20.0, 110.0, 70.0));
        assert!(ok.is_valid());
        let with = |frame: Rect, spacing_mm: f64| AutoArrange {
            frame,
            spacing_mm,
            ..ok.clone()
        };
        assert!(with(Rect::new(0.0, 0.0, 1.0, 1.0), 0.0).is_valid());
        assert!(with(Rect::new(0.0, 0.0, 1.0, 1.0), 100.0).is_valid());
        assert!(!with(Rect::new(0.0, 0.0, 0.5, 10.0), 5.0).is_valid());
        assert!(!with(Rect::new(0.0, 0.0, 10.0, 0.0), 5.0).is_valid());
        assert!(!with(Rect::new(f64::NAN, 0.0, 10.0, 10.0), 5.0).is_valid());
        assert!(!with(Rect::new(0.0, 0.0, f64::INFINITY, 10.0), 5.0).is_valid());
        assert!(!with(Rect::new(2e6, 0.0, 2e6 + 10.0, 10.0), 5.0).is_valid());
        assert!(!with(Rect::new(0.0, -2e6, 10.0, -2e6 + 10.0), 5.0).is_valid());
        assert!(!with(Rect::new(0.0, 0.0, 10.0, 10.0), f64::NAN).is_valid());
        assert!(!with(Rect::new(0.0, 0.0, 10.0, 10.0), 100.5).is_valid());
        assert!(!with(Rect::new(0.0, 0.0, 10.0, 10.0), -1.0).is_valid());
    }

    /// As 0.5.0 wrote it, and as it is written by shape without the size.
    #[test]
    fn a_value_without_the_newer_fields_loads() {
        let old = r#"{"frame":{"x0":1.0,"y0":2.0,"x1":31.0,"y1":42.0},"layout":"pack","across":"left","down":"top","spacing_mm":5.0,"allow_turning":true,"around_others":true,"turned":[3]}"#;
        let a: AutoArrange = serde_json::from_str(old).unwrap();
        assert_eq!((a.fit, a.why_boxes, a.too_much), (Fit::Boxes, None, None));
        assert_eq!(serde_json::to_string(&a).unwrap(), old);
        let mut v: serde_json::Value = serde_json::from_str(old).unwrap();
        v["fit"] = "shapes".into();
        v["why_boxes"] = "too_much_work".into();
        let a: AutoArrange = serde_json::from_value(v).unwrap();
        assert_eq!((a.fit, a.too_much), (Fit::Shapes, None));
    }

    #[test]
    fn a_group_is_smaller_when_it_is_less_in_anything() {
        let was = GroupSize {
            objects: 3,
            lines: 12,
            sides_mm: 100.0,
            spacing_mm: 2.0,
            turning: true,
            width_mm: 80.0,
            limit: 40,
        };
        let more = GroupSize {
            objects: 4,
            lines: 20,
            sides_mm: 100.0 - 1e-9,
            spacing_mm: 2.0,
            turning: true,
            width_mm: 80.0 + 1e-9,
            limit: 40,
        };
        assert!(!was.is_smaller_than(&was) && !more.is_smaller_than(&was));
        for less in [
            GroupSize { objects: 2, ..more },
            GroupSize { lines: 11, ..more },
            GroupSize {
                sides_mm: 99.0,
                ..more
            },
            GroupSize {
                spacing_mm: 1.9,
                ..more
            },
            GroupSize {
                turning: false,
                ..more
            },
            GroupSize {
                width_mm: 80.1,
                ..more
            },
            // A later FlatCraft may do more.
            GroupSize { limit: 41, ..more },
        ] {
            assert!(less.is_smaller_than(&was), "{less:?}");
        }
        // One that does not say its limit is tried again.
        let old = r#"{"objects":3,"lines":12,"sides_mm":100.0,"spacing_mm":2.0}"#;
        assert!(more.is_smaller_than(&serde_json::from_str(old).unwrap()));
    }

    #[test]
    fn keys_round_trip_through_json() {
        let a = AutoArrange {
            layout: Layout::Grid,
            across: Across::Centre,
            down: Down::Spread,
            ..AutoArrange::new(Rect::new(1.0, 2.0, 3.0, 4.0))
        };
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v["layout"], "grid");
        assert_eq!(v["across"], "centre");
        assert_eq!(v["down"], "spread");
        assert!(v.get("turned").is_none());
        assert_eq!(serde_json::from_value::<AutoArrange>(v).unwrap(), a);
    }

    #[test]
    fn by_shape_and_its_turns_round_trip_and_boxes_say_nothing() {
        let boxes = AutoArrange::new(Rect::new(1.0, 2.0, 3.0, 4.0));
        let v = serde_json::to_value(&boxes).unwrap();
        for key in ["fit", "why_boxes", "too_much", "turned_180", "turned_270"] {
            assert!(v.get(key).is_none(), "{key} in {v}");
        }
        let mut a = AutoArrange {
            fit: Fit::Shapes,
            why_boxes: Some(WhyBoxes::TooMuchWork),
            too_much: Some(GroupSize {
                objects: 70,
                lines: 14_000,
                sides_mm: 1234.5,
                spacing_mm: 5.0,
                turning: true,
                width_mm: 280.0,
                limit: 40_000_000,
            }),
            ..boxes
        };
        for (n, deg) in [(1, 90.0), (2, 180.0), (3, 270.0), (4, 0.0)] {
            a.set_turn(ObjectId(n), 180.0);
            a.set_turn(ObjectId(n), deg);
            assert_eq!(a.turn_of(ObjectId(n)), deg);
        }
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v["fit"], "shapes");
        assert_eq!(v["why_boxes"], "too_much_work");
        assert_eq!(v["turned_180"], serde_json::json!([2]));
        assert_eq!(serde_json::from_value::<AutoArrange>(v).unwrap(), a);
        a.keep_turned(|u| *u == ObjectId(3));
        assert!(a.has_turned() && a.turned.is_empty() && a.turned_180.is_empty());
        a.keep_turned(|_| false);
        assert!(!a.has_turned());
    }

    #[test]
    fn a_new_auto_arrange_makes_no_copies() {
        assert!(
            AutoArrange::new(Rect::new(0.0, 0.0, 100.0, 50.0))
                .copies
                .is_none()
        );
    }

    #[test]
    fn the_count_must_be_from_1_to_500() {
        let base = AutoArrange::new(Rect::new(0.0, 0.0, 100.0, 50.0));
        let with = |count: Option<u32>| AutoArrange {
            copies: Some(AutoCopies {
                source: ObjectId(7),
                count,
            }),
            ..base.clone()
        };
        assert!(!with(Some(0)).is_valid());
        assert!(!with(Some(501)).is_valid());
        assert!(with(Some(1)).is_valid());
        assert!(with(Some(500)).is_valid());
        assert!(with(None).is_valid());
        assert_eq!(MAX_AUTO_COPIES, 500);
    }

    #[test]
    fn copies_round_trip_through_json() {
        let base = AutoArrange::new(Rect::new(1.0, 2.0, 3.0, 4.0));
        let v = serde_json::to_value(&base).unwrap();
        assert!(v.get("copies").is_none());
        for (count, want) in [
            (None, serde_json::json!({"source": 7})),
            (Some(9), serde_json::json!({"source": 7, "count": 9})),
        ] {
            let a = AutoArrange {
                copies: Some(AutoCopies {
                    source: ObjectId(7),
                    count,
                }),
                ..base.clone()
            };
            let v = serde_json::to_value(&a).unwrap();
            assert_eq!(v["copies"], want);
            assert_eq!(serde_json::from_value::<AutoArrange>(v).unwrap(), a);
        }
    }
}
