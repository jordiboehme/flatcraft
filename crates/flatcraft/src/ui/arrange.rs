//! The tool cards of the Arrange tools (Move / Copy, Rotate, the patterns
//! and Arrange once): which commands each runs, their special widgets and
//! their ghost preview. The fields come from the commands' parameters
//! (see `inspector::tool_card`). A card opens on top of the inspector.
//!
//! A card works on the selection it was opened for; another selection
//! cancels it. While it is open, the canvas draws the would-be result
//! faintly ([`ghosts`]), built from the very params OK sends, with the same
//! pure functions of `flatcraft_engine::placement` that the commands use,
//! so the preview and the result cannot differ. OK runs one command (one
//! undo step); Cancel, the close button and Escape change nothing.

use std::collections::BTreeSet;

use egui::Ui;
use flatcraft_core::auto_arrange::Fit;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::commands::arrange::frame_of;
use flatcraft_engine::commands::meta;
use flatcraft_engine::commands::object::MAX_COPIES;
use flatcraft_engine::placement;
use kurbo::{Affine, Point, Rect, Vec2};
use serde_json::Value;

use super::Action;
use super::inspector::tool_card::{
    self, CardState, FieldKind, FieldSpec, Mode, Outcome, Special, ToolCard, Values,
};
use super::prepare::{ObjView, PrepareState, Snapshot};
use super::shape_preview::{self, Ask, Phase};
use super::theme::Tokens;
use super::tools::{self, Act, Tool};
use super::{bridge_preview, fit, offset_card, offset_preview};

// ---------------------------------------------------------------- cards

/// The tool cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelKind {
    MoveCopy,
    Rotate,
    RectangularPattern,
    CircularPattern,
    Offset,
    ArrangeOnce,
    AutoBridges,
}

/// Every card.
pub const KINDS: [PanelKind; 7] = [
    PanelKind::MoveCopy,
    PanelKind::Rotate,
    PanelKind::RectangularPattern,
    PanelKind::CircularPattern,
    PanelKind::Offset,
    PanelKind::ArrangeOnce,
    PanelKind::AutoBridges,
];

/// The switch of Move / Copy: on, it runs `object.duplicate`.
pub const COPY: Mode = Mode {
    owner: "move_copy",
    id: "copy",
    label: "Copy",
};

impl PanelKind {
    /// The action of the ribbon table that opens the card.
    pub fn tool(self) -> &'static Tool {
        tools::by_act(match self {
            PanelKind::MoveCopy => Act::MoveCopy,
            PanelKind::Rotate => Act::Rotate,
            PanelKind::RectangularPattern => Act::RectangularPattern,
            PanelKind::CircularPattern => Act::CircularPattern,
            PanelKind::Offset => Act::Offset,
            PanelKind::ArrangeOnce => Act::ArrangeOncePanel,
            PanelKind::AutoBridges => Act::AutoBridges,
        })
    }

    pub fn title(self) -> &'static str {
        self.tool().title.trim_end_matches("...")
    }

    /// The commands the card runs; Move / Copy switches between two.
    pub fn commands(self) -> &'static [&'static str] {
        match self {
            PanelKind::MoveCopy => &["object.move", "object.duplicate"],
            PanelKind::Rotate => &["object.rotate"],
            PanelKind::RectangularPattern => &["object.copies"],
            PanelKind::CircularPattern => &["object.circular_copies"],
            PanelKind::Offset => &["object.offset"],
            PanelKind::ArrangeOnce => &["arrange.auto"],
            PanelKind::AutoBridges => &["object.auto_bridges"],
        }
    }

    /// The switch between its two commands, if it has two.
    pub fn mode(self) -> Option<Mode> {
        (self == PanelKind::MoveCopy).then_some(COPY)
    }

    /// The dimmed lines under the card's title.
    pub fn description(self) -> &'static str {
        match self {
            PanelKind::MoveCopy => "Moves the selection by exact amounts, or adds copies in a row.",
            PanelKind::Rotate => "Turns the selection by an exact angle. Positive turns clockwise.",
            PanelKind::RectangularPattern => {
                "Spacing is the gap between neighbours. The original is the top-left cell."
            }
            PanelKind::CircularPattern => {
                "Instances count the original. Only a full turn (360 deg) shares the copies out evenly."
            }
            PanelKind::Offset => {
                "Distance and side of the new outline. The original stays as it is."
            }
            PanelKind::ArrangeOnce => {
                "Hidden objects stay where they are. Objects that do not fit stay too."
            }
            PanelKind::AutoBridges => {
                "Bridges you drew stay. The preview shows where the new ones go."
            }
        }
    }

    /// [`PanelKind::description`] for what the card was opened on.
    fn description_of(self, around: offset_card::Around) -> &'static str {
        match (self, around) {
            (PanelKind::Offset, offset_card::Around::Lines) => offset_card::LINES_DESCRIPTION,
            _ => self.description(),
        }
    }

    /// The title's hover card.
    pub fn title_card(self) -> &'static str {
        match self {
            PanelKind::ArrangeOnce => ARRANGE_ONCE_CARD,
            _ => self.tool().description,
        }
    }
}

/// The open card: its document, the selection it was opened for, its
/// kind and its values.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangePanel {
    pub doc_id: u64,
    /// The selection when it opened; another selection cancels it.
    pub selection: BTreeSet<u64>,
    pub kind: PanelKind,
    pub card: CardState,
    /// The last params made, with what they were made from.
    pub cache: ParamsCache,
}

/// What [`ArrangePanel::params`] last made and from what: the card's
/// values, the document's revision and the selection. The note, the OK
/// button, the canvas preview and the plan all ask for the params each
/// frame; they are made once and again only when one of these changed.
#[derive(Debug, Clone, Default)]
pub struct ParamsCache(std::cell::RefCell<Option<(ParamsKey, (&'static str, Value))>>);

type ParamsKey = (Values, u64, u64, BTreeSet<u64>);

/// A cache is no part of what makes two cards the same.
impl PartialEq for ParamsCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl ArrangePanel {
    /// The command OK runs and its params, the specials filled in: what
    /// the preview shows and OK sends.
    pub fn params(&self, snap: &Snapshot) -> (&'static str, Value) {
        let key: ParamsKey = (
            self.card.values.clone(),
            snap.doc_id,
            snap.doc_rev,
            snap.selection.clone(),
        );
        if let Some((k, out)) = self.cache.0.borrow().as_ref()
            && *k == key
        {
            return out.clone();
        }
        let mut card = self.card.clone();
        card.sync(snap);
        let ids: Vec<u64> = snap.selection.iter().copied().collect();
        // One object, or one whole group; an outline with its sources is
        // copied through the outline, so it comes along.
        let unit = snap
            .copy_unit(&ids)
            .or_else(|| snap.units().first().copied());
        // A whole Auto-arrange group of one object is named by its id.
        let named = super::auto_group::named_ids(snap, &ids);
        let mut out = (card.command(), card.params(&named, unit));
        if self.kind == PanelKind::Offset {
            offset_card::trim(card.around, &mut out.1);
        }
        // Dimmed it does nothing, and the card keeps what was picked.
        if self.kind == PanelKind::ArrangeOnce && fit_why(snap).is_some() {
            out.1["fit"] = Fit::Boxes.key().into();
        }
        *self.cache.0.borrow_mut() = Some((key, out.clone()));
        out
    }

    /// The gap of Arrange once.
    pub fn spacing_mm(&self, snap: &Snapshot) -> f64 {
        self.params(snap).1["spacing_mm"].as_f64().unwrap_or(0.0)
    }

    /// Whether Arrange once may turn objects.
    pub fn allow_turning(&self, snap: &Snapshot) -> bool {
        self.params(snap).1["allow_turning"]
            .as_bool()
            .unwrap_or(false)
    }
}

/// Opens the card `kind`: its fields at their start values, then the
/// values the cards ran with last, and the fields with a preference as
/// stored now.
pub fn open(st: &mut PrepareState, snap: &Snapshot, kind: PanelKind) {
    let mut card = CardState::new(
        kind.commands(),
        kind.mode(),
        &st.panel_last,
        snap.object_distance_mm,
    );
    card.load_prefs(st, snap);
    if kind == PanelKind::Offset {
        offset_card::open(&mut card, snap);
    }
    card.sync(snap);
    st.panel = Some(ArrangePanel {
        doc_id: snap.doc_id,
        selection: snap.selection.clone(),
        kind,
        card,
        cache: ParamsCache::default(),
    });
}

/// The gap the one-click Arrange once leaves: the Arrange once card's
/// last one, else `between_mm`, the distance between objects of the settings.
pub fn remembered_spacing(memory: &Values, between_mm: f64) -> f64 {
    memory
        .get(&tool_card::key("arrange.auto", "spacing_mm"))
        .and_then(Value::as_f64)
        .unwrap_or(between_mm)
}

/// The preferences may have been read again. When the person changed the
/// distance between objects from `was_mm` to `now_mm` in Settings, here or in
/// another window, the cards start with it from now on. `stored` is what the
/// cards ran with last by the preferences: a distance that is gone there was
/// changed too, even when it is back at `was_mm` by now. In a card that is
/// open a number the person typed stays.
pub fn follow_distance(
    st: &mut PrepareState,
    (was_mm, now_mm): (f64, f64),
    stored: &std::collections::BTreeMap<String, String>,
) {
    for key in flatcraft_engine::prefs::DISTANCE_CARDS {
        let gone = !stored.contains_key(key) && st.panel_last.contains_key(key);
        if was_mm == now_mm && !gone {
            continue;
        }
        let last = st.panel_last.remove(key).and_then(|v| v.as_f64());
        let open = st.panel.as_mut().and_then(|p| p.card.values.get_mut(key));
        if let Some(v) = open.filter(|v| v.as_f64() == Some(last.unwrap_or(was_mm))) {
            *v = Value::from(now_mm);
        }
    }
}

/// What the one-click Arrange once packs by: the Arrange once card's last Fit,
/// else the boxes.
pub fn remembered_fit(memory: &Values) -> Fit {
    fit_of(memory.get(&tool_card::key("arrange.auto", "fit")))
}

fn fit_of(value: Option<&Value>) -> Fit {
    match value.and_then(Value::as_str) {
        Some(key) if key == Fit::Shapes.key() => Fit::Shapes,
        _ => Fit::Boxes,
    }
}

/// Why Fit does nothing for what Arrange once would pack now.
pub fn fit_why(snap: &Snapshot) -> Option<&'static str> {
    let all = snap.selection.is_empty();
    let packed = |o: &&ObjView| o.visible && (all || snap.selection.contains(&o.id));
    let mut packed = snap.objects.iter().filter(packed).peekable();
    let some = packed.peek().is_some();
    (some && packed.all(ObjView::is_pattern)).then_some(fit::PATTERN_ONLY)
}

/// What the open card `p` has to work out by shape; `None` when it goes by
/// boxes or cannot run.
pub fn shape_ask(plans: &mut AutoPlanCache, snap: &Snapshot, p: &ArrangePanel) -> Option<Ask> {
    if p.kind != PanelKind::ArrangeOnce {
        return None;
    }
    let params = p.params(snap).1;
    if fit_of(params.get("fit")) != Fit::Shapes {
        return None;
    }
    plans.get(snap, p)?;
    Some(Ask {
        doc_id: snap.doc_id,
        revision: snap.doc_rev,
        selection: snap.selection.clone(),
        changes: plans.changes,
        params,
    })
}

/// Whether the one-click Arrange once may turn objects: the Arrange once
/// card's last Allow turning, else off.
pub fn remembered_turning(memory: &Values) -> bool {
    memory
        .get(&tool_card::key("arrange.auto", "allow_turning"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// The stored card values (`Preferences::tool_cards`, JSON text) as values.
pub fn memory_from_prefs(stored: &std::collections::BTreeMap<String, String>) -> Values {
    stored
        .iter()
        .filter_map(|(k, v)| Some((k.clone(), serde_json::from_str(v).ok()?)))
        .collect()
}

fn selected(snap: &Snapshot) -> Vec<&ObjView> {
    snap.objects
        .iter()
        .filter(|o| snap.selection.contains(&o.id))
        .collect()
}

/// An object's box, or its centre as a point while it has none (as the
/// engine's `placed_bounds_or_center`).
fn bounds(o: &ObjView) -> Rect {
    o.bounds()
        .unwrap_or_else(|| Rect::from_points(o.transform.center_mm, o.transform.center_mm))
}

/// The centre of the selection a circular pattern turns about by default.
pub fn selection_centre(snap: &Snapshot) -> Option<Point> {
    // As the engine: hidden objects do not count unless all are hidden.
    let objs = selected(snap);
    let any_shown = objs.iter().any(|o| o.visible);
    let boxes: Vec<Rect> = objs
        .into_iter()
        .filter(|o| o.visible || !any_shown)
        .map(bounds)
        .reduce(|a, b| a.union(b))
        .into_iter()
        .collect();
    placement::pattern_centre(&boxes)
}

fn num(p: &Value, path: &str) -> f64 {
    p[path].as_f64().unwrap_or(0.0)
}

fn count(p: &Value, path: &str) -> u64 {
    p[path].as_u64().unwrap_or(0)
}

fn pair(p: &Value, path: &str) -> Option<[f64; 2]> {
    let a = p[path].as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])
}

/// Why OK cannot run, or `None` when it can.
fn not_ready(snap: &Snapshot, p: &ArrangePanel) -> Option<String> {
    if let Some(why) = p.kind.tool().blocked(snap) {
        return Some(why.into());
    }
    let (command, params) = p.params(snap);
    // Move moves no member of an auto group; Copy adds one to an
    // Auto-arrange group, never to an Auto-copy group.
    if command == "object.move"
        && let Some(why) = super::auto_group::auto_refusal(snap, Act::MoveCopy)
    {
        return Some(why.into());
    }
    if command == "object.duplicate"
        && let Some(why) = super::auto_group::auto_refusal(snap, Act::Duplicate)
    {
        return Some(why.into());
    }
    // Linked copies share one size, and a test pattern's size is its own.
    if command == "object.copies"
        && params["linked"].as_bool() == Some(true)
        && snap.selected().any(ObjView::is_pattern)
    {
        return Some(flatcraft_engine::commands::object::PATTERN_NO_LINKED_COPIES.into());
    }
    // Copies are counted per unit: a whole group is copied as one, and
    // a pattern copies one unit (an outline with its sources).
    let n = if command == "object.copies" {
        1
    } else {
        snap.units().len() as u64
    };
    let too_many = |copies: u64| {
        (copies.saturating_mul(n) > u64::from(MAX_COPIES))
            .then(|| format!("That is more than {MAX_COPIES} copies. Even Kamino has limits."))
    };
    match command {
        "object.duplicate" => too_many(count(&params, "count")),
        "object.copies" => match count(&params, "count") {
            0 => Some("One cell is just the original. Add a column or a row.".into()),
            c => too_many(c),
        },
        "object.circular_copies" if num(&params, "total_deg") == 0.0 => {
            Some("A total angle of 0 stacks every copy on the original. Pick another angle.".into())
        }
        "object.circular_copies" => too_many(count(&params, "count").saturating_sub(1)),
        _ => None,
    }
}

/// The command OK runs, for the selection. `None` when it cannot run.
pub fn ok_action(snap: &Snapshot, p: &ArrangePanel) -> Option<Action> {
    if not_ready(snap, p).is_some() {
        return None;
    }
    let (command, params) = p.params(snap);
    Some(Action::run(snap.doc_id, command, params))
}

/// What Arrange once does with the selection (or, with nothing selected,
/// with every visible object), as `arrange.auto` does it: the same
/// `placement::auto_arrange` on the same boxes.
pub fn arrange_once_plan(
    snap: &Snapshot,
    spacing_mm: f64,
    allow_turning: bool,
) -> Option<placement::AutoPlan<u64>> {
    let key = PlanKey::of(snap, spacing_mm, allow_turning)?;
    Some(key.plan())
}

/// Everything an Arrange once plan depends on.
#[derive(Debug, Clone, PartialEq)]
struct PlanKey {
    /// The packing key of each object of the snapshot, in its order
    /// ([`auto_keys`]): what moves with each packed item.
    keys: Vec<u64>,
    objects: Vec<placement::AutoObject<u64>>,
    chosen: Vec<u64>,
    area: Rect,
    spacing_mm: f64,
    allow_turning: bool,
    earlier: placement::EarlierCuts<u64>,
}

/// What packs as one item, as `arrange.auto` has it: the key of each
/// object of the snapshot (in its order) and the keys chosen to pack. A
/// whole group packs as one, and a linked outline packs with its sources
/// (`placement::join_outlines`).
fn auto_keys(snap: &Snapshot) -> (Vec<ObjectId>, Vec<ObjectId>) {
    let order: Vec<ObjectId> = snap.objects.iter().map(|o| ObjectId(o.id)).collect();
    let picked: Vec<ObjectId> = snap.selection.iter().map(|i| ObjectId(*i)).collect();
    let (mut keys, mut chosen) = placement::auto_keys(&snap.tree, &order, &picked);
    // In document order, as the command reads them: outlines with a
    // shared source take the first one's key.
    let links: Vec<(ObjectId, Vec<ObjectId>)> = snap
        .objects
        .iter()
        .filter_map(|o| {
            let sources = snap.links.by_outline.get(&o.id)?;
            Some((
                ObjectId(o.id),
                sources.iter().map(|s| ObjectId(*s)).collect(),
            ))
        })
        .collect();
    placement::join_outlines(&mut keys, &mut chosen, &order, &links);
    (keys, chosen)
}

impl PlanKey {
    fn of(snap: &Snapshot, spacing_mm: f64, allow_turning: bool) -> Option<Self> {
        let (keys, units) = auto_keys(snap);
        let keys: Vec<u64> = keys.into_iter().map(|k| k.0).collect();
        // As `arrange.auto`: a bridge is neither packed nor an obstacle,
        // and never widens the box of a group it is in.
        let leaves: Vec<(u64, placement::AutoObject<u64>)> = snap
            .objects
            .iter()
            .zip(keys.iter().copied())
            .filter(|(o, _)| o.bridge.is_none())
            .map(|(o, key)| {
                let item = placement::AutoObject {
                    key: o.id,
                    visible: o.visible,
                    bounds: o.arrange_bounds(),
                    // As `arrange.auto`: a test pattern keeps its direction.
                    may_turn: !o.is_pattern(),
                    // As `arrange.auto`: only when turning is allowed.
                    turned_bounds: if allow_turning {
                        o.turned_arrange_bounds()
                    } else {
                        None
                    },
                    // As `arrange.auto`: an Auto-arrange group packs by
                    // its frame.
                    frame: frame_of(&snap.tree, ObjectId(o.id)).map(|(g, f)| (g.0, f)),
                };
                (key, item)
            })
            .collect();
        let of_units: Vec<(ObjectId, ObjectId)> = (leaves.iter())
            .map(|(unit, o)| (ObjectId(*unit), ObjectId(o.key)))
            .collect();
        let earlier = snap.earlier.by_object().map(|by| by.for_units(&of_units));
        let named = units.len();
        let chosen: Vec<u64> = units
            .into_iter()
            .filter(|u| snap.object(u.0).is_none_or(|o| o.bridge.is_none()))
            .map(|u| u.0)
            .collect();
        // Only bridges chosen: nothing is packed (no chosen means all).
        let objects = if chosen.is_empty() && named > 0 {
            Vec::new()
        } else {
            placement::auto_units(&leaves)
        };
        Some(Self {
            keys,
            objects,
            chosen,
            area: snap.placement_area()?,
            spacing_mm,
            allow_turning,
            earlier: earlier.map_or_else(Default::default, |e| placement::EarlierCuts {
                distance: e.distance,
                sheets: e.sheets,
                pieces: e.pieces,
                of: e.of.into_iter().map(|(id, i)| (id.0, i)).collect(),
                as_one: e.as_one,
            }),
        })
    }

    fn plan(&self) -> placement::AutoPlan<u64> {
        placement::auto_arrange(
            &self.objects,
            &self.chosen,
            self.area,
            self.spacing_mm,
            self.allow_turning,
            &self.earlier,
        )
    }
}

/// The last Arrange once plan and what it was made from, so the canvas
/// and the card pack once, and again only when something changed (an
/// object, the selection, the area, the spacing or Allow turning), not
/// every frame.
#[derive(Debug, Clone, Default)]
pub struct AutoPlanCache {
    key: Option<PlanKey>,
    plan: Option<placement::AutoPlan<u64>>,
    /// How often something it is made from changed.
    pub changes: u64,
}

impl AutoPlanCache {
    /// The plan of the open card `p`, `None` when it is not Auto
    /// arrange or cannot run.
    pub fn get(&mut self, snap: &Snapshot, p: &ArrangePanel) -> Option<&placement::AutoPlan<u64>> {
        self.preview(snap, p).map(|(plan, _)| plan)
    }

    /// [`Self::get`] with the packing key of each object of the snapshot,
    /// in its order, for [`ghosts_with`].
    pub fn preview(
        &mut self,
        snap: &Snapshot,
        p: &ArrangePanel,
    ) -> Option<(&placement::AutoPlan<u64>, &[u64])> {
        if p.kind != PanelKind::ArrangeOnce || not_ready(snap, p).is_some() {
            return None;
        }
        let key = PlanKey::of(snap, p.spacing_mm(snap), p.allow_turning(snap))?;
        if self.key.as_ref() != Some(&key) || self.plan.is_none() {
            self.plan = Some(key.plan());
            self.key = Some(key);
            self.changes += 1;
        }
        Some((self.plan.as_ref()?, &self.key.as_ref()?.keys))
    }
}

/// What the Arrange once card packs, for its title: "3 selected
/// objects", or "all objects" with nothing selected.
/// Hidden selected objects are not counted: they stay where they are.
pub fn arrange_once_what(snap: &Snapshot) -> String {
    if snap.selection.is_empty() {
        return "all objects".into();
    }
    // A whole group counts as one object, as it packs as one.
    let shown = snap
        .units()
        .into_iter()
        .filter(|u| {
            snap.leaves_of(*u)
                .iter()
                .any(|l| snap.object(*l).is_some_and(|o| o.visible))
        })
        .count();
    match shown {
        1 => "1 selected object".into(),
        n => format!("{n} selected objects"),
    }
}

/// The card's title: its tool's name, and for Arrange once what it packs
/// ("Arrange once 3 selected objects").
pub fn panel_title(snap: &Snapshot, p: &ArrangePanel) -> String {
    match p.kind {
        PanelKind::ArrangeOnce => format!("{} {}", p.kind.title(), arrange_once_what(snap)),
        _ => p.kind.title().to_string(),
    }
}

/// What the Arrange once card says when some objects do not fit.
pub fn did_not_fit_note(n: usize) -> String {
    if n == 1 {
        "1 object does not fit. It stays where it is, marked in red.".into()
    } else {
        format!("{n} objects do not fit. They stay where they are, marked in red.")
    }
}

/// The hover card of the Arrange once card's title.
pub const ARRANGE_ONCE_CARD: &str = "Packs the objects you select. Everything else stays where you put it, and the packed objects fit around it.";

/// The objects the open card's preview draws as fixed: for Arrange once,
/// the visible objects it packs around. Empty for the other cards.
pub fn fixed(snap: &Snapshot, p: &ArrangePanel) -> Vec<u64> {
    AutoPlanCache::default()
        .get(snap, p)
        .map_or_else(Vec::new, |plan| plan.fixed.clone())
}

/// The would-be objects of the open card: for each, the object it shows
/// and the affine from its centre-relative shape to mat mm. Built from the
/// params OK sends, with the same `placement` functions as the commands.
pub fn ghosts(snap: &Snapshot, p: &ArrangePanel) -> Vec<(u64, Affine)> {
    ghosts_with(snap, p, AutoPlanCache::default().preview(snap, p))
}

/// [`ghosts`] with the Arrange once plan already made (see
/// [`AutoPlanCache`]); the other cards ignore it.
pub fn ghosts_with(
    snap: &Snapshot,
    p: &ArrangePanel,
    auto: Option<(&placement::AutoPlan<u64>, &[u64])>,
) -> Vec<(u64, Affine)> {
    if not_ready(snap, p).is_some() {
        return Vec::new();
    }
    let (command, params) = p.params(snap);
    let objs = selected(snap);
    let at = |c: Point| Affine::translate(c.to_vec2());
    let turned = |c: Point, deg: f64| at(c) * Affine::rotate(deg.to_radians());
    let mut out = Vec::new();
    let shifted = |offsets: Vec<Vec2>, out: &mut Vec<(u64, Affine)>| {
        for off in offsets {
            for o in &objs {
                out.push((o.id, at(o.transform.center_mm + off)));
            }
        }
    };
    match command {
        "object.move" => {
            // An outline moves with its sources, and they with it.
            let d = Vec2::new(num(&params, "dx_mm"), num(&params, "dy_mm"));
            let ids: Vec<u64> = objs.iter().map(|o| o.id).collect();
            for id in snap.followers(&ids) {
                if let Some(o) = snap.object(id) {
                    out.push((o.id, at(o.transform.center_mm + d)));
                }
            }
        }
        // A copy of a whole Auto-arrange group lands on the nearest free
        // spot, not one step away: no ghost rather than a wrong one.
        "object.duplicate"
            if !super::auto_group::whole_groups(
                snap,
                &snap.selection.iter().copied().collect::<Vec<_>>(),
            )
            .is_empty() => {}
        "object.duplicate" => {
            let [dx, dy] = pair(&params, "offset_mm").unwrap_or_default();
            let n = u32::try_from(count(&params, "count")).unwrap_or(u32::MAX);
            shifted(placement::step_offsets(Vec2::new(dx, dy), n), &mut out);
        }
        "object.rotate" => {
            // A whole group turns as one piece, as `object.rotate` has it.
            let units = snap.units();
            let members: Vec<Vec<&ObjView>> = units
                .iter()
                .map(|u| {
                    snap.leaves_of(*u)
                        .iter()
                        .filter_map(|id| snap.object(*id))
                        .collect()
                })
                .collect();
            let turn_units: Vec<placement::TurnUnit> = units
                .iter()
                .zip(&members)
                .filter_map(|(u, m)| {
                    Some(placement::TurnUnit {
                        centre: snap.unit_centre(*u)?,
                        members: m.iter().map(|o| o.transform.center_mm).collect(),
                    })
                })
                .collect();
            if turn_units.len() != units.len() {
                return out;
            }
            let deg = num(&params, "degrees");
            let each = params["about"].as_str() == Some("each");
            let moved = placement::rotated_units(&turn_units, deg, each);
            for (m, centres) in members.iter().zip(moved) {
                for (o, c) in m.iter().zip(centres) {
                    out.push((o.id, turned(c, deg)));
                }
            }
        }
        "object.copies" => {
            // One object, or a whole group laid out by its common box. A
            // linked outline comes with its sources, measured together,
            // as the command copies them.
            let Some(unit) = params["id"].as_u64() else {
                return out;
            };
            let ids = snap.copy_leaves(unit);
            let objs: Vec<&ObjView> = ids.iter().filter_map(|id| snap.object(*id)).collect();
            // No box yet (a big shape still building): no preview rather
            // than a wrong one.
            if objs.iter().any(|o| o.bounds().is_none()) {
                return out;
            }
            let Some(b) = snap.box_of(&ids) else {
                return out;
            };
            let columns = params["layout"]["grid"]["columns"]
                .as_u64()
                .map(|c| u32::try_from(c).unwrap_or(u32::MAX));
            let n = u32::try_from(count(&params, "count")).unwrap_or(u32::MAX);
            let offsets = placement::grid_offsets(
                b,
                columns,
                n,
                num(&params, "gap_x_mm"),
                num(&params, "gap_y_mm"),
            );
            for off in offsets {
                for o in &objs {
                    out.push((o.id, at(o.transform.center_mm + off)));
                }
            }
        }
        "object.circular_copies" => {
            let Some([x, y]) = pair(&params, "center_mm") else {
                return out;
            };
            let pivot = Point::new(x, y);
            let n = u32::try_from(count(&params, "count")).unwrap_or(u32::MAX);
            let total = num(&params, "total_deg");
            let spokes = params["rotate_copies"].as_bool().unwrap_or(true);
            for u in snap.units() {
                let Some(centre) = snap.unit_centre(u) else {
                    continue;
                };
                let members: Vec<&ObjView> = snap
                    .leaves_of(u)
                    .iter()
                    .filter_map(|id| snap.object(*id))
                    .collect();
                for t in placement::circular_copies(centre, pivot, n, total, spokes) {
                    for o in &members {
                        let to = placement::carried(o.transform.center_mm, centre, t);
                        out.push((o.id, turned(to, t.rotate_deg)));
                    }
                }
            }
        }
        "arrange.auto" => {
            if let Some((plan, keys)) = auto {
                out = auto_ghosts_by(snap, plan, keys);
            }
        }
        _ => {}
    }
    out
}

/// The would-be objects of an Arrange once plan, as [`ghosts`] has them:
/// a packed group moves all its members (a linked outline its sources
/// too, as they pack as one item), and a turned one first turns
/// about its box centre with the same `placement::auto_turn` as
/// `arrange.auto`, so the preview is where OK puts them, to the last bit.
pub fn auto_ghosts(snap: &Snapshot, plan: &placement::AutoPlan<u64>) -> Vec<(u64, Affine)> {
    let keys: Vec<u64> = auto_keys(snap).0.into_iter().map(|k| k.0).collect();
    auto_ghosts_by(snap, plan, &keys)
}

/// [`auto_ghosts`] with the packing key of each object of the snapshot
/// already made (see [`AutoPlanCache::preview`]).
fn auto_ghosts_by(
    snap: &Snapshot,
    plan: &placement::AutoPlan<u64>,
    keys: &[u64],
) -> Vec<(u64, Affine)> {
    let mut out = Vec::new();
    for (id, d) in plan.moves.iter().copied() {
        let leaves: Vec<&ObjView> = snap
            .objects
            .iter()
            .zip(keys)
            .filter(|(_, k)| **k == id)
            .map(|(o, _)| o)
            .collect();
        let centres: Vec<Point> = leaves.iter().map(|o| o.transform.center_mm).collect();
        let (centres, deg) = match plan.turn_of(&id) {
            Some((c, deg)) => (placement::auto_turn(c, &centres, deg), deg),
            None => (centres, 0.0),
        };
        for (o, c) in leaves.iter().zip(centres) {
            let c = c + d;
            let aff = Affine::translate(c.to_vec2());
            out.push((
                o.id,
                if deg == 0.0 {
                    aff
                } else {
                    aff * Affine::rotate(deg.to_radians())
                },
            ));
        }
    }
    out
}

// ---------------------------------------------------------------- specials

/// The rows a rectangular pattern starts with.
const START_ROWS: u64 = 2;
/// The most rows (and columns) a pattern takes: one more than the copies.
pub const MAX_ROWS: u64 = MAX_COPIES as u64 + 1;

/// The special widgets of these cards (see `tool_card::SPECIALS`).
pub const SPECIALS: &[Special] = &[
    Special {
        name: "fit",
        command: "arrange.auto",
        paths: &["fit"],
        labels: &["Fit"],
        owner: "arrange.auto",
        draw: draw_fit,
        sync: None,
        load: None,
        store: None,
    },
    Special {
        name: "group_or_each",
        command: "object.rotate",
        paths: &["about"],
        labels: &["Turn about"],
        owner: "object.rotate",
        draw: draw_about,
        sync: None,
        load: Some(load_each),
        store: Some(store_each),
    },
    Special {
        name: "grid_rows",
        command: "object.copies",
        paths: &["count"],
        labels: &["Rows"],
        owner: "pattern.rectangular",
        draw: draw_rows,
        sync: Some(sync_rows),
        load: None,
        store: None,
    },
    Special {
        name: "pattern_centre",
        command: "object.circular_copies",
        paths: &["center_mm[0]", "center_mm[1]"],
        labels: &["Centre", "Centre X", "Centre Y"],
        owner: "pattern.circular",
        draw: draw_centre,
        sync: Some(sync_centre),
        load: None,
        store: None,
    },
    Special {
        name: "offset_rows",
        command: "object.offset",
        paths: &["distance_mm", "side", "corners", "ends", "fill_holes"],
        labels: &["Distance", "Side", "Corners", "Ends", "Fill holes"],
        owner: offset_card::LINES,
        draw: offset_card::draw_rows,
        sync: Some(offset_card::sync),
        load: None,
        store: None,
    },
    Special {
        name: "one_outline",
        command: "object.offset",
        paths: &["one_outline"],
        labels: &[ONE_OUTLINE_LABEL],
        owner: "object.offset",
        draw: offset_card::draw_one_outline,
        sync: None,
        load: None,
        store: None,
    },
    Special {
        name: "cut_original",
        command: "object.offset",
        paths: &["cut_original"],
        labels: &["Cut the original too"],
        owner: "object.offset",
        draw: offset_card::draw_cut_original,
        sync: None,
        load: None,
        store: None,
    },
    Special {
        name: "join_and_replace",
        command: "object.auto_bridges",
        paths: &["join_pieces", "replace"],
        labels: &[JOIN_LABEL],
        owner: "object.auto_bridges",
        draw: draw_join_and_replace,
        sync: None,
        load: Some(load_join_and_replace),
        store: None,
    },
];

/// The label of Auto bridges' Join separate pieces switch: the engine's.
const JOIN_LABEL: &str = "Join separate pieces";

/// The label of Offset's One outline switch: the engine's.
const ONE_OUTLINE_LABEL: &str = "One outline around all";

/// Whether the value `k` is one a special opens with a preference.
pub fn loaded_by_a_special(k: &str) -> bool {
    SPECIALS
        .iter()
        .filter(|sp| sp.load.is_some())
        .any(|sp| sp.paths.iter().any(|p| tool_card::key(sp.command, p) == k))
}

/// "Fit": both ways next to each other, dimmed for test patterns alone.
fn draw_fit(ui: &mut Ui, card: &mut CardState, snap: &Snapshot) {
    let Some(s) = tool_card::spec("arrange.auto", "fit") else {
        return;
    };
    let now = fit_of(card.get("arrange.auto", "fit"));
    let text = tool_card::card_text(&s);
    if let Some(fit) = fit::row(ui, (s.label, &text), now, fit_why(snap)) {
        card.set("arrange.auto", "fit", fit.key());
    }
}

/// "Turn about": the enum's combo, dimmed below two objects.
fn draw_about(ui: &mut Ui, card: &mut CardState, snap: &Snapshot) {
    let Some(s) = tool_card::spec("object.rotate", "about") else {
        return;
    };
    let why = (snap.units().len() < 2)
        .then_some("Select 2 or more objects first. One object always turns about its own centre.");
    tool_card::field_row(ui, &s, card, why);
}

/// How many bridges Auto bridges made before hold the objects it works on
/// now: the ones its Replace deletes, as the command picks them.
pub fn replaceable(snap: &Snapshot) -> usize {
    snap.objects
        .iter()
        .filter_map(|o| o.bridge.as_ref())
        .filter(|b| b.auto && b.hosts.iter().any(|h| snap.bridge_chosen.contains(&h.0)))
        .count()
}

/// The label of the Replace switch, which names how many it replaces.
pub fn replace_label(n: usize) -> String {
    if n == 1 {
        "Replace the bridge Auto bridges made before".into()
    } else {
        format!("Replace the {n} bridges Auto bridges made before")
    }
}

/// "Join separate pieces", then the Replace switch, which shows only
/// when there is something to replace and says how many.
fn draw_join_and_replace(ui: &mut Ui, card: &mut CardState, snap: &Snapshot) {
    const C: &str = "object.auto_bridges";
    if let Some(s) = tool_card::spec(C, "join_pieces") {
        tool_card::field_row(ui, &s, card, None);
    }
    let n = replaceable(snap);
    if n == 0 {
        return;
    }
    let on = card.bool(C, "replace").unwrap_or(true);
    let text = tools::field_card(C, "replace").unwrap_or_default();
    let r = super::inspector::blocks::switch_row(ui, &replace_label(n), text, on, None);
    if r.clicked() {
        card.set(C, "replace", !on);
    }
}

/// Join separate pieces starts on when every object Auto bridges works on
/// is kept as Pieces; Replace starts on. Neither is remembered: each card
/// starts from the objects.
fn load_join_and_replace(card: &mut CardState, _: &PrepareState, snap: &Snapshot) {
    use flatcraft_core::document::KeepMode;
    let chosen = &snap.bridge_chosen;
    let pieces = !chosen.is_empty()
        && chosen
            .iter()
            .all(|id| snap.object(*id).is_some_and(|o| o.keep == KeepMode::Pieces));
    card.set("object.auto_bridges", "join_pieces", pieces);
    card.set("object.auto_bridges", "replace", true);
}

/// It opens with the ribbon's Each object switch (`rotate_each`), which
/// edits the same value.
fn load_each(card: &mut CardState, st: &PrepareState, _: &Snapshot) {
    let about = if st.fields.each { "each" } else { "group" };
    card.set("object.rotate", "about", about);
}

/// OK stores the choice in the Each object switch.
fn store_each(card: &CardState, st: &mut PrepareState, actions: &mut Vec<Action>) {
    let each = card.str("object.rotate", "about") == Some("each");
    if each != st.fields.each {
        st.fields.each = each;
        actions.push(Action::RememberEach(each));
    }
}

/// The card's Rows: a value of its own; the copies are columns times rows
/// less the original.
pub const ROWS: FieldSpec = FieldSpec {
    owner: "pattern.rectangular",
    key: "rows",
    label: "Rows",
    unit: meta::Unit::Count,
    kind: FieldKind::Integer {
        min: Some(1.0),
        max: Some(MAX_ROWS as f64),
    },
    card: None,
};

fn rows_spec() -> FieldSpec {
    FieldSpec {
        card: tools::field_card(ROWS.owner, ROWS.key),
        ..ROWS
    }
}

fn draw_rows(ui: &mut Ui, card: &mut CardState, _: &Snapshot) {
    if card.get(ROWS.owner, ROWS.key).is_none() {
        card.set(ROWS.owner, ROWS.key, START_ROWS);
    }
    tool_card::field_row(ui, &rows_spec(), card, None);
}

/// The copies of the grid: columns times rows less the original, without
/// overflow (a count over the most copies is refused before OK).
fn sync_rows(card: &mut CardState, _: &Snapshot) {
    let columns = card
        .u64("object.copies", "layout.grid.columns")
        .unwrap_or(1);
    let rows = card.u64(ROWS.owner, ROWS.key).unwrap_or(START_ROWS);
    let copies = columns.saturating_mul(rows).saturating_sub(1);
    card.set("object.copies", "count", copies);
}

/// The choice of the circle's centre: the selection's, or a point.
pub const CENTRE: FieldSpec = FieldSpec {
    owner: "pattern.circular",
    key: "own_centre",
    label: "Centre",
    unit: meta::Unit::None,
    kind: FieldKind::Switch,
    card: None,
};

/// Its two choices.
pub const CENTRE_CHOICES: [&str; 2] = ["Selection centre", "Centre at X and Y"];

fn draw_centre(ui: &mut Ui, card: &mut CardState, _: &Snapshot) {
    let own = card.bool(CENTRE.owner, CENTRE.key).unwrap_or(false);
    let choice = FieldSpec {
        kind: FieldKind::Choice(vec![
            ("selection", CENTRE_CHOICES[0]),
            ("point", CENTRE_CHOICES[1]),
        ]),
        card: tools::field_card(CENTRE.owner, CENTRE.key),
        ..CENTRE
    };
    let mut tmp = card.clone();
    tmp.set(
        CENTRE.owner,
        CENTRE.key,
        if own { "point" } else { "selection" },
    );
    tool_card::field_row(ui, &choice, &mut tmp, None);
    let own = tmp.str(CENTRE.owner, CENTRE.key) == Some("point");
    card.set(CENTRE.owner, CENTRE.key, own);
    let why = (!own).then_some(
        "Choose Centre at X and Y first. Until then the circle turns about the centre of the selection.",
    );
    for path in ["center_mm[0]", "center_mm[1]"] {
        if let Some(s) = tool_card::spec("object.circular_copies", path) {
            tool_card::field_row(ui, &s, card, why);
        }
    }
}

/// While the centre is the selection's, Centre X and Y follow it, so
/// switching starts from where the preview was.
fn sync_centre(card: &mut CardState, snap: &Snapshot) {
    if card.bool(CENTRE.owner, CENTRE.key).unwrap_or(false) {
        return;
    }
    if let Some(p) = selection_centre(snap) {
        card.set("object.circular_copies", "center_mm[0]", p.x);
        card.set("object.circular_copies", "center_mm[1]", p.y);
    }
}

// ---------------------------------------------------------------- the card

/// The note over the buttons: why OK cannot run, what does not fit, or
/// where the copies of a pattern land.
fn note(st: &mut PrepareState, snap: &Snapshot, p: &ArrangePanel) -> Option<String> {
    if let Some(why) = not_ready(snap, p) {
        return Some(why);
    }
    if p.kind == PanelKind::AutoBridges {
        return bridge_preview::key(snap, p)
            .and_then(|k| st.bridge_preview.current(&k).cloned())
            .and_then(|plan| bridge_preview::note(&plan));
    }
    if p.kind == PanelKind::ArrangeOnce {
        return arrange_once_note(st, snap, p);
    }
    matches!(
        p.kind,
        PanelKind::RectangularPattern | PanelKind::CircularPattern
    )
    .then(|| "Copies that land off the mat still arrive. The red pill tells you how many.".into())
}

/// Under Arrange once by shape while the question how to mirror is open.
pub const BOTH_SIDES: &str = "Each shape keeps room for both sides while Mirror in Prepare has no answer, so an answer first saves material.";

/// What Arrange once says: how far by shape is and what it saves, and how many
/// objects do not fit.
fn arrange_once_note(st: &mut PrepareState, snap: &Snapshot, p: &ArrangePanel) -> Option<String> {
    let by_shape = shape_ask(&mut st.auto_plan, snap, p).is_some();
    let phase = st.shape_preview.phase().filter(|_| by_shape);
    let shown = st.shape_preview.shown().filter(|_| by_shape);
    let mut lines: Vec<String> = Vec::new();
    match phase {
        Some(Phase::Working) => lines.push(shape_preview::BOXES_MEANWHILE.into()),
        Some(Phase::Taken) => lines.push(shape_preview::TAKEN.into()),
        Some(Phase::Done) => lines.extend(shown.and_then(fit::said)),
        None => {}
    }
    let left = match shown {
        Some(shown) => shown.did_not_fit().len(),
        None => (st.auto_plan.get(snap, p)).map_or(0, |plan| plan.did_not_fit.len()),
    };
    if left > 0 {
        lines.push(did_not_fit_note(left));
    }
    let boxes = shown.is_some_and(|s| s.reply()["fit_used"] == "boxes");
    if by_shape && !boxes && snap.mirror.asks() {
        lines.push(BOTH_SIDES.into());
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The open tool's card on top of the inspector: title, close button,
/// fields, Cancel and OK. OK runs one command (one undo step), remembers
/// the values and closes it; Cancel and the close button change nothing.
/// Returns the card's rect, `None` when no card is open.
pub fn card_ui(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> Option<egui::Rect> {
    // Taken out while it is drawn and put back after, not copied: its
    // params are made once per change (see `ParamsCache`).
    let mut p = st.panel.take()?;
    let title = panel_title(snap, &p);
    let by_shape = match shape_ask(&mut st.auto_plan, snap, &p) {
        Some(ask) => {
            if st.shape_preview.want(ask) {
                ui.ctx().request_repaint();
            }
            true
        }
        // Nobody waits for it any more.
        None => {
            st.shape_preview.stop();
            false
        }
    };
    let mut note = note(st, snap, &p);
    let mut why = not_ready(snap, &p);
    // The previews of Offset and Auto bridges: asked for every frame
    // (nothing to do while the values stay), and OK is dimmed while they
    // are made and when the command would refuse.
    let (working, refused) = match p.kind {
        _ if why.is_some() => (false, None),
        PanelKind::AutoBridges => st.bridge_preview.card_state(ui.ctx(), snap, &p),
        _ if by_shape => {
            let refused = st.shape_preview.refused().map(ToString::to_string);
            (st.shape_preview.phase() != Some(Phase::Done), refused)
        }
        _ => offset_preview::card_state(ui.ctx(), &mut st.offset_preview, snap, &p),
    };
    if let Some(r) = &refused {
        note = Some(r.clone());
        why = Some(r.clone());
    } else if working && p.kind == PanelKind::AutoBridges {
        why = Some(offset_preview::WORKING.into());
    } else if by_shape && st.shape_preview.phase() == Some(Phase::Taken) {
        why = Some(shape_preview::TAKEN.into());
    }
    let tc = ToolCard {
        icon: p.kind.tool().icon,
        title: &title,
        title_card: p.kind.title_card(),
        description: p.kind.description_of(p.card.around),
        working: working.then_some(offset_preview::WORKING),
        note: note.as_deref(),
        ok_why: why.as_deref(),
    };
    let (outcome, rect) = tool_card::show(ui, &tc, &mut p.card, snap, t);
    p.card.sync(snap);
    match outcome {
        Some(Outcome::Ok) => {
            if let Some(a) = ok_action(snap, &p).filter(|_| refused.is_none()) {
                // The values of this frame count, also one typed just now.
                let ask = shape_ask(&mut st.auto_plan, snap, &p);
                if ask.is_none() {
                    actions.push(a);
                }
                p.card.store_prefs(st, actions);
                // A field a special opens with a preference (Turn about:
                // the Each object switch) is not remembered here: the
                // preference is its one source.
                let remembered: Values = p
                    .card
                    .values
                    .iter()
                    .filter(|(k, _)| !loaded_by_a_special(k))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                let remembered = offset_card::remembered(p.kind, &p.card, remembered);
                if let Some(ask) = ask {
                    // Stored as it is shown, or once it is worked out
                    // (`FlatCraftApp::pump_shapes`). Until then the card stays.
                    st.shape_preview.want(ask);
                    st.shape_preview.take(remembered);
                    st.panel = Some(p);
                    ui.ctx().request_repaint();
                } else {
                    st.panel_last.extend(remembered.clone());
                    actions.push(Action::RememberCards(remembered));
                }
            } else {
                st.panel = Some(p);
            }
        }
        Some(Outcome::Cancel) => {
            st.shape_preview.stop();
        }
        None => st.panel = Some(p),
    }
    Some(rect)
}

/// Cancels the card when its document is no longer the shown one, or the
/// selection changed since it opened: a card never runs on objects it was
/// not opened for.
pub fn keep_or_close(st: &mut PrepareState, snap: &Snapshot) {
    if st
        .panel
        .as_ref()
        .is_some_and(|p| p.doc_id != snap.doc_id || p.selection != snap.selection)
    {
        st.panel = None;
    }
}
