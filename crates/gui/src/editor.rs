//! Headless board-editing state for KaiCad Studio.
//!
//! The editor owns routing options, the current selection and a bounded
//! snapshot history. It does not own the board: every operation receives a
//! mutable [`PcbDesign`], and a failed operation leaves that design untouched.
//! Clicks from the 2D viewport are converted to board millimetres by the
//! application layer before they reach this module.

use std::fmt;

use std::collections::HashSet;

use core::Point;
use pcb::board::{BoardGraphic, BoardGraphicKind, BoardZone, ZoneKeepout};
use pcb::constraints::{CustomRule, DifferentialPair, NetClass};
use pcb::edit::{FootprintUpdate, GraphicUpdate, PadUpdate, TrackUpdate, ViaUpdate, ZoneUpdate};
use pcb::footprint::Footprint;
use pcb::geometry::{self, Bounds, bounds_center, bounds_inside_rect, bounds_union};
use pcb::routing::{
    RouteCornerStyle, RouteError, RouteRequest, RouteResult, RouterConfig, delete_and_reroute,
    route_multilayer,
};
use pcb::{DrcRules, PcbDesign, PourConfig, Track, Via, fill_zones, run_drc};
use uuid::Uuid;

/// Distance within which a click snaps to a pad centre, in millimetres.
pub const PAD_SNAP_RADIUS: f64 = 2.0;
/// Distance the arrow keys move the current selection, in millimetres.
pub const MOVE_GRID: f64 = 0.5;

/// Maximum number of board snapshots retained for undo.
pub const MAX_EDIT_HISTORY: usize = 64;

/// A selected object on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardSelection {
    /// Stable footprint id.
    Footprint(Uuid),
    /// Track id.
    Track(Uuid),
    /// Via id.
    Via(Uuid),
    /// Board graphic id.
    Graphic(Uuid),
    /// Copper zone or rule-area id.
    Zone(Uuid),
}

impl BoardSelection {
    /// Short object kind for status messages.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Footprint(_) => "footprint",
            Self::Track(_) => "track",
            Self::Via(_) => "via",
            Self::Graphic(_) => "graphic",
            Self::Zone(_) => "zone",
        }
    }
}

/// Shape or zone tool that collects board clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardDrawTool {
    /// Copper zone polygon.
    Zone,
    /// Keepout rule-area polygon.
    Keepout,
    /// Straight board line.
    Line,
    /// Axis-aligned board rectangle.
    Rectangle,
    /// Board circle.
    Circle,
    /// Board arc through three points.
    Arc,
    /// Closed board polygon graphic.
    Polygon,
    /// Board text anchor.
    Text,
}

impl BoardDrawTool {
    /// Short tool name for notices and status messages.
    pub fn label(self) -> &'static str {
        match self {
            Self::Zone => "zone",
            Self::Keepout => "keepout",
            Self::Line => "line",
            Self::Rectangle => "rectangle",
            Self::Circle => "circle",
            Self::Arc => "arc",
            Self::Polygon => "polygon",
            Self::Text => "text",
        }
    }

    /// Whether the tool collects a free polygon finished with Enter.
    pub fn is_polygon(self) -> bool {
        matches!(self, Self::Zone | Self::Keepout | Self::Polygon)
    }

    /// Whether the tool creates a zone or rule area instead of a graphic.
    pub fn is_zone(self) -> bool {
        matches!(self, Self::Zone | Self::Keepout)
    }

    /// Number of clicks used by point-pair, arc and text tools; zero for polygons.
    pub fn click_count(self) -> usize {
        match self {
            Self::Line | Self::Rectangle | Self::Circle => 2,
            Self::Text => 1,
            Self::Arc => 3,
            Self::Zone | Self::Keepout | Self::Polygon => 0,
        }
    }
}

/// Why a selection edit could not change the board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionEditError {
    /// Nothing is selected.
    NoSelection,
    /// The selected object is no longer in the design.
    MissingObject,
    /// The selected object has no rotation, such as a track or via.
    NotRotatable,
    /// Only footprints have a board side.
    NotFlippable,
    /// The requested translation is not finite.
    InvalidDelta,
    /// The object would leave the board outline.
    OutsideBoard,
    /// Too few objects are selected for this operation.
    TooFewSelected { required: usize },
    /// A semantic board property edit was rejected.
    BoardEdit(pcb::BoardEditError),
    /// The edit would introduce new DRC findings.
    DrcRejected { violations: usize },
    /// The active draw tool needs more points before it can finish.
    IncompleteShape,
    /// A zone pour failed.
    Pour(pcb::PourError),
    /// A net class, custom rule, differential pair or rule limit was rejected.
    Constraint(pcb::ConstraintError),
}

impl fmt::Display for SelectionEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSelection => write!(formatter, "select a footprint, track or via first"),
            Self::MissingObject => {
                write!(formatter, "the selected object is no longer on the board")
            }
            Self::NotRotatable => write!(formatter, "only footprints can be rotated here"),
            Self::NotFlippable => write!(formatter, "only footprints can be flipped"),
            Self::InvalidDelta => write!(formatter, "the move distance must be finite"),
            Self::OutsideBoard => write!(formatter, "place the object inside the board outline"),
            Self::TooFewSelected { required } => {
                write!(formatter, "select at least {required} objects for this operation")
            }
            Self::BoardEdit(error) => write!(formatter, "{error}"),
            Self::DrcRejected { violations } => {
                write!(
                    formatter,
                    "the edit was rejected because it introduces {violations} DRC violation(s)"
                )
            }
            Self::IncompleteShape => {
                write!(formatter, "the shape needs more points before it can finish")
            }
            Self::Pour(error) => write!(formatter, "zone pour failed: {error}"),
            Self::Constraint(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for SelectionEditError {}

impl From<pcb::BoardEditError> for SelectionEditError {
    fn from(error: pcb::BoardEditError) -> Self {
        Self::BoardEdit(error)
    }
}

/// What a viewport click did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteClick {
    /// The first click set a routing start point.
    Started,
    /// The second click committed a route.
    Routed { tracks: usize, vias: usize },
}

/// Why a track-routing click could not change the board.
#[derive(Debug)]
pub enum RouteEditError {
    /// The routing point is outside the board outline.
    OutsideBoard,
    /// No net is selected and no pad at the click supplied one.
    MissingNet,
    /// A destination was clicked before a start point was set.
    NotStarted,
    /// The start and destination resolve to the same grid point.
    SamePoint,
    /// The destination pad belongs to a different net than the start.
    PadNetMismatch,
    /// The grid router did not find a path.
    Route(RouteError),
    /// The candidate route would introduce new DRC findings.
    DrcRejected { violations: usize },
    /// A live route has no preview to commit or switch layers from.
    NoPreview,
    /// The selected object is not a track that can be rerouted.
    NotTrack,
    /// The requested layer is not another copper layer on the board.
    InvalidLayer,
}

impl fmt::Display for RouteEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideBoard => write!(formatter, "the routing point is outside the board"),
            Self::MissingNet => write!(formatter, "select a net or start on a pad"),
            Self::NotStarted => write!(formatter, "click a start point before a destination"),
            Self::SamePoint => write!(formatter, "the destination is the same as the start point"),
            Self::PadNetMismatch => {
                write!(formatter, "the destination pad belongs to a different net")
            }
            Self::Route(error) => write!(formatter, "{error}"),
            Self::DrcRejected { violations } => {
                write!(
                    formatter,
                    "the route was rejected because it introduces {violations} DRC violation(s)"
                )
            }
            Self::NoPreview => write!(formatter, "move the pointer to preview a route first"),
            Self::NotTrack => write!(formatter, "select a track to reroute"),
            Self::InvalidLayer => write!(formatter, "choose another copper layer on the board"),
        }
    }
}

impl std::error::Error for RouteEditError {}

/// Why a board-local net could not be created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetEditError {
    /// Net names must contain a non-whitespace character.
    EmptyName,
    /// A declared net already has this exact name.
    DuplicateName(String),
}

impl fmt::Display for NetEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => write!(formatter, "enter a non-empty net name"),
            Self::DuplicateName(name) => write!(formatter, "net `{name}` already exists"),
        }
    }
}

impl std::error::Error for NetEditError {}

/// Why a footprint placement could not be started or committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementError {
    /// No footprint is waiting for a placement click.
    NotPlacing,
    /// Footprint geometry or position is not finite or positive.
    InvalidFootprint,
    /// The footprint must be placed inside the board outline.
    OutsideBoard,
    /// Another footprint already uses this reference.
    DuplicateReference(String),
    /// A pad references a net that is not declared on the board.
    UnknownNet(Uuid),
    /// The placement would introduce new DRC findings.
    DrcRejected { violations: usize },
}

impl fmt::Display for PlacementError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPlacing => write!(formatter, "no footprint is waiting for placement"),
            Self::InvalidFootprint => {
                write!(formatter, "footprint geometry must be finite with positive pads")
            }
            Self::OutsideBoard => write!(formatter, "place the footprint inside the board outline"),
            Self::DuplicateReference(reference) => {
                write!(formatter, "reference `{reference}` is already used on the board")
            }
            Self::UnknownNet(id) => write!(formatter, "net {id} is not declared on the board"),
            Self::DrcRejected { violations } => {
                write!(
                    formatter,
                    "the placement was rejected because it introduces {violations} DRC violation(s)"
                )
            }
        }
    }
}

impl std::error::Error for PlacementError {}

/// Why a pad net assignment was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PadNetEditError {
    /// The board rejected the footprint, pad or net.
    Board(pcb::PadNetError),
    /// The edit would introduce new DRC findings.
    DrcRejected { violations: usize },
}

impl fmt::Display for PadNetEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Board(error) => write!(formatter, "{error}"),
            Self::DrcRejected { violations } => {
                write!(
                    formatter,
                    "the net assignment was rejected because it introduces {violations} DRC violation(s)"
                )
            }
        }
    }
}

impl std::error::Error for PadNetEditError {}

impl From<RouteError> for RouteEditError {
    fn from(error: RouteError) -> Self {
        Self::Route(error)
    }
}

#[derive(Debug, Clone, Copy)]
struct PadHit {
    center: Point,
    net_id: Option<Uuid>,
}

/// Which object types selection clicks and rectangles can hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardSelectionFilter {
    pub footprints: bool,
    pub tracks: bool,
    pub vias: bool,
    pub graphics: bool,
    pub zones: bool,
}

impl Default for BoardSelectionFilter {
    fn default() -> Self {
        Self { footprints: true, tracks: true, vias: true, graphics: true, zones: true }
    }
}

impl BoardSelectionFilter {
    /// Whether this filter allows the given selection kind.
    pub fn allows(self, selection: BoardSelection) -> bool {
        match selection {
            BoardSelection::Footprint(_) => self.footprints,
            BoardSelection::Track(_) => self.tracks,
            BoardSelection::Via(_) => self.vias,
            BoardSelection::Graphic(_) => self.graphics,
            BoardSelection::Zone(_) => self.zones,
        }
    }
}

/// Edge or centre used by [`TrackEditor::align_selected`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardAlign {
    Left,
    HorizontalCenter,
    Right,
    Top,
    VerticalCenter,
    Bottom,
}

/// Axis used by [`TrackEditor::distribute_selected`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardDistribute {
    Horizontal,
    Vertical,
}

/// Board objects copied from a selection for paste or duplicate.
#[derive(Debug, Clone, Default)]
pub struct BoardClipboard {
    footprints: Vec<Footprint>,
    tracks: Vec<Track>,
    vias: Vec<Via>,
    graphics: Vec<BoardGraphic>,
    zones: Vec<BoardZone>,
}

impl BoardClipboard {
    /// True when no objects are stored.
    pub fn is_empty(&self) -> bool {
        self.footprints.is_empty()
            && self.tracks.is_empty()
            && self.vias.is_empty()
            && self.graphics.is_empty()
            && self.zones.is_empty()
    }

    /// Number of stored objects.
    pub fn len(&self) -> usize {
        self.footprints.len()
            + self.tracks.len()
            + self.vias.len()
            + self.graphics.len()
            + self.zones.len()
    }
}

#[derive(Debug, Clone)]
struct BoardDrag {
    origin: Point,
    delta: Point,
    selections: Vec<BoardSelection>,
}

#[derive(Debug, Clone)]
struct LiveRoute {
    start: Point,
    current_layer: u16,
    pending: RouteResult,
    cursor: Option<Point>,
    preview: Option<RouteResult>,
}

fn empty_route() -> RouteResult {
    RouteResult { tracks: Vec::new(), vias: Vec::new(), arcs: Vec::new() }
}

fn route_is_empty(route: &RouteResult) -> bool {
    route.tracks.is_empty() && route.vias.is_empty() && route.arcs.is_empty()
}

/// Headless board editor with snapshot undo and redo.
#[derive(Debug)]
pub struct TrackEditor {
    layer: u16,
    net_id: Uuid,
    width: f64,
    config: RouterConfig,
    pending_start: Option<Point>,
    placement: Option<Footprint>,
    selections: Vec<BoardSelection>,
    selection_filter: BoardSelectionFilter,
    drag: Option<BoardDrag>,
    live_route: Option<LiveRoute>,
    clipboard: BoardClipboard,
    draw_tool: Option<BoardDrawTool>,
    draw_points: Vec<Point>,
    undo_stack: Vec<PcbDesign>,
    redo_stack: Vec<PcbDesign>,
}

impl TrackEditor {
    /// Create an editor configured for `design`.
    ///
    /// The first copper layer is selected, the first assigned net becomes the
    /// current net, and the route width is at least the design's minimum track
    /// width. The routing grid is 0.1 mm so common 0.1 mm footprints can be
    /// reached without a gap.
    pub fn new(design: &PcbDesign) -> Self {
        let config = RouterConfig { grid: 0.1, max_expansions: 300_000, ..RouterConfig::default() };
        let mut editor = Self {
            layer: 0,
            net_id: Uuid::nil(),
            width: 0.25,
            config,
            pending_start: None,
            placement: None,
            selections: Vec::new(),
            selection_filter: BoardSelectionFilter::default(),
            drag: None,
            live_route: None,
            clipboard: BoardClipboard::default(),
            draw_tool: None,
            draw_points: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        };
        editor.reset(design);
        editor
    }

    /// Reset routing options and clear both history stacks for a new board.
    pub fn reset(&mut self, design: &PcbDesign) {
        self.layer = design.copper_layer_ids().first().copied().unwrap_or(0);
        self.net_id = design.net_ids().first().copied().unwrap_or(Uuid::nil());
        self.width = design.rules.min_track_width.max(0.25);
        self.pending_start = None;
        self.placement = None;
        self.selections.clear();
        self.drag = None;
        self.live_route = None;
        self.draw_points.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// Copper layer used for new routes.
    pub fn layer(&self) -> u16 {
        self.layer
    }

    /// Net assigned to new routes.
    pub fn net_id(&self) -> Uuid {
        self.net_id
    }

    /// Width of new tracks in millimetres.
    pub fn width(&self) -> f64 {
        self.width
    }

    /// Routing grid in millimetres.
    pub fn grid(&self) -> f64 {
        self.config.grid
    }

    /// Pending start point, if the first click has been made.
    pub fn pending_start(&self) -> Option<Point> {
        self.pending_start
    }

    /// Whether an edit can be undone.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether an edit can be redone.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Number of board snapshots available for undo.
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Corner style used for new routes.
    pub fn corner_style(&self) -> RouteCornerStyle {
        self.config.corner_style
    }

    /// Corner radius or chamfer distance in millimetres.
    pub fn corner_radius(&self) -> f64 {
        self.config.corner_radius
    }

    /// Select the route layer. A pending start is discarded.
    pub fn set_layer(&mut self, layer: u16) {
        self.layer = layer;
        self.pending_start = None;
        self.live_route = None;
    }

    /// Select the route net. A pending start is discarded.
    pub fn set_net(&mut self, net_id: Uuid) {
        self.net_id = net_id;
        self.pending_start = None;
        self.live_route = None;
    }

    /// Set the route width. Invalid widths are ignored.
    pub fn set_width(&mut self, width: f64) -> bool {
        if !width.is_finite() || width <= 0.0 {
            return false;
        }
        self.width = width;
        self.pending_start = None;
        self.live_route = None;
        true
    }

    /// Set the routing grid in millimetres. Invalid pitches are ignored.
    pub fn set_grid(&mut self, pitch_mm: f64) -> bool {
        if !pitch_mm.is_finite() || pitch_mm <= 0.0 {
            return false;
        }
        self.config.grid = pitch_mm;
        self.pending_start = None;
        self.live_route = None;
        true
    }

    /// Set the corner style for new routes.
    pub fn set_corner_style(&mut self, style: RouteCornerStyle) {
        self.config.corner_style = style;
        self.live_route = None;
    }

    /// Set the corner radius for new routes. Invalid values are ignored.
    pub fn set_corner_radius(&mut self, radius: f64) -> bool {
        if !radius.is_finite() || radius < 0.0 {
            return false;
        }
        self.config.corner_radius = radius;
        self.live_route = None;
        true
    }

    /// Create and select a declared board-local net as one undoable edit.
    pub fn create_net(&mut self, design: &mut PcbDesign, name: &str) -> Result<Uuid, NetEditError> {
        if name.trim().is_empty() {
            return Err(NetEditError::EmptyName);
        }
        let before = design.clone();
        let id = design.create_net(name).map_err(|error| match error {
            pcb::NetError::EmptyName => NetEditError::EmptyName,
            pcb::NetError::DuplicateName(name) => NetEditError::DuplicateName(name),
        })?;
        self.record_edit(before);
        self.set_net(id);
        Ok(id)
    }

    /// Set the first endpoint of a route.
    ///
    /// A click within [`PAD_SNAP_RADIUS`] of a pad uses the pad centre and, if
    /// the pad has one, the pad's net. Existing same-net tracks and vias are
    /// valid start points, so a route can form a T-junction.
    pub fn begin_route(
        &mut self,
        design: &PcbDesign,
        point: Point,
    ) -> Result<RouteClick, RouteEditError> {
        if !design.outline.contains_point(&point) {
            return Err(RouteEditError::OutsideBoard);
        }
        let (point, net_id) = match nearest_pad(design, point) {
            Some(pad) => (pad.center, pad.net_id),
            None => (point, None),
        };
        if let Some(net_id) = net_id {
            self.net_id = net_id;
        }
        if self.net_id.is_nil() {
            return Err(RouteEditError::MissingNet);
        }
        self.pending_start = Some(snap_point(point, self.config.grid));
        self.live_route = None;
        Ok(RouteClick::Started)
    }

    /// Route from the pending start to `point` and commit the result.
    ///
    /// The candidate board is checked with DRC before it replaces the current
    /// design. If routing or DRC fails, the board is left unchanged and the
    /// start point remains available for another attempt.
    pub fn route_to(
        &mut self,
        design: &mut PcbDesign,
        point: Point,
    ) -> Result<RouteClick, RouteEditError> {
        let start = self.pending_start.ok_or(RouteEditError::NotStarted)?;
        if !design.outline.contains_point(&point) {
            return Err(RouteEditError::OutsideBoard);
        }

        let (point, pad_net) = match nearest_pad(design, point) {
            Some(pad) => (pad.center, pad.net_id),
            None => (point, None),
        };
        if let Some(net_id) = pad_net {
            if self.net_id.is_nil() {
                self.net_id = net_id;
            } else if self.net_id != net_id {
                return Err(RouteEditError::PadNetMismatch);
            }
        }
        if self.net_id.is_nil() {
            return Err(RouteEditError::MissingNet);
        }

        let end = snap_point(point, self.config.grid);
        if start == end {
            return Err(RouteEditError::SamePoint);
        }

        let request =
            RouteRequest { net_id: self.net_id, start, end, layer: self.layer, width: self.width };
        let route = route_multilayer(&request, design, &self.config)?;

        let mut candidate = design.clone();
        candidate.tracks.extend(route.tracks.iter().cloned());
        candidate.vias.extend(route.vias.iter().cloned());
        candidate.arcs.extend(route.arcs.iter().cloned());
        let before = run_drc(design, &design.rules).violations.len();
        let after = run_drc(&candidate, &candidate.rules).violations.len();
        if after > before {
            return Err(RouteEditError::DrcRejected { violations: after - before });
        }

        push_bounded(&mut self.undo_stack, design.clone());
        self.redo_stack.clear();
        *design = candidate;
        self.pending_start = None;
        self.live_route = None;
        Ok(RouteClick::Routed { tracks: route.tracks.len(), vias: route.vias.len() })
    }

    /// Begin a live-route session at `point`. The board is not changed.
    ///
    /// The first click anchors the route. Later pointer movement calls
    /// [`Self::preview_route_at`]; the second click commits with
    /// [`Self::commit_live_route`].
    pub fn begin_live_route(
        &mut self,
        design: &PcbDesign,
        point: Point,
    ) -> Result<RouteClick, RouteEditError> {
        self.begin_route(design, point)?;
        let start = self.pending_start.expect("begin_route set a start");
        self.live_route = Some(LiveRoute {
            start,
            current_layer: self.layer,
            pending: empty_route(),
            cursor: None,
            preview: None,
        });
        Ok(RouteClick::Started)
    }

    /// Route a preview from the live-route start to `point` without changing
    /// the board. Each call replaces the previous preview.
    pub fn preview_route_at(
        &mut self,
        design: &PcbDesign,
        point: Point,
    ) -> Result<&RouteResult, RouteEditError> {
        let live = self.live_route.as_ref().cloned().ok_or(RouteEditError::NotStarted)?;
        let result = (|| -> Result<(Point, RouteResult), RouteEditError> {
            if !design.outline.contains_point(&point) {
                return Err(RouteEditError::OutsideBoard);
            }
            let (point, pad_net) = match nearest_pad(design, point) {
                Some(pad) => (pad.center, pad.net_id),
                None => (point, None),
            };
            if let Some(net_id) = pad_net {
                if self.net_id.is_nil() {
                    self.net_id = net_id;
                } else if self.net_id != net_id {
                    return Err(RouteEditError::PadNetMismatch);
                }
            }
            if self.net_id.is_nil() {
                return Err(RouteEditError::MissingNet);
            }
            let end = snap_point(point, self.config.grid);
            if end == live.start {
                return Err(RouteEditError::SamePoint);
            }
            let request = RouteRequest {
                net_id: self.net_id,
                start: live.start,
                end,
                layer: live.current_layer,
                width: self.width,
            };
            let leg = route_multilayer(&request, design, &self.config)?;
            let mut preview = live.pending.clone();
            preview.tracks.extend(leg.tracks);
            preview.vias.extend(leg.vias);
            preview.arcs.extend(leg.arcs);
            Ok((end, preview))
        })();
        match result {
            Ok((end, preview)) => {
                let live = self.live_route.as_mut().expect("live route was checked");
                live.cursor = Some(end);
                live.preview = Some(preview);
                Ok(live.preview.as_ref().expect("preview was assigned"))
            }
            Err(error) => {
                if let Some(live) = self.live_route.as_mut() {
                    live.cursor = None;
                    live.preview = None;
                }
                Err(error)
            }
        }
    }

    /// Copper layer of the active live-route session.
    pub fn live_route_layer(&self) -> Option<u16> {
        self.live_route.as_ref().map(|live| live.current_layer)
    }

    /// Current route preview, including copper from earlier layer switches.
    pub fn route_preview(&self) -> Option<&RouteResult> {
        let live = self.live_route.as_ref()?;
        if let Some(preview) = &live.preview {
            return Some(preview);
        }
        (!route_is_empty(&live.pending)).then_some(&live.pending)
    }

    /// Switch the live route to another copper layer at the preview endpoint.
    ///
    /// The copper routed so far and a connecting via become pending copper.
    /// The next preview continues from that via on the new layer. The board is
    /// not changed until [`Self::commit_live_route`].
    pub fn switch_live_layer(
        &mut self,
        design: &PcbDesign,
        target_layer: u16,
    ) -> Result<bool, RouteEditError> {
        let live = self.live_route.as_ref().cloned().ok_or(RouteEditError::NotStarted)?;
        if target_layer == live.current_layer || !design.copper_layer_ids().contains(&target_layer)
        {
            return Err(RouteEditError::InvalidLayer);
        }
        let Some(mut copper) = live.preview.clone() else {
            return Err(RouteEditError::NoPreview);
        };
        let Some(cursor) = live.cursor else {
            return Err(RouteEditError::NoPreview);
        };
        let copper_layers = design.copper_layer_ids();
        let (layer_start, layer_end) = if self.config.allow_blind_buried {
            (live.current_layer, target_layer)
        } else {
            (
                copper_layers.first().copied().unwrap_or(live.current_layer),
                copper_layers.last().copied().unwrap_or(target_layer),
            )
        };
        let via_id = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!(
                "route-layer-switch|{}|{}|{}|{}|{}|{}",
                design.id,
                self.net_id,
                cursor.x.to_bits(),
                cursor.y.to_bits(),
                layer_start,
                layer_end
            )
            .as_bytes(),
        );
        copper.vias.push(Via {
            id: via_id,
            net_id: Some(self.net_id),
            position: cursor,
            layer_start,
            layer_end,
            diameter: self.config.via_diameter,
            drill: self.config.via_drill,
        });
        let live = self.live_route.as_mut().expect("live route was checked");
        live.pending = copper;
        live.start = cursor;
        live.current_layer = target_layer;
        live.cursor = None;
        live.preview = None;
        self.layer = target_layer;
        self.pending_start = Some(cursor);
        Ok(true)
    }

    /// Commit the live-route preview as one undoable edit after DRC preflight.
    pub fn commit_live_route(
        &mut self,
        design: &mut PcbDesign,
    ) -> Result<RouteClick, RouteEditError> {
        let live = self.live_route.as_ref().cloned().ok_or(RouteEditError::NotStarted)?;
        let route = live
            .preview
            .or_else(|| (!route_is_empty(&live.pending)).then(|| live.pending.clone()))
            .ok_or(RouteEditError::NoPreview)?;
        let mut candidate = design.clone();
        candidate.tracks.extend(route.tracks.iter().cloned());
        candidate.vias.extend(route.vias.iter().cloned());
        candidate.arcs.extend(route.arcs.iter().cloned());
        let before = run_drc(design, &design.rules).violations.len();
        let after = run_drc(&candidate, &candidate.rules).violations.len();
        if after > before {
            return Err(RouteEditError::DrcRejected { violations: after - before });
        }
        self.record_edit(design.clone());
        *design = candidate;
        self.pending_start = None;
        self.live_route = None;
        Ok(RouteClick::Routed { tracks: route.tracks.len(), vias: route.vias.len() })
    }

    /// Delete the selected track and route its net between the same endpoints.
    ///
    /// The replacement route and all partial changes commit as one undo step.
    pub fn reroute_selected_track(
        &mut self,
        design: &mut PcbDesign,
    ) -> Result<RouteClick, RouteEditError> {
        let Some(BoardSelection::Track(id)) = self.selection() else {
            return Err(RouteEditError::NotTrack);
        };
        let result = delete_and_reroute(id, design, &self.config)?;
        let mut candidate = design.clone();
        result.apply_to(&mut candidate);
        let before = run_drc(design, &design.rules).violations.len();
        let after = run_drc(&candidate, &candidate.rules).violations.len();
        if after > before {
            return Err(RouteEditError::DrcRejected { violations: after - before });
        }
        self.record_edit(design.clone());
        *design = candidate;
        self.pending_start = None;
        self.live_route = None;
        if let Some(first) = result.route.tracks.first() {
            self.selections = vec![BoardSelection::Track(first.id)];
        } else {
            self.selections.clear();
        }
        Ok(RouteClick::Routed { tracks: result.route.tracks.len(), vias: result.route.vias.len() })
    }

    /// Discard a pending start point and any live-route preview.
    pub fn cancel_route(&mut self) {
        self.pending_start = None;
        self.live_route = None;
    }

    /// Restore the board before the most recent committed edit.
    pub fn undo(&mut self, design: &mut PcbDesign) -> bool {
        let Some(previous) = self.undo_stack.pop() else {
            return false;
        };
        self.pending_start = None;
        self.live_route = None;
        self.drag = None;
        self.draw_points.clear();
        let current = std::mem::replace(design, previous);
        self.redo_stack.push(current);
        self.prune_selection(design);
        true
    }

    /// Reapply the most recently undone edit.
    pub fn redo(&mut self, design: &mut PcbDesign) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.pending_start = None;
        self.live_route = None;
        self.drag = None;
        self.draw_points.clear();
        let current = std::mem::replace(design, next);
        push_bounded(&mut self.undo_stack, current);
        self.prune_selection(design);
        true
    }

    /// The primary (most recently selected) board object.
    pub fn selection(&self) -> Option<BoardSelection> {
        self.selections.last().copied()
    }

    /// Every selected object in selection order.
    pub fn selections(&self) -> &[BoardSelection] {
        &self.selections
    }

    /// Number of selected objects.
    pub fn selection_count(&self) -> usize {
        self.selections.len()
    }

    /// Whether `selection` is part of the current selection.
    pub fn is_selected(&self, selection: BoardSelection) -> bool {
        self.selections.contains(&selection)
    }

    /// Select a footprint by its stable id, replacing the current selection.
    pub fn select_footprint(&mut self, id: Uuid) {
        self.selections = vec![BoardSelection::Footprint(id)];
    }

    /// Select one object, replacing the current selection.
    pub fn select_object(&mut self, selection: BoardSelection) {
        self.selections = vec![selection];
    }

    /// Clear the current selection.
    pub fn clear_selection(&mut self) {
        self.selections.clear();
    }

    /// Selection filter for clicks and rectangles.
    pub fn selection_filter(&self) -> BoardSelectionFilter {
        self.selection_filter
    }

    /// Replace the selection filter and prune selections that no longer pass.
    pub fn set_selection_filter(&mut self, filter: BoardSelectionFilter) {
        self.selection_filter = filter;
        self.selections.retain(|selection| filter.allows(*selection));
    }

    fn hit_at(&self, design: &PcbDesign, point: Point, tolerance: f64) -> Option<BoardSelection> {
        if !point.x.is_finite() || !point.y.is_finite() {
            return None;
        }
        let tolerance = if tolerance.is_finite() { tolerance.max(0.0) } else { 0.0 };
        if self.selection_filter.vias
            && let Some(via) =
                design.vias.iter().rev().find(|via| geometry::via_hit(via, &point, tolerance))
        {
            return Some(BoardSelection::Via(via.id));
        }
        if self.selection_filter.footprints
            && let Some(footprint) = design
                .footprints
                .iter()
                .rev()
                .find(|footprint| geometry::footprint_hit(footprint, &point, tolerance))
        {
            return Some(BoardSelection::Footprint(footprint.id));
        }
        if self.selection_filter.tracks
            && let Some(track) = design
                .tracks
                .iter()
                .rev()
                .find(|track| geometry::track_hit(track, &point, tolerance))
        {
            return Some(BoardSelection::Track(track.id));
        }
        if self.selection_filter.graphics
            && let Some(graphic) = design
                .graphics
                .iter()
                .rev()
                .find(|graphic| geometry::board_graphic_hit(graphic, &point, tolerance))
        {
            return Some(BoardSelection::Graphic(graphic.id));
        }
        if self.selection_filter.zones
            && let Some(zone) =
                design.zones.iter().rev().find(|zone| geometry::zone_hit(zone, &point, tolerance))
        {
            return Some(BoardSelection::Zone(zone.id));
        }
        None
    }

    /// Select the object nearest `point`, within `tolerance` millimetres.
    ///
    /// Vias take priority over footprints, and footprints over tracks. A click
    /// that hits nothing clears the selection and returns `None`.
    pub fn select_at(
        &mut self,
        design: &PcbDesign,
        point: Point,
        tolerance: f64,
    ) -> Option<BoardSelection> {
        let hit = self.hit_at(design, point, tolerance);
        self.selections = hit.into_iter().collect();
        hit
    }

    /// Add or toggle the object under `point` when `additive` is true; replace
    /// the selection otherwise. Returns the hit object, if any.
    pub fn select_at_additive(
        &mut self,
        design: &PcbDesign,
        point: Point,
        tolerance: f64,
        additive: bool,
    ) -> Option<BoardSelection> {
        let hit = self.hit_at(design, point, tolerance)?;
        if additive {
            if let Some(index) = self.selections.iter().position(|item| *item == hit) {
                self.selections.remove(index);
                return None;
            }
            self.selections.push(hit);
        } else {
            self.selections = vec![hit];
        }
        Some(hit)
    }

    /// Select all filtered objects fully enclosed by a rectangle.
    ///
    /// `first` and `second` are opposite corners in board millimetres. The
    /// rectangle also selects a single object hit exactly when its bounds are
    /// degenerate. Returns the total selection count after the operation.
    pub fn select_in_rect(
        &mut self,
        design: &PcbDesign,
        first: Point,
        second: Point,
        additive: bool,
    ) -> usize {
        if !additive {
            self.selections.clear();
        }
        for selection in self.objects_in_rect(design, first, second) {
            if !self.selections.contains(&selection) {
                self.selections.push(selection);
            }
        }
        self.selections.len()
    }

    /// Filtered objects fully enclosed by a board-space rectangle.
    pub fn objects_in_rect(
        &self,
        design: &PcbDesign,
        first: Point,
        second: Point,
    ) -> Vec<BoardSelection> {
        let mut selected = Vec::new();
        if self.selection_filter.footprints {
            for footprint in &design.footprints {
                let bounds = geometry::footprint_bounds(footprint);
                if bounds_inside_rect(bounds, first, second) {
                    selected.push(BoardSelection::Footprint(footprint.id));
                }
            }
        }
        if self.selection_filter.tracks {
            for track in &design.tracks {
                if let Some(bounds) = geometry::track_bounds(track)
                    && bounds_inside_rect(bounds, first, second)
                {
                    selected.push(BoardSelection::Track(track.id));
                }
            }
        }
        if self.selection_filter.vias {
            for via in &design.vias {
                if let Some(bounds) = geometry::via_bounds(via)
                    && bounds_inside_rect(bounds, first, second)
                {
                    selected.push(BoardSelection::Via(via.id));
                }
            }
        }
        if self.selection_filter.graphics {
            for graphic in &design.graphics {
                if let Some(bounds) = geometry::board_graphic_bounds(graphic)
                    && bounds_inside_rect(bounds, first, second)
                {
                    selected.push(BoardSelection::Graphic(graphic.id));
                }
            }
        }
        if self.selection_filter.zones {
            for zone in &design.zones {
                if let Some(bounds) = geometry::zone_bounds(zone)
                    && bounds_inside_rect(bounds, first, second)
                {
                    selected.push(BoardSelection::Zone(zone.id));
                }
            }
        }
        selected
    }

    /// Select every filtered object on the board.
    pub fn select_all(&mut self, design: &PcbDesign) -> usize {
        self.selections.clear();
        if self.selection_filter.footprints {
            self.selections.extend(
                design.footprints.iter().map(|footprint| BoardSelection::Footprint(footprint.id)),
            );
        }
        if self.selection_filter.tracks {
            self.selections
                .extend(design.tracks.iter().map(|track| BoardSelection::Track(track.id)));
        }
        if self.selection_filter.vias {
            self.selections.extend(design.vias.iter().map(|via| BoardSelection::Via(via.id)));
        }
        if self.selection_filter.graphics {
            self.selections
                .extend(design.graphics.iter().map(|graphic| BoardSelection::Graphic(graphic.id)));
        }
        if self.selection_filter.zones {
            self.selections.extend(design.zones.iter().map(|zone| BoardSelection::Zone(zone.id)));
        }
        self.selections.len()
    }

    /// Select every track and via assigned to `net_id`.
    pub fn select_net(&mut self, design: &PcbDesign, net_id: Uuid) -> usize {
        self.selections.clear();
        if self.selection_filter.tracks {
            self.selections.extend(
                design
                    .tracks
                    .iter()
                    .filter(|track| track.net_id == net_id)
                    .map(|track| BoardSelection::Track(track.id)),
            );
        }
        if self.selection_filter.vias {
            self.selections.extend(
                design
                    .vias
                    .iter()
                    .filter(|via| via.net_id == Some(net_id))
                    .map(|via| BoardSelection::Via(via.id)),
            );
        }
        if self.selection_filter.zones {
            self.selections.extend(
                design
                    .zones
                    .iter()
                    .filter(|zone| zone.net_id == Some(net_id))
                    .map(|zone| BoardSelection::Zone(zone.id)),
            );
        }
        self.selections.len()
    }

    fn prune_selection(&mut self, design: &PcbDesign) {
        self.selections.retain(|selection| selection_exists(design, *selection));
    }

    /// Move every selected object by a board-space delta.
    ///
    /// The move is one undoable edit with DRC preflight. A zero delta is
    /// accepted without recording history.
    pub fn move_selected(
        &mut self,
        design: &mut PcbDesign,
        dx: f64,
        dy: f64,
    ) -> Result<BoardSelection, SelectionEditError> {
        if !dx.is_finite() || !dy.is_finite() {
            return Err(SelectionEditError::InvalidDelta);
        }
        let selection = self.selection().ok_or(SelectionEditError::NoSelection)?;
        if dx == 0.0 && dy == 0.0 {
            return Ok(selection);
        }
        let selections = self.selections.clone();
        let mut candidate = design.clone();
        translate_selections(&mut candidate, &selections, dx, dy)?;
        self.apply_candidate(design, candidate)?;
        Ok(selection)
    }

    /// Start a drag preview if `point` hits a selectable object.
    ///
    /// The hit object becomes the selection when it was not already selected.
    /// The board is not changed until [`Self::commit_drag`].
    pub fn begin_drag_at(&mut self, design: &PcbDesign, point: Point, tolerance: f64) -> bool {
        let Some(hit) = self.hit_at(design, point, tolerance) else {
            self.drag = None;
            return false;
        };
        if !self.selections.contains(&hit) {
            self.selections = vec![hit];
        }
        self.drag = Some(BoardDrag {
            origin: point,
            delta: Point::default(),
            selections: self.selections.clone(),
        });
        true
    }

    /// Update the drag preview delta without changing the board.
    ///
    /// When `snap` is true the delta is rounded to `grid` millimetres.
    pub fn preview_drag(&mut self, point: Point, snap: bool, grid: f64) -> bool {
        if !point.x.is_finite() || !point.y.is_finite() {
            return false;
        }
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        let mut dx = point.x - drag.origin.x;
        let mut dy = point.y - drag.origin.y;
        if snap {
            if !grid.is_finite() || grid <= 0.0 {
                return false;
            }
            dx = (dx / grid).round() * grid;
            dy = (dy / grid).round() * grid;
        }
        if !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        drag.delta = Point::new(dx, dy);
        true
    }

    /// Current drag preview delta, or zero when not dragging.
    pub fn drag_delta(&self) -> Point {
        self.drag.as_ref().map(|drag| drag.delta).unwrap_or_default()
    }

    /// Whether a drag preview is active.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Commit the active drag preview as one undoable edit.
    pub fn commit_drag(&mut self, design: &mut PcbDesign) -> Result<usize, SelectionEditError> {
        let drag = self.drag.take().ok_or(SelectionEditError::NoSelection)?;
        if drag.delta.x == 0.0 && drag.delta.y == 0.0 {
            return Ok(0);
        }
        let mut candidate = design.clone();
        translate_selections(&mut candidate, &drag.selections, drag.delta.x, drag.delta.y)?;
        self.apply_candidate(design, candidate)?;
        Ok(drag.selections.len())
    }

    /// Cancel the drag preview without changing the board.
    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }

    /// Rotate every selected footprint in 90-degree steps.
    ///
    /// Returns the primary footprint's normalized rotation in degrees. A
    /// selection containing a track or via reports
    /// [`SelectionEditError::NotRotatable`].
    pub fn rotate_selected(
        &mut self,
        design: &mut PcbDesign,
        quarter_turns: i32,
    ) -> Result<f64, SelectionEditError> {
        let primary = self.selection().ok_or(SelectionEditError::NoSelection)?;
        if self
            .selections
            .iter()
            .any(|selection| !matches!(selection, BoardSelection::Footprint(_)))
        {
            return Err(SelectionEditError::NotRotatable);
        }
        let mut candidate = design.clone();
        let mut rotation = 0.0;
        for selection in self.selections.clone() {
            let BoardSelection::Footprint(id) = selection else {
                return Err(SelectionEditError::NotRotatable);
            };
            let index = candidate.footprint_index(id).ok_or(SelectionEditError::MissingObject)?;
            candidate.footprints[index].rotate_by(90.0 * quarter_turns as f64);
            if selection == primary {
                rotation = candidate.footprints[index].rotation;
            }
        }
        self.record_edit(design.clone());
        *design = candidate;
        Ok(rotation)
    }

    /// Move every selected footprint to the other board side.
    ///
    /// Returns the primary footprint's new layer name. A selection containing
    /// a track or via reports [`SelectionEditError::NotFlippable`].
    pub fn flip_selected(&mut self, design: &mut PcbDesign) -> Result<String, SelectionEditError> {
        let primary = self.selection().ok_or(SelectionEditError::NoSelection)?;
        if self
            .selections
            .iter()
            .any(|selection| !matches!(selection, BoardSelection::Footprint(_)))
        {
            return Err(SelectionEditError::NotFlippable);
        }
        let mut candidate = design.clone();
        let mut layer = String::new();
        for selection in self.selections.clone() {
            let BoardSelection::Footprint(id) = selection else {
                return Err(SelectionEditError::NotFlippable);
            };
            let index = candidate.footprint_index(id).ok_or(SelectionEditError::MissingObject)?;
            candidate.footprints[index].flip();
            if selection == primary {
                layer = candidate.footprints[index].layer.clone();
            }
        }
        self.record_edit(design.clone());
        *design = candidate;
        Ok(layer)
    }

    /// Delete every selected object and clear the selection.
    pub fn delete_selected(
        &mut self,
        design: &mut PcbDesign,
    ) -> Result<BoardSelection, SelectionEditError> {
        let primary = self.selection().ok_or(SelectionEditError::NoSelection)?;
        for selection in &self.selections {
            if !selection_exists(design, *selection) {
                self.prune_selection(design);
                return Err(SelectionEditError::MissingObject);
            }
        }
        let before = design.clone();
        for selection in self.selections.clone() {
            match selection {
                BoardSelection::Footprint(id) => {
                    if let Some(index) = design.footprint_index(id) {
                        design.footprints.remove(index);
                    }
                }
                BoardSelection::Track(id) => {
                    if let Some(position) = design.tracks.iter().position(|track| track.id == id) {
                        design.tracks.remove(position);
                    }
                }
                BoardSelection::Via(id) => {
                    if let Some(position) = design.vias.iter().position(|via| via.id == id) {
                        design.vias.remove(position);
                    }
                }
                BoardSelection::Graphic(id) => {
                    if let Some(position) =
                        design.graphics.iter().position(|graphic| graphic.id == id)
                    {
                        design.graphics.remove(position);
                    }
                }
                BoardSelection::Zone(id) => {
                    if let Some(position) = design.zones.iter().position(|zone| zone.id == id) {
                        design.zones.remove(position);
                    }
                }
            }
        }
        self.record_edit(before);
        self.selections.clear();
        Ok(primary)
    }

    /// Update a footprint's reference, value, position and/or rotation.
    pub fn update_footprint_properties(
        &mut self,
        design: &mut PcbDesign,
        id: Uuid,
        update: FootprintUpdate,
    ) -> Result<(), SelectionEditError> {
        let mut candidate = design.clone();
        candidate.update_footprint(id, &update).map_err(SelectionEditError::BoardEdit)?;
        if update.position.is_some() {
            let footprint =
                candidate.footprint_by_id(id).ok_or(SelectionEditError::MissingObject)?;
            if !geometry::footprint_inside_board(&candidate, footprint) {
                return Err(SelectionEditError::OutsideBoard);
            }
        }
        self.apply_candidate(design, candidate)
    }

    /// Update one pad's number, position, size, rotation, type or net.
    pub fn update_pad_properties(
        &mut self,
        design: &mut PcbDesign,
        footprint_id: Uuid,
        pad_index: usize,
        update: PadUpdate,
    ) -> Result<(), SelectionEditError> {
        let mut candidate = design.clone();
        candidate
            .update_pad(footprint_id, pad_index, &update)
            .map_err(SelectionEditError::BoardEdit)?;
        self.apply_candidate(design, candidate)
    }

    /// Update a track's net, layer, width and/or path.
    pub fn update_track_properties(
        &mut self,
        design: &mut PcbDesign,
        id: Uuid,
        update: TrackUpdate,
    ) -> Result<(), SelectionEditError> {
        let mut candidate = design.clone();
        candidate.update_track(id, &update).map_err(SelectionEditError::BoardEdit)?;
        self.apply_candidate(design, candidate)
    }

    /// Update a via's net, position, span, diameter and/or drill.
    pub fn update_via_properties(
        &mut self,
        design: &mut PcbDesign,
        id: Uuid,
        update: ViaUpdate,
    ) -> Result<(), SelectionEditError> {
        let mut candidate = design.clone();
        candidate.update_via(id, &update).map_err(SelectionEditError::BoardEdit)?;
        self.apply_candidate(design, candidate)
    }

    /// Active board drawing tool, if any.
    pub fn draw_tool(&self) -> Option<BoardDrawTool> {
        self.draw_tool
    }

    /// Points already clicked with the active drawing tool.
    pub fn draw_points(&self) -> &[Point] {
        &self.draw_points
    }

    /// Choose the active drawing tool, or `None` to leave drawing mode.
    ///
    /// Changing the tool clears unfinished points. Pending routes, drags and
    /// footprint placements are cancelled so only one tool is active.
    pub fn set_draw_tool(&mut self, tool: Option<BoardDrawTool>) {
        if self.draw_tool != tool {
            self.draw_points.clear();
        }
        self.draw_tool = tool;
        self.pending_start = None;
        self.live_route = None;
        self.drag = None;
    }

    /// Discard unfinished points but keep the active drawing tool.
    pub fn cancel_draw(&mut self) {
        self.draw_points.clear();
    }

    /// Handle one drawing-tool click at `point` in board millimetres.
    ///
    /// Polygon tools add a point and return `None`. Point-pair, arc and text
    /// tools commit their graphic as one undoable edit and return its
    /// selection. The board is unchanged until a shape finishes.
    pub fn draw_click(
        &mut self,
        design: &mut PcbDesign,
        point: Point,
    ) -> Result<Option<BoardSelection>, SelectionEditError> {
        let Some(tool) = self.draw_tool else {
            return Err(SelectionEditError::IncompleteShape);
        };
        if !point.x.is_finite() || !point.y.is_finite() {
            return Err(SelectionEditError::InvalidDelta);
        }
        match tool {
            BoardDrawTool::Zone | BoardDrawTool::Keepout | BoardDrawTool::Polygon => {
                if self.draw_points.last().is_none_or(|last| last.distance_to(&point) > 1e-9) {
                    self.draw_points.push(point);
                }
                Ok(None)
            }
            BoardDrawTool::Text => {
                self.draw_points.clear();
                self.commit_graphic(
                    design,
                    BoardGraphicKind::Text {
                        text: "TEXT".to_string(),
                        position: point,
                        rotation: 0.0,
                    },
                )
                .map(Some)
            }
            BoardDrawTool::Line | BoardDrawTool::Rectangle | BoardDrawTool::Circle => {
                if self.draw_points.is_empty() {
                    self.draw_points.push(point);
                    return Ok(None);
                }
                let first = self.draw_points.remove(0);
                self.draw_points.clear();
                let kind = match tool {
                    BoardDrawTool::Line => BoardGraphicKind::Line { start: first, end: point },
                    BoardDrawTool::Rectangle => {
                        BoardGraphicKind::Rectangle { start: first, end: point }
                    }
                    BoardDrawTool::Circle => BoardGraphicKind::Circle { center: first, end: point },
                    _ => unreachable!(),
                };
                self.commit_graphic(design, kind).map(Some)
            }
            BoardDrawTool::Arc => {
                if self.draw_points.len() < 2 {
                    self.draw_points.push(point);
                    return Ok(None);
                }
                let start = self.draw_points[0];
                let mid = self.draw_points[1];
                self.draw_points.clear();
                self.commit_graphic(design, BoardGraphicKind::Arc { start, mid, end: point })
                    .map(Some)
            }
        }
    }

    /// Finish the active polygon or zone tool with its collected points.
    ///
    /// At least three points are required. The new zone or graphic becomes the
    /// selection and is one undoable, DRC-preflighted edit.
    pub fn finish_draw(
        &mut self,
        design: &mut PcbDesign,
    ) -> Result<BoardSelection, SelectionEditError> {
        let Some(tool) = self.draw_tool else {
            return Err(SelectionEditError::IncompleteShape);
        };
        if !tool.is_polygon() || self.draw_points.len() < 3 {
            return Err(SelectionEditError::IncompleteShape);
        }
        let points = self.draw_points.clone();
        let selection = if tool.is_zone() {
            let mut candidate = design.clone();
            let layers = if tool == BoardDrawTool::Keepout {
                let copper = candidate.copper_layer_ids();
                if copper.is_empty() {
                    candidate.layers.iter().map(|layer| layer.id).collect()
                } else {
                    copper
                }
            } else {
                vec![self.layer]
            };
            let net_id = if tool == BoardDrawTool::Zone
                && !self.net_id.is_nil()
                && candidate.nets.iter().any(|net| net.id == self.net_id)
            {
                Some(self.net_id)
            } else {
                None
            };
            let zone = BoardZone {
                net_id,
                layers,
                polygons: vec![points],
                keepout: (tool == BoardDrawTool::Keepout).then_some(ZoneKeepout {
                    tracks: true,
                    vias: true,
                    pads: true,
                    copper_pour: true,
                    footprints: false,
                }),
                ..BoardZone::default()
            };
            let id = candidate.add_zone(zone).map_err(SelectionEditError::BoardEdit)?;
            self.apply_candidate(design, candidate)?;
            BoardSelection::Zone(id)
        } else {
            self.commit_graphic(design, BoardGraphicKind::Polygon { points })?
        };
        self.draw_points.clear();
        self.selections = vec![selection];
        Ok(selection)
    }

    fn commit_graphic(
        &mut self,
        design: &mut PcbDesign,
        kind: BoardGraphicKind,
    ) -> Result<BoardSelection, SelectionEditError> {
        let layer = default_graphic_layer(design);
        let graphic = BoardGraphic {
            kind,
            layer,
            width: 0.15,
            fill: String::new(),
            ..BoardGraphic::default()
        };
        let mut candidate = design.clone();
        let id = candidate.add_graphic(graphic).map_err(SelectionEditError::BoardEdit)?;
        self.apply_candidate(design, candidate)?;
        let selection = BoardSelection::Graphic(id);
        self.selections = vec![selection];
        Ok(selection)
    }

    /// Repour every copper zone and replace its fills as one undoable edit.
    ///
    /// Returns the number of filled zones, or zero when the fills did not
    /// change. Clearance evidence comes from the DRC preflight, so a pour that
    /// adds new violations is rejected.
    pub fn pour_zones(&mut self, design: &mut PcbDesign) -> Result<usize, SelectionEditError> {
        let mut candidate = design.clone();
        let count =
            fill_zones(&mut candidate, PourConfig::default()).map_err(SelectionEditError::Pour)?;
        if candidate == *design {
            return Ok(0);
        }
        self.apply_candidate(design, candidate)?;
        Ok(count)
    }

    /// Assign references from footprint positions as one undoable edit.
    ///
    /// Returns the `(old reference, new reference)` pairs that changed.
    pub fn reannotate_geographically(
        &mut self,
        design: &mut PcbDesign,
        options: pcb::GeographicReannotationOptions,
    ) -> Result<Vec<(String, String)>, SelectionEditError> {
        let mut candidate = design.clone();
        let changes = pcb::reannotate_geographically(&mut candidate, options);
        if changes.is_empty() {
            return Ok(changes);
        }
        self.apply_candidate(design, candidate)?;
        Ok(changes)
    }

    /// Update a zone or rule area with validated semantic edits.
    pub fn update_zone_properties(
        &mut self,
        design: &mut PcbDesign,
        id: Uuid,
        update: ZoneUpdate,
    ) -> Result<(), SelectionEditError> {
        let mut candidate = design.clone();
        candidate.update_zone(id, &update).map_err(SelectionEditError::BoardEdit)?;
        self.apply_candidate(design, candidate)
    }

    /// Update a board graphic with validated semantic edits.
    pub fn update_graphic_properties(
        &mut self,
        design: &mut PcbDesign,
        id: Uuid,
        update: GraphicUpdate,
    ) -> Result<(), SelectionEditError> {
        let mut candidate = design.clone();
        candidate.update_graphic(id, &update).map_err(SelectionEditError::BoardEdit)?;
        self.apply_candidate(design, candidate)
    }

    /// Replace the board outline with one validated simple polygon.
    pub fn update_outline(
        &mut self,
        design: &mut PcbDesign,
        points: &[Point],
    ) -> Result<(), SelectionEditError> {
        let mut candidate = design.clone();
        candidate.update_outline(points).map_err(SelectionEditError::BoardEdit)?;
        self.apply_candidate(design, candidate)
    }

    /// Replace global DRC rules, net classes, custom rules and differential pairs.
    ///
    /// Constraint edits are not blocked by the DRC preflight because stricter
    /// rules are expected to reveal new findings in the report instead.
    pub fn update_board_setup(
        &mut self,
        design: &mut PcbDesign,
        rules: DrcRules,
        net_classes: Vec<NetClass>,
        custom_rules: Vec<CustomRule>,
        differential_pairs: Vec<DifferentialPair>,
    ) -> Result<(), SelectionEditError> {
        let mut candidate = design.clone();
        candidate.update_rules(rules).map_err(SelectionEditError::Constraint)?;
        candidate
            .set_constraints(net_classes, custom_rules, differential_pairs)
            .map_err(SelectionEditError::Constraint)?;
        if candidate == *design {
            return Ok(());
        }
        self.record_edit(design.clone());
        *design = candidate;
        Ok(())
    }

    /// Copy the selected objects into the editor clipboard.
    pub fn copy_selection(&mut self, design: &PcbDesign) -> usize {
        let snapshot = snapshot_selection(design, &self.selections);
        let count = snapshot.len();
        if count > 0 {
            self.clipboard = snapshot;
        }
        count
    }

    /// Copy the selected objects and delete them as one undoable edit.
    pub fn cut_selection(&mut self, design: &mut PcbDesign) -> Result<usize, SelectionEditError> {
        let snapshot = snapshot_selection(design, &self.selections);
        let count = snapshot.len();
        if count == 0 {
            return Err(SelectionEditError::NoSelection);
        }
        self.delete_selected(design)?;
        self.clipboard = snapshot;
        Ok(count)
    }

    /// Paste clipboard objects at an offset as one undoable edit.
    ///
    /// Pasted footprints get fresh stable ids and unique references. The pasted
    /// objects become the selection.
    pub fn paste_clipboard(
        &mut self,
        design: &mut PcbDesign,
        offset: Point,
    ) -> Result<Vec<BoardSelection>, SelectionEditError> {
        let clipboard = self.clipboard.clone();
        self.paste_snapshot(design, &clipboard, offset)
    }

    /// Duplicate the selected objects at an offset without changing the clipboard.
    pub fn duplicate_selection(
        &mut self,
        design: &mut PcbDesign,
        offset: Point,
    ) -> Result<Vec<BoardSelection>, SelectionEditError> {
        if self.selections.is_empty() {
            return Err(SelectionEditError::NoSelection);
        }
        let snapshot = snapshot_selection(design, &self.selections);
        self.paste_snapshot(design, &snapshot, offset)
    }

    /// Whether the editor clipboard holds objects.
    pub fn clipboard(&self) -> &BoardClipboard {
        &self.clipboard
    }

    /// Align at least two selected objects to the selection bounds.
    ///
    /// Returns the number of moved objects and commits one undoable edit.
    pub fn align_selected(
        &mut self,
        design: &mut PcbDesign,
        alignment: BoardAlign,
    ) -> Result<usize, SelectionEditError> {
        if self.selections.len() < 2 {
            return Err(SelectionEditError::TooFewSelected { required: 2 });
        }
        let selections = self.selections.clone();
        let bounds = selection_bounds(design, &selections)?;
        let union = union_bounds(&bounds);
        let union_center = bounds_center(union);
        let mut candidate = design.clone();
        let mut moved = 0usize;
        for (selection, item_bounds) in selections.iter().zip(bounds.iter()) {
            let center = bounds_center(*item_bounds);
            let (dx, dy) = match alignment {
                BoardAlign::Left => (union[0] - item_bounds[0], 0.0),
                BoardAlign::HorizontalCenter => (union_center.x - center.x, 0.0),
                BoardAlign::Right => (union[2] - item_bounds[2], 0.0),
                BoardAlign::Top => (0.0, union[1] - item_bounds[1]),
                BoardAlign::VerticalCenter => (0.0, union_center.y - center.y),
                BoardAlign::Bottom => (0.0, union[3] - item_bounds[3]),
            };
            if dx.abs() <= 1e-12 && dy.abs() <= 1e-12 {
                continue;
            }
            translate_object(&mut candidate, *selection, dx, dy)?;
            moved += 1;
        }
        if moved == 0 {
            return Ok(0);
        }
        self.apply_candidate(design, candidate)?;
        Ok(moved)
    }

    /// Distribute at least three selected objects by centre along one axis.
    ///
    /// The outer two objects stay fixed and interior centres are spaced evenly.
    pub fn distribute_selected(
        &mut self,
        design: &mut PcbDesign,
        axis: BoardDistribute,
    ) -> Result<usize, SelectionEditError> {
        if self.selections.len() < 3 {
            return Err(SelectionEditError::TooFewSelected { required: 3 });
        }
        let selections = self.selections.clone();
        let bounds = selection_bounds(design, &selections)?;
        let centers: Vec<Point> = bounds.iter().map(|bounds| bounds_center(*bounds)).collect();
        let mut order: Vec<usize> = (0..selections.len()).collect();
        order.sort_by(|left, right| {
            let (a, b) = match axis {
                BoardDistribute::Horizontal => (centers[*left].x, centers[*right].x),
                BoardDistribute::Vertical => (centers[*left].y, centers[*right].y),
            };
            a.total_cmp(&b).then_with(|| left.cmp(right))
        });
        let first = match axis {
            BoardDistribute::Horizontal => centers[order[0]].x,
            BoardDistribute::Vertical => centers[order[0]].y,
        };
        let last = match axis {
            BoardDistribute::Horizontal => centers[*order.last().unwrap()].x,
            BoardDistribute::Vertical => centers[*order.last().unwrap()].y,
        };
        let steps = (order.len() - 1) as f64;
        let mut candidate = design.clone();
        let mut moved = 0usize;
        for (position, index) in order.iter().enumerate().skip(1).take(order.len() - 2) {
            let target = first + (last - first) * position as f64 / steps;
            let (dx, dy) = match axis {
                BoardDistribute::Horizontal => (target - centers[*index].x, 0.0),
                BoardDistribute::Vertical => (0.0, target - centers[*index].y),
            };
            if dx.abs() <= 1e-12 && dy.abs() <= 1e-12 {
                continue;
            }
            translate_object(&mut candidate, selections[*index], dx, dy)?;
            moved += 1;
        }
        if moved == 0 {
            return Ok(0);
        }
        self.apply_candidate(design, candidate)?;
        Ok(moved)
    }

    fn paste_snapshot(
        &mut self,
        design: &mut PcbDesign,
        clipboard: &BoardClipboard,
        offset: Point,
    ) -> Result<Vec<BoardSelection>, SelectionEditError> {
        if clipboard.is_empty() {
            return Err(SelectionEditError::NoSelection);
        }
        if !offset.x.is_finite() || !offset.y.is_finite() {
            return Err(SelectionEditError::InvalidDelta);
        }
        let mut candidate = design.clone();
        let mut ids: HashSet<Uuid> = all_ids(&candidate);
        let mut pasted = Vec::new();

        for footprint in &clipboard.footprints {
            let mut copy = footprint.clone();
            copy.id = fresh_id(&candidate.id, footprint.id, "footprint", &mut ids);
            copy.reference_designator = next_free_reference(
                &candidate,
                &reference_prefix_of(&footprint.reference_designator),
            );
            copy.position = Point::new(copy.position.x + offset.x, copy.position.y + offset.y);
            if !copy.position.x.is_finite() || !copy.position.y.is_finite() {
                return Err(SelectionEditError::InvalidDelta);
            }
            for pad in &copy.pad_positions {
                if let Some(net_id) = pad.net_id {
                    if net_id.is_nil() || !candidate.nets.iter().any(|net| net.id == net_id) {
                        return Err(SelectionEditError::BoardEdit(
                            pcb::BoardEditError::UnknownNet(net_id),
                        ));
                    }
                }
            }
            let id = copy.id;
            candidate.footprints.push(copy);
            pasted.push(BoardSelection::Footprint(id));
        }
        for track in &clipboard.tracks {
            let mut copy = track.clone();
            copy.id = fresh_id(&candidate.id, track.id, "track", &mut ids);
            for point in &mut copy.path {
                *point = Point::new(point.x + offset.x, point.y + offset.y);
            }
            let id = copy.id;
            candidate.tracks.push(copy);
            pasted.push(BoardSelection::Track(id));
        }
        for via in &clipboard.vias {
            let mut copy = via.clone();
            copy.id = fresh_id(&candidate.id, via.id, "via", &mut ids);
            copy.position = Point::new(copy.position.x + offset.x, copy.position.y + offset.y);
            let id = copy.id;
            candidate.vias.push(copy);
            pasted.push(BoardSelection::Via(id));
        }
        for graphic in &clipboard.graphics {
            let mut copy = graphic.clone();
            copy.id = fresh_id(&candidate.id, graphic.id, "graphic", &mut ids);
            translate_graphic_kind(&mut copy.kind, offset.x, offset.y)?;
            let id = copy.id;
            candidate.graphics.push(copy);
            pasted.push(BoardSelection::Graphic(id));
        }
        for zone in &clipboard.zones {
            let mut copy = zone.clone();
            copy.id = fresh_id(&candidate.id, zone.id, "zone", &mut ids);
            translate_zone(&mut copy, offset.x, offset.y)?;
            copy.fills.clear();
            let id = copy.id;
            candidate.zones.push(copy);
            pasted.push(BoardSelection::Zone(id));
        }

        self.apply_candidate(design, candidate)?;
        self.selections = pasted.clone();
        Ok(pasted)
    }

    fn apply_candidate(
        &mut self,
        design: &mut PcbDesign,
        candidate: PcbDesign,
    ) -> Result<(), SelectionEditError> {
        let before = run_drc(design, &design.rules).violations.len();
        let after = run_drc(&candidate, &candidate.rules).violations.len();
        if after > before {
            return Err(SelectionEditError::DrcRejected { violations: after - before });
        }
        self.record_edit(design.clone());
        *design = candidate;
        Ok(())
    }

    /// Assign a declared net, or no net, to a footprint pad as one undoable edit.
    pub fn assign_pad_net(
        &mut self,
        design: &mut PcbDesign,
        footprint_id: Uuid,
        pad_index: usize,
        net_id: Option<Uuid>,
    ) -> Result<(), PadNetEditError> {
        let current = design
            .footprint_by_id(footprint_id)
            .and_then(|footprint| footprint.pad_positions.get(pad_index))
            .ok_or_else(|| {
                let error = if design.footprint_index(footprint_id).is_none() {
                    pcb::PadNetError::MissingFootprint(footprint_id)
                } else {
                    pcb::PadNetError::MissingPad { footprint: footprint_id, pad: pad_index }
                };
                PadNetEditError::Board(error)
            })?;
        if let Some(id) = net_id {
            if id.is_nil() || !design.nets.iter().any(|net| net.id == id) {
                return Err(PadNetEditError::Board(pcb::PadNetError::UnknownNet(id)));
            }
        }
        if current.net_id == net_id {
            return Ok(());
        }
        let before = design.clone();
        let mut candidate = design.clone();
        candidate
            .assign_pad_net(footprint_id, pad_index, net_id)
            .map_err(PadNetEditError::Board)?;
        let before_count = run_drc(design, &design.rules).violations.len();
        let after_count = run_drc(&candidate, &candidate.rules).violations.len();
        if after_count > before_count {
            return Err(PadNetEditError::DrcRejected { violations: after_count - before_count });
        }
        self.record_edit(before);
        *design = candidate;
        Ok(())
    }

    /// Start placing a footprint at the cursor. The board is not changed.
    pub fn begin_footprint_placement(
        &mut self,
        design: &PcbDesign,
        mut footprint: Footprint,
    ) -> Result<(), PlacementError> {
        footprint.reference_designator =
            allocated_reference(design, &footprint.name, &footprint.reference_designator)?;
        if footprint.id.is_nil()
            || design.footprints.iter().any(|existing| existing.id == footprint.id)
        {
            let mut salt = 0u32;
            loop {
                let source = format!(
                    "kaicad-footprint-placement|{}|{}|{}|{}|{}",
                    design.id,
                    footprint.reference_designator,
                    footprint.name,
                    design.footprints.len(),
                    salt
                );
                let id = Uuid::new_v5(&Uuid::NAMESPACE_OID, source.as_bytes());
                if !design.footprints.iter().any(|existing| existing.id == id) {
                    footprint.id = id;
                    break;
                }
                salt += 1;
            }
        }
        footprint.position = Point::default();
        self.pending_start = None;
        self.placement = Some(footprint);
        Ok(())
    }

    /// Move the pending footprint placement preview to `point`.
    pub fn move_placement(&mut self, point: Point) -> bool {
        if !point.x.is_finite() || !point.y.is_finite() {
            return false;
        }
        let Some(footprint) = self.placement.as_mut() else {
            return false;
        };
        footprint.position = point;
        true
    }

    /// Footprint waiting for a placement click, positioned at the preview point.
    pub fn placement_preview(&self) -> Option<&Footprint> {
        self.placement.as_ref()
    }

    /// Rotate the pending placement preview by 90-degree steps.
    pub fn rotate_placement(&mut self, quarter_turns: i32) -> bool {
        let Some(footprint) = self.placement.as_mut() else {
            return false;
        };
        if quarter_turns == 0 {
            return false;
        }
        footprint.rotate_by(f64::from(quarter_turns) * 90.0);
        true
    }

    /// Flip the pending placement preview to the other board side.
    pub fn flip_placement(&mut self) -> bool {
        let Some(footprint) = self.placement.as_mut() else {
            return false;
        };
        footprint.flip();
        true
    }

    /// Cancel the pending footprint placement without changing the board.
    pub fn cancel_placement(&mut self) {
        self.placement = None;
    }

    /// Commit the pending footprint placement as one undoable edit.
    pub fn commit_placement(&mut self, design: &mut PcbDesign) -> Result<Uuid, PlacementError> {
        let Some(pending) = self.placement.as_ref() else {
            return Err(PlacementError::NotPlacing);
        };
        let mut footprint = pending.clone();
        if !valid_footprint_geometry(&footprint) {
            return Err(PlacementError::InvalidFootprint);
        }
        if design
            .footprints
            .iter()
            .any(|existing| existing.reference_designator == footprint.reference_designator)
        {
            return Err(PlacementError::DuplicateReference(footprint.reference_designator.clone()));
        }
        if footprint.id.is_nil()
            || design.footprints.iter().any(|existing| existing.id == footprint.id)
        {
            let mut salt = 0u32;
            loop {
                let source = format!(
                    "kaicad-footprint-placement|{}|{}|{}|{}|{}|{}",
                    design.id,
                    footprint.reference_designator,
                    footprint.name,
                    footprint.position.x.to_bits(),
                    footprint.position.y.to_bits(),
                    salt
                );
                let id = Uuid::new_v5(&Uuid::NAMESPACE_OID, source.as_bytes());
                if !design.footprints.iter().any(|existing| existing.id == id) {
                    footprint.id = id;
                    break;
                }
                salt += 1;
            }
        }
        for pad in &footprint.pad_positions {
            if let Some(net_id) = pad.net_id {
                if net_id.is_nil() || !design.nets.iter().any(|net| net.id == net_id) {
                    return Err(PlacementError::UnknownNet(net_id));
                }
            }
        }
        if !design.outline.contains_point(&footprint.position) {
            return Err(PlacementError::OutsideBoard);
        }
        let before = run_drc(design, &design.rules).violations.len();
        let mut candidate = design.clone();
        let id = footprint.id;
        candidate.footprints.push(footprint);
        let after = run_drc(&candidate, &candidate.rules).violations.len();
        if after > before {
            return Err(PlacementError::DrcRejected { violations: after - before });
        }
        self.record_edit(design.clone());
        self.placement = None;
        *design = candidate;
        self.selections = vec![BoardSelection::Footprint(id)];
        Ok(id)
    }

    /// Place a footprint at `position` with preview, commit and DRC preflight.
    pub fn place_footprint(
        &mut self,
        design: &mut PcbDesign,
        footprint: Footprint,
        position: Point,
    ) -> Result<Uuid, PlacementError> {
        self.begin_footprint_placement(design, footprint)?;
        if !self.move_placement(position) {
            return Err(PlacementError::InvalidFootprint);
        }
        self.commit_placement(design)
    }

    pub(crate) fn record_edit(&mut self, before: PcbDesign) {
        push_bounded(&mut self.undo_stack, before);
        self.redo_stack.clear();
        self.pending_start = None;
        self.live_route = None;
        self.drag = None;
        self.draw_points.clear();
    }
}

fn selection_bounds(
    design: &PcbDesign,
    selections: &[BoardSelection],
) -> Result<Vec<Bounds>, SelectionEditError> {
    selections
        .iter()
        .map(|selection| match selection {
            BoardSelection::Footprint(id) => design
                .footprint_by_id(*id)
                .map(geometry::footprint_bounds)
                .ok_or(SelectionEditError::MissingObject),
            BoardSelection::Track(id) => design
                .tracks
                .iter()
                .find(|track| track.id == *id)
                .and_then(geometry::track_bounds)
                .ok_or(SelectionEditError::MissingObject),
            BoardSelection::Via(id) => design
                .vias
                .iter()
                .find(|via| via.id == *id)
                .and_then(geometry::via_bounds)
                .ok_or(SelectionEditError::MissingObject),
            BoardSelection::Graphic(id) => design
                .graphics
                .iter()
                .find(|graphic| graphic.id == *id)
                .and_then(geometry::board_graphic_bounds)
                .ok_or(SelectionEditError::MissingObject),
            BoardSelection::Zone(id) => design
                .zones
                .iter()
                .find(|zone| zone.id == *id)
                .and_then(geometry::zone_bounds)
                .ok_or(SelectionEditError::MissingObject),
        })
        .collect()
}

fn union_bounds(bounds: &[Bounds]) -> Bounds {
    bounds.iter().copied().reduce(bounds_union).unwrap_or([0.0, 0.0, 0.0, 0.0])
}

fn translate_selections(
    design: &mut PcbDesign,
    selections: &[BoardSelection],
    dx: f64,
    dy: f64,
) -> Result<(), SelectionEditError> {
    if !dx.is_finite() || !dy.is_finite() {
        return Err(SelectionEditError::InvalidDelta);
    }
    for selection in selections {
        translate_object(design, *selection, dx, dy)?;
    }
    Ok(())
}

fn translate_object(
    design: &mut PcbDesign,
    selection: BoardSelection,
    dx: f64,
    dy: f64,
) -> Result<(), SelectionEditError> {
    match selection {
        BoardSelection::Footprint(id) => {
            let index = design.footprint_index(id).ok_or(SelectionEditError::MissingObject)?;
            let position = design.footprints[index].position;
            let next = Point::new(position.x + dx, position.y + dy);
            if !next.x.is_finite() || !next.y.is_finite() {
                return Err(SelectionEditError::InvalidDelta);
            }
            design.footprints[index].position = next;
        }
        BoardSelection::Track(id) => {
            let track = design
                .tracks
                .iter_mut()
                .find(|track| track.id == id)
                .ok_or(SelectionEditError::MissingObject)?;
            let mut moved = Vec::with_capacity(track.path.len());
            for point in &track.path {
                let next = Point::new(point.x + dx, point.y + dy);
                if !next.x.is_finite() || !next.y.is_finite() {
                    return Err(SelectionEditError::InvalidDelta);
                }
                moved.push(next);
            }
            track.path = moved;
        }
        BoardSelection::Via(id) => {
            let via = design
                .vias
                .iter_mut()
                .find(|via| via.id == id)
                .ok_or(SelectionEditError::MissingObject)?;
            let next = Point::new(via.position.x + dx, via.position.y + dy);
            if !next.x.is_finite() || !next.y.is_finite() {
                return Err(SelectionEditError::InvalidDelta);
            }
            via.position = next;
        }
        BoardSelection::Graphic(id) => {
            let graphic = design
                .graphics
                .iter_mut()
                .find(|graphic| graphic.id == id)
                .ok_or(SelectionEditError::MissingObject)?;
            translate_graphic_kind(&mut graphic.kind, dx, dy)?;
        }
        BoardSelection::Zone(id) => {
            let zone = design
                .zones
                .iter_mut()
                .find(|zone| zone.id == id)
                .ok_or(SelectionEditError::MissingObject)?;
            translate_zone(zone, dx, dy)?;
        }
    }
    Ok(())
}

fn shifted(point: Point, dx: f64, dy: f64) -> Result<Point, SelectionEditError> {
    let next = Point::new(point.x + dx, point.y + dy);
    if !next.x.is_finite() || !next.y.is_finite() {
        return Err(SelectionEditError::InvalidDelta);
    }
    Ok(next)
}

fn translate_graphic_kind(
    kind: &mut BoardGraphicKind,
    dx: f64,
    dy: f64,
) -> Result<(), SelectionEditError> {
    match kind {
        BoardGraphicKind::Line { start, end } | BoardGraphicKind::Rectangle { start, end } => {
            *start = shifted(*start, dx, dy)?;
            *end = shifted(*end, dx, dy)?;
        }
        BoardGraphicKind::Circle { center, end } => {
            *center = shifted(*center, dx, dy)?;
            *end = shifted(*end, dx, dy)?;
        }
        BoardGraphicKind::Arc { start, mid, end } => {
            *start = shifted(*start, dx, dy)?;
            *mid = shifted(*mid, dx, dy)?;
            *end = shifted(*end, dx, dy)?;
        }
        BoardGraphicKind::Polygon { points } => {
            let mut moved = Vec::with_capacity(points.len());
            for point in points.iter() {
                moved.push(shifted(*point, dx, dy)?);
            }
            *points = moved;
        }
        BoardGraphicKind::Text { position, .. } => {
            *position = shifted(*position, dx, dy)?;
        }
    }
    Ok(())
}

fn translate_zone(zone: &mut BoardZone, dx: f64, dy: f64) -> Result<(), SelectionEditError> {
    let mut polygons = Vec::with_capacity(zone.polygons.len());
    for polygon in &zone.polygons {
        let mut moved = Vec::with_capacity(polygon.len());
        for point in polygon {
            moved.push(shifted(*point, dx, dy)?);
        }
        polygons.push(moved);
    }
    for fill in &mut zone.fills {
        for point in &mut fill.points {
            *point = shifted(*point, dx, dy)?;
        }
    }
    zone.polygons = polygons;
    Ok(())
}

fn default_graphic_layer(design: &PcbDesign) -> u16 {
    design
        .layers
        .iter()
        .find(|layer| layer.name == "F.SilkS")
        .or_else(|| design.layers.iter().find(|layer| !layer.is_copper()))
        .or_else(|| design.layers.first())
        .map(|layer| layer.id)
        .unwrap_or(0)
}

fn snapshot_selection(design: &PcbDesign, selections: &[BoardSelection]) -> BoardClipboard {
    let mut clipboard = BoardClipboard::default();
    for selection in selections {
        match selection {
            BoardSelection::Footprint(id) => {
                if let Some(footprint) = design.footprint_by_id(*id) {
                    clipboard.footprints.push(footprint.clone());
                }
            }
            BoardSelection::Track(id) => {
                if let Some(track) = design.tracks.iter().find(|track| track.id == *id) {
                    clipboard.tracks.push(track.clone());
                }
            }
            BoardSelection::Via(id) => {
                if let Some(via) = design.vias.iter().find(|via| via.id == *id) {
                    clipboard.vias.push(via.clone());
                }
            }
            BoardSelection::Graphic(id) => {
                if let Some(graphic) = design.graphics.iter().find(|graphic| graphic.id == *id) {
                    clipboard.graphics.push(graphic.clone());
                }
            }
            BoardSelection::Zone(id) => {
                if let Some(zone) = design.zones.iter().find(|zone| zone.id == *id) {
                    clipboard.zones.push(zone.clone());
                }
            }
        }
    }
    clipboard
}

fn all_ids(design: &PcbDesign) -> HashSet<Uuid> {
    let mut ids = HashSet::new();
    ids.extend(design.footprints.iter().map(|footprint| footprint.id));
    ids.extend(design.tracks.iter().map(|track| track.id));
    ids.extend(design.vias.iter().map(|via| via.id));
    ids.extend(design.graphics.iter().map(|graphic| graphic.id));
    ids.extend(design.zones.iter().map(|zone| zone.id));
    ids
}

fn fresh_id(design_id: &Uuid, source: Uuid, kind: &str, ids: &mut HashSet<Uuid>) -> Uuid {
    let mut salt = 0u32;
    loop {
        let candidate = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("board-paste|{design_id}|{kind}|{source}|{salt}").as_bytes(),
        );
        if ids.insert(candidate) {
            return candidate;
        }
        salt = salt.saturating_add(1);
    }
}

fn reference_prefix_of(reference: &str) -> String {
    let prefix: String =
        reference.chars().take_while(|character| character.is_ascii_alphabetic()).collect();
    if prefix.is_empty() { "REF".to_string() } else { prefix }
}

fn selection_exists(design: &PcbDesign, selection: BoardSelection) -> bool {
    match selection {
        BoardSelection::Footprint(id) => design.footprint_index(id).is_some(),
        BoardSelection::Track(id) => design.tracks.iter().any(|track| track.id == id),
        BoardSelection::Via(id) => design.vias.iter().any(|via| via.id == id),
        BoardSelection::Graphic(id) => design.graphics.iter().any(|graphic| graphic.id == id),
        BoardSelection::Zone(id) => design.zones.iter().any(|zone| zone.id == id),
    }
}

/// Axis-aligned bounds of a placed footprint in board millimetres.
///
/// The bounds cover the footprint outline and every pad, rotated with the
/// footprint by the shared placed-pad transform.
pub fn footprint_board_bounds(footprint: &Footprint) -> [f64; 4] {
    geometry::footprint_bounds(footprint)
}

fn push_bounded(stack: &mut Vec<PcbDesign>, design: PcbDesign) {
    if stack.len() == MAX_EDIT_HISTORY {
        stack.remove(0);
    }
    stack.push(design);
}

fn snap_point(point: Point, grid: f64) -> Point {
    Point::new((point.x / grid).round() * grid, (point.y / grid).round() * grid)
}

fn nearest_pad(design: &PcbDesign, point: Point) -> Option<PadHit> {
    let mut best: Option<(f64, PadHit)> = None;
    for pad in design.placed_pads() {
        let distance = pad.center.distance_to(&point);
        if !distance.is_finite() || distance > PAD_SNAP_RADIUS {
            continue;
        }
        if best.as_ref().is_none_or(|(best_distance, _)| distance < *best_distance) {
            best = Some((distance, PadHit { center: pad.center, net_id: pad.net_id }));
        }
    }
    best.map(|(_, pad)| pad)
}

fn valid_footprint_geometry(footprint: &Footprint) -> bool {
    if !footprint.position.x.is_finite()
        || !footprint.position.y.is_finite()
        || !footprint.rotation.is_finite()
    {
        return false;
    }
    footprint.pad_positions.iter().all(|pad| {
        pad.x.is_finite()
            && pad.y.is_finite()
            && pad.rotation.is_finite()
            && pad.width.is_finite()
            && pad.width > 0.0
            && pad.height.is_finite()
            && pad.height > 0.0
    })
}

fn reference_placeholder(reference: &str) -> bool {
    let trimmed = reference.trim();
    let upper = trimmed.to_ascii_uppercase();
    if trimmed.is_empty() || trimmed.contains('?') || upper == "REF" {
        return true;
    }
    if upper.starts_with("REF") && upper[3..].chars().all(|character| character == '*') {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("FP") {
        if !rest.is_empty() && rest.chars().all(|character| character.is_ascii_digit()) {
            return true;
        }
    }
    false
}

fn reference_prefix(footprint_name: &str, desired: &str) -> String {
    let name = footprint_name.rsplit(':').next().unwrap_or(footprint_name);
    let prefix: String =
        name.chars().take_while(|character| character.is_ascii_alphabetic()).collect();
    if !prefix.is_empty() {
        return prefix;
    }
    let desired_prefix: String =
        desired.chars().take_while(|character| character.is_ascii_alphabetic()).collect();
    if desired_prefix.is_empty() || desired_prefix.eq_ignore_ascii_case("REF") {
        "REF".to_string()
    } else {
        desired_prefix
    }
}

fn next_free_reference(design: &PcbDesign, prefix: &str) -> String {
    let mut max = 0u32;
    for footprint in &design.footprints {
        if let Some(rest) = footprint.reference_designator.strip_prefix(prefix) {
            if !rest.is_empty() && rest.chars().all(|character| character.is_ascii_digit()) {
                if let Ok(number) = rest.parse::<u32>() {
                    max = max.max(number);
                }
            }
        }
    }
    let mut number = max.saturating_add(1).max(1);
    loop {
        let candidate = format!("{prefix}{number}");
        if !design.footprints.iter().any(|footprint| footprint.reference_designator == candidate) {
            return candidate;
        }
        number = number.saturating_add(1);
    }
}

fn allocated_reference(
    design: &PcbDesign,
    footprint_name: &str,
    desired: &str,
) -> Result<String, PlacementError> {
    if !reference_placeholder(desired) {
        if design.footprints.iter().any(|footprint| footprint.reference_designator == desired) {
            return Err(PlacementError::DuplicateReference(desired.to_string()));
        }
        return Ok(desired.to_string());
    }
    let prefix = reference_prefix(footprint_name, desired);
    Ok(next_free_reference(design, &prefix))
}

#[cfg(test)]
mod tests {
    use super::{
        BoardAlign, BoardDistribute, BoardDrawTool, BoardSelection, BoardSelectionFilter,
        MOVE_GRID, PadNetEditError, PlacementError, RouteClick, RouteCornerStyle, RouteEditError,
        SelectionEditError, TrackEditor, footprint_board_bounds,
    };
    use core::{LayerKind, PcbLayer, PcbOutline, Point, Stackup};
    use pcb::constraints::{CustomRule, DifferentialPair, NetClass};
    use pcb::edit::{
        FootprintUpdate, GraphicUpdate, PadUpdate, TrackUpdate, ViaUpdate, ZoneUpdate,
    };
    use pcb::footprint::{Footprint, PadPosition, PadType};
    use pcb::{DrcRules, PcbDesign, run_drc};
    use uuid::Uuid;

    fn snapshot(design: &PcbDesign) -> String {
        serde_json::to_string(design).expect("serialize")
    }

    fn design() -> PcbDesign {
        PcbDesign {
            outline: PcbOutline::rectangle(20.0, 20.0),
            layers: vec![
                PcbLayer::new(0, "F.Cu", LayerKind::Copper),
                PcbLayer::new(1, "B.Cu", LayerKind::Copper),
            ],
            stackup: Stackup { layers: vec![0, 1] },
            rules: DrcRules::default(),
            ..PcbDesign::default()
        }
    }

    fn with_nets() -> (PcbDesign, Uuid) {
        let mut design = design();
        let net = Uuid::from_u128(1);
        design.footprints.push(Footprint {
            name: "R_0603".into(),
            reference_designator: "R1".into(),
            position: Point::new(2.0, 2.0),
            pad_positions: vec![PadPosition {
                number: "1".to_string(),
                x: 0.0,
                y: 0.0,
                pad_type: PadType::SurfaceMount,
                width: 1.4,
                height: 0.8,
                rotation: 0.0,
                net_id: Some(net),
                ..PadPosition::default()
            }],
            ..Footprint::default()
        });
        design.ensure_footprint_ids();
        (design, net)
    }

    #[test]
    fn a_route_commits_copper_and_can_be_undone_and_redone() {
        let (mut design, net) = with_nets();
        let mut editor = TrackEditor::new(&design);
        assert_eq!(editor.net_id(), net);

        let clicked = editor.begin_route(&design, Point::new(2.0, 2.0)).expect("start");
        assert_eq!(clicked, RouteClick::Started);
        assert!(editor.pending_start().is_some());

        let route = editor.route_to(&mut design, Point::new(12.0, 2.0)).expect("route");
        assert!(matches!(route, RouteClick::Routed { tracks, .. } if tracks > 0));
        assert!(!design.tracks.is_empty());
        assert!(editor.can_undo());
        assert!(editor.pending_start().is_none());

        assert!(editor.undo(&mut design));
        assert!(design.tracks.is_empty());
        assert!(editor.can_redo());

        assert!(editor.redo(&mut design));
        assert!(!design.tracks.is_empty());
    }

    #[test]
    fn failed_clicks_leave_the_board_unchanged() {
        let (mut design, _) = with_nets();
        let before = serde_json::to_string(&design).expect("serialize");
        let mut editor = TrackEditor::new(&design);

        let error = editor.route_to(&mut design, Point::new(12.0, 2.0)).expect_err("no start");
        assert!(matches!(error, RouteEditError::NotStarted));

        let error = editor.begin_route(&design, Point::new(25.0, 2.0)).expect_err("outside");
        assert!(matches!(error, RouteEditError::OutsideBoard));

        assert_eq!(before, serde_json::to_string(&design).expect("serialize"));
        assert!(editor.pending_start().is_none());
    }

    #[test]
    fn a_pad_net_is_inferred_and_a_different_pad_net_is_rejected() {
        let mut design = design();
        let first_net = Uuid::from_u128(1);
        let second_net = Uuid::from_u128(2);
        design.footprints.push(Footprint {
            name: "R_0603".into(),
            reference_designator: "R1".into(),
            position: Point::new(2.0, 2.0),
            pad_positions: vec![
                PadPosition {
                    number: "1".to_string(),
                    x: 0.0,
                    y: 0.0,
                    pad_type: PadType::SurfaceMount,
                    width: 1.4,
                    height: 0.8,
                    rotation: 0.0,
                    net_id: Some(first_net),
                    ..PadPosition::default()
                },
                PadPosition {
                    number: "2".to_string(),
                    x: 8.0,
                    y: 0.0,
                    pad_type: PadType::SurfaceMount,
                    width: 1.4,
                    height: 0.8,
                    rotation: 0.0,
                    net_id: Some(second_net),
                    ..PadPosition::default()
                },
            ],
            ..Footprint::default()
        });
        design.tracks.push(pcb::Track {
            net_id: first_net,
            path: vec![Point::new(2.0, 2.0), Point::new(4.0, 2.0)],
            ..pcb::Track::default()
        });
        let mut editor = TrackEditor::new(&design);

        editor.begin_route(&design, Point::new(2.0, 2.0)).expect("start");
        assert_eq!(editor.net_id(), first_net);

        let error = editor.route_to(&mut design, Point::new(10.0, 2.0)).expect_err("net mismatch");
        assert!(matches!(error, RouteEditError::PadNetMismatch));
    }

    #[test]
    fn a_route_that_would_add_drc_errors_is_rejected() {
        let (mut design, _) = with_nets();
        let before = serde_json::to_string(&design).expect("serialize");
        let mut editor = TrackEditor::new(&design);
        assert!(editor.set_width(0.01));
        editor.begin_route(&design, Point::new(2.0, 2.0)).expect("start");

        let error = editor.route_to(&mut design, Point::new(12.0, 2.0)).expect_err("DRC rejects");
        assert!(matches!(error, RouteEditError::DrcRejected { .. }), "unexpected: {error:?}");
        assert_eq!(before, serde_json::to_string(&design).expect("serialize"));
        assert!(editor.pending_start().is_some());
        assert!(!editor.can_undo());
    }

    fn with_track_and_via() -> (PcbDesign, Uuid, Uuid) {
        let mut design = design();
        let net = Uuid::from_u128(7);
        design.tracks.push(pcb::Track {
            id: Uuid::from_u128(11),
            net_id: net,
            layer: 0,
            width: 0.3,
            path: vec![Point::new(4.0, 15.0), Point::new(14.0, 15.0)],
        });
        design.vias.push(pcb::Via {
            id: Uuid::from_u128(12),
            position: Point::new(15.0, 10.0),
            net_id: Some(net),
            ..pcb::Via::default()
        });
        (design, Uuid::from_u128(11), Uuid::from_u128(12))
    }

    #[test]
    fn clicks_select_vias_footprints_tracks_and_empty_space() {
        let (mut design, net) = with_nets();
        let track = Uuid::from_u128(11);
        let via = Uuid::from_u128(12);
        design.tracks.push(pcb::Track {
            id: track,
            net_id: net,
            layer: 0,
            width: 0.3,
            path: vec![Point::new(4.0, 15.0), Point::new(14.0, 15.0)],
        });
        design.vias.push(pcb::Via {
            id: via,
            position: Point::new(15.0, 10.0),
            ..pcb::Via::default()
        });
        let mut editor = TrackEditor::new(&design);

        assert_eq!(
            editor.select_at(&design, Point::new(2.0, 2.0), 0.2),
            Some(BoardSelection::Footprint(design.footprints[0].id))
        );
        assert_eq!(
            editor.select_at(&design, Point::new(15.0, 10.0), 0.2),
            Some(BoardSelection::Via(via))
        );
        assert_eq!(
            editor.select_at(&design, Point::new(9.0, 15.0), 0.2),
            Some(BoardSelection::Track(track))
        );
        assert_eq!(editor.select_at(&design, Point::new(50.0, 50.0), 0.2), None);
        assert_eq!(editor.selection(), None);
    }

    #[test]
    fn moving_a_footprint_is_one_undoable_edit() {
        let (mut design, _) = with_nets();
        let id = design.footprints[0].id;
        let mut editor = TrackEditor::new(&design);
        editor.select_footprint(id);

        editor.move_selected(&mut design, MOVE_GRID, -MOVE_GRID).expect("move");
        assert_eq!(design.footprints[0].position, Point::new(2.5, 1.5));
        assert_eq!(editor.selection(), Some(BoardSelection::Footprint(id)));

        assert!(editor.undo(&mut design));
        assert_eq!(design.footprints[0].position, Point::new(2.0, 2.0));
        assert!(editor.redo(&mut design));
        assert_eq!(design.footprints[0].position, Point::new(2.5, 1.5));
    }

    #[test]
    fn rotating_and_flipping_a_footprint_are_undoable() {
        let (mut design, _) = with_nets();
        let id = design.footprints[0].id;
        let mut editor = TrackEditor::new(&design);
        editor.select_footprint(id);

        assert_eq!(editor.rotate_selected(&mut design, 1).expect("rotate"), 90.0);
        assert_eq!(design.footprints[0].rotation, 90.0);
        assert_eq!(design.footprints[0].pad_positions[0].rotation, 90.0);
        assert_eq!(editor.rotate_selected(&mut design, 3).expect("rotate back"), 0.0);
        assert_eq!(design.footprints[0].pad_positions[0].rotation, 0.0);

        assert_eq!(editor.flip_selected(&mut design).expect("flip"), "B.Cu");
        assert_eq!(design.footprints[0].layer, "B.Cu");
        assert_eq!(editor.flip_selected(&mut design).expect("flip back"), "F.Cu");

        assert!(editor.undo(&mut design));
        assert_eq!(design.footprints[0].layer, "B.Cu");
        assert!(editor.undo(&mut design));
        assert_eq!(design.footprints[0].layer, "F.Cu");
    }

    #[test]
    fn deleting_a_footprint_clears_the_selection_and_can_be_undone() {
        let (mut design, _) = with_nets();
        let id = design.footprints[0].id;
        let mut editor = TrackEditor::new(&design);
        editor.select_footprint(id);

        let removed = editor.delete_selected(&mut design).expect("delete");
        assert_eq!(removed, BoardSelection::Footprint(id));
        assert!(design.footprints.is_empty());
        assert_eq!(editor.selection(), None);

        assert!(editor.undo(&mut design));
        assert_eq!(design.footprints.len(), 1);
    }

    #[test]
    fn tracks_and_vias_move_and_delete_as_whole_objects() {
        let (mut design, track, via) = with_track_and_via();
        let mut editor = TrackEditor::new(&design);

        assert_eq!(
            editor.select_at(&design, Point::new(9.0, 15.0), 0.1),
            Some(BoardSelection::Track(track))
        );
        editor.move_selected(&mut design, 1.0, 2.0).expect("move track");
        assert_eq!(design.tracks[0].path[0], Point::new(5.0, 17.0));
        assert_eq!(design.tracks[0].path[1], Point::new(15.0, 17.0));
        editor.delete_selected(&mut design).expect("delete track");
        assert!(design.tracks.is_empty());

        assert_eq!(
            editor.select_at(&design, Point::new(15.0, 10.0), 0.1),
            Some(BoardSelection::Via(via))
        );
        editor.move_selected(&mut design, -2.0, 1.0).expect("move via");
        assert_eq!(design.vias[0].position, Point::new(13.0, 11.0));
        editor.delete_selected(&mut design).expect("delete via");
        assert!(design.vias.is_empty());

        assert!(editor.undo(&mut design));
        assert_eq!(design.vias.len(), 1);
        assert!(editor.undo(&mut design));
        assert_eq!(design.vias[0].position, Point::new(15.0, 10.0));
    }

    #[test]
    fn selection_edits_reject_missing_selection_and_non_rotatable_objects() {
        let (mut design, track, _) = with_track_and_via();
        let before = serde_json::to_string(&design).expect("serialize");
        let mut editor = TrackEditor::new(&design);

        assert_eq!(
            editor.move_selected(&mut design, 1.0, 0.0),
            Err(SelectionEditError::NoSelection)
        );
        assert_eq!(editor.delete_selected(&mut design), Err(SelectionEditError::NoSelection));

        editor.select_at(&design, Point::new(9.0, 15.0), 0.1);
        assert_eq!(editor.selection(), Some(BoardSelection::Track(track)));
        assert_eq!(editor.rotate_selected(&mut design, 1), Err(SelectionEditError::NotRotatable));
        assert_eq!(editor.flip_selected(&mut design), Err(SelectionEditError::NotFlippable));
        assert_eq!(before, serde_json::to_string(&design).expect("serialize"));
    }

    #[test]
    fn footprint_bounds_follow_rotation() {
        let (design, _) = with_nets();
        let flat = footprint_board_bounds(&design.footprints[0]);

        let mut rotated = design.footprints[0].clone();
        rotated.rotation = 90.0;
        let turned = footprint_board_bounds(&rotated);

        assert!(flat[0] <= 2.0 && flat[1] <= 2.0 && flat[2] >= 3.0 && flat[3] >= 3.0);
        assert_ne!(flat, turned);
    }

    #[test]
    fn a_new_route_after_undo_clears_redo() {
        let (mut design, _) = with_nets();
        let mut editor = TrackEditor::new(&design);
        editor.begin_route(&design, Point::new(2.0, 2.0)).expect("start");
        editor.route_to(&mut design, Point::new(12.0, 2.0)).expect("first route");
        editor.undo(&mut design);
        assert!(editor.can_redo());

        editor.begin_route(&design, Point::new(2.0, 2.0)).expect("start");
        editor.route_to(&mut design, Point::new(2.0, 12.0)).expect("second route");
        assert!(!editor.can_redo());
    }

    fn placement_footprint(reference: &str) -> Footprint {
        Footprint {
            name: "R_0603".into(),
            reference_designator: reference.into(),
            pad_positions: vec![
                PadPosition {
                    number: "1".to_string(),
                    x: -0.8,
                    y: 0.0,
                    pad_type: PadType::SurfaceMount,
                    width: 1.4,
                    height: 0.8,
                    ..PadPosition::default()
                },
                PadPosition {
                    number: "2".to_string(),
                    x: 0.8,
                    y: 0.0,
                    pad_type: PadType::SurfaceMount,
                    width: 1.4,
                    height: 0.8,
                    ..PadPosition::default()
                },
            ],
            ..Footprint::default()
        }
    }

    #[test]
    fn placed_pad_transform_matches_kicad_rotation_and_bottom_side() {
        let mut footprint = Footprint {
            name: "T".into(),
            reference_designator: "U1".into(),
            position: Point::new(25.0, 15.0),
            rotation: 90.0,
            layer: "F.Cu".into(),
            pad_positions: vec![PadPosition {
                number: "1".to_string(),
                x: 1.0,
                y: 2.0,
                pad_type: PadType::SurfaceMount,
                width: 2.0,
                height: 1.0,
                rotation: 0.0,
                ..PadPosition::default()
            }],
            ..Footprint::default()
        };
        let top = footprint.placed_pad(0).expect("placed pad");
        assert!((top.center.x - 27.0).abs() < 1e-9);
        assert!((top.center.y - 14.0).abs() < 1e-9);
        assert_eq!(top.rotation, 0.0);

        footprint.layer = "B.Cu".into();
        let bottom = footprint.placed_pad(0).expect("bottom placed pad");
        assert!((bottom.center.x - 27.0).abs() < 1e-9);
        assert!((bottom.center.y - 14.0).abs() < 1e-9);

        footprint.layer = "F.Cu".into();
        footprint.position = Point::new(10.0, 10.0);
        footprint.rotation = 0.0;
        footprint.flip();
        assert_eq!(footprint.layer, "B.Cu");
        assert_eq!(footprint.rotation, 180.0);
        assert_eq!(footprint.pad_positions[0].y, -2.0);
        assert_eq!(footprint.pad_positions[0].rotation, 180.0);
        let flipped = footprint.placed_pad(0).expect("flipped pad");
        assert!((flipped.center.x - 9.0).abs() < 1e-9);
        assert!((flipped.center.y - 12.0).abs() < 1e-9);
        assert_eq!(flipped.rotation, 180.0);
    }

    #[test]
    fn placing_a_footprint_has_preview_cancel_drc_preflight_and_undo() {
        let (mut design, _) = with_nets();
        let mut editor = TrackEditor::new(&design);
        let mod_footprint = kicad_parser::parse_footprint(
            r#"(footprint "R_0603" (version 20240108) (generator pcbnew)
                (layer "F.Cu")
                (property "Reference" "REF**" (at 0 0 0) (layer "F.SilkS"))
                (pad "1" smd roundrect (at -0.8 0 0) (size 1.4 0.8) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.2))
                (pad "2" smd roundrect (at 0.8 0 0) (size 1.4 0.8) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.2))
            )"#,
        )
        .expect("footprint parses")
        .footprint;

        editor.begin_footprint_placement(&design, mod_footprint.clone()).expect("begin");
        assert_eq!(editor.placement_preview().expect("preview").reference_designator, "R2");
        assert!(editor.move_placement(Point::new(12.0, 12.0)));
        assert_eq!(editor.placement_preview().expect("preview").position, Point::new(12.0, 12.0));
        assert_eq!(design.footprints.len(), 1);
        editor.cancel_placement();
        assert!(editor.placement_preview().is_none());
        assert_eq!(design.footprints.len(), 1);

        editor.begin_footprint_placement(&design, mod_footprint.clone()).expect("begin again");
        assert!(editor.move_placement(Point::new(12.0, 12.0)));
        let before = serde_json::to_string(&design).expect("serialize");
        let id = editor.commit_placement(&mut design).expect("commit");
        assert_eq!(design.footprints.len(), 2);
        let placed = design.footprint_by_id(id).expect("placed footprint");
        assert_eq!(placed.reference_designator, "R2");
        assert!(!placed.id.is_nil());
        assert_eq!(editor.selection(), Some(BoardSelection::Footprint(id)));
        assert!(editor.undo(&mut design));
        assert_eq!(serde_json::to_string(&design).expect("serialize"), before);
        assert!(editor.redo(&mut design));
        assert_eq!(design.footprints.len(), 2);

        let mut duplicate = placement_footprint("R1");
        duplicate.id = Uuid::from_u128(999);
        let error = editor.begin_footprint_placement(&design, duplicate).expect_err("duplicate");
        assert_eq!(error, PlacementError::DuplicateReference("R1".to_string()));

        editor.begin_footprint_placement(&design, mod_footprint.clone()).expect("third");
        assert!(editor.move_placement(Point::new(50.0, 50.0)));
        let error = editor.commit_placement(&mut design).expect_err("outside");
        assert_eq!(error, PlacementError::OutsideBoard);
        assert_eq!(design.footprints.len(), 2);

        editor.begin_footprint_placement(&design, mod_footprint.clone()).expect("overlap");
        assert!(editor.move_placement(Point::new(2.0, 2.0)));
        let error = editor.commit_placement(&mut design).expect_err("DRC rejects overlap");
        assert!(matches!(error, PlacementError::DrcRejected { .. }), "unexpected: {error:?}");
        assert_eq!(design.footprints.len(), 2);

        let mut bad = placement_footprint("REF**");
        bad.pad_positions[0].net_id = Some(Uuid::from_u128(404));
        editor.begin_footprint_placement(&design, bad).expect("bad net");
        assert!(editor.move_placement(Point::new(12.0, 4.0)));
        let error = editor.commit_placement(&mut design).expect_err("unknown net");
        assert_eq!(error, PlacementError::UnknownNet(Uuid::from_u128(404)));

        let mut invalid = placement_footprint("REF**");
        invalid.pad_positions[0].width = 0.0;
        editor.begin_footprint_placement(&design, invalid).expect("invalid geometry");
        assert!(editor.move_placement(Point::new(12.0, 4.0)));
        assert_eq!(editor.commit_placement(&mut design), Err(PlacementError::InvalidFootprint));
    }

    #[test]
    fn pad_net_assignment_is_validated_undoable_and_drc_preflighted() {
        let (mut design, _) = with_nets();
        let footprint_id = design.footprints[0].id;
        let gnd = design.create_net("GND").expect("GND net");
        let vcc = design.create_net("VCC").expect("VCC net");
        let mut editor = TrackEditor::new(&design);

        assert!(matches!(design.create_net("   "), Err(pcb::NetError::EmptyName)));
        assert!(matches!(
            design.create_net("GND"),
            Err(pcb::NetError::DuplicateName(name)) if name == "GND"
        ));

        let unknown =
            editor.assign_pad_net(&mut design, footprint_id, 0, Some(Uuid::from_u128(404)));
        assert_eq!(
            unknown,
            Err(PadNetEditError::Board(pcb::PadNetError::UnknownNet(Uuid::from_u128(404))))
        );
        assert_eq!(
            editor.assign_pad_net(&mut design, Uuid::from_u128(404), 0, Some(gnd)),
            Err(PadNetEditError::Board(pcb::PadNetError::MissingFootprint(Uuid::from_u128(404))))
        );
        assert_eq!(
            editor.assign_pad_net(&mut design, footprint_id, 9, Some(gnd)),
            Err(PadNetEditError::Board(pcb::PadNetError::MissingPad {
                footprint: footprint_id,
                pad: 9,
            }))
        );

        editor.assign_pad_net(&mut design, footprint_id, 0, Some(gnd)).expect("assign GND");
        assert_eq!(design.footprints[0].pad_positions[0].net_id, Some(gnd));
        assert!(editor.undo(&mut design));
        assert_eq!(design.footprints[0].pad_positions[0].net_id, Some(Uuid::from_u128(1)));
        assert!(editor.redo(&mut design));
        assert_eq!(design.footprints[0].pad_positions[0].net_id, Some(gnd));

        editor.assign_pad_net(&mut design, footprint_id, 0, None).expect("unassign");
        assert_eq!(design.footprints[0].pad_positions[0].net_id, None);
        let history_before = editor.undo_len();
        editor.assign_pad_net(&mut design, footprint_id, 0, None).expect("no-op");
        assert_eq!(editor.undo_len(), history_before);

        let _ = vcc;

        // A nearby GND track makes assigning VCC to the GND pad a new DRC error.
        let (mut preflight, _) = with_nets();
        let preflight_id = preflight.footprints[0].id;
        let gnd = preflight.create_net("GND").expect("GND net");
        let vcc = preflight.create_net("VCC").expect("VCC net");
        let mut editor = TrackEditor::new(&preflight);
        editor.assign_pad_net(&mut preflight, preflight_id, 0, Some(gnd)).expect("assign GND");
        preflight.tracks.push(pcb::Track {
            id: Uuid::from_u128(77),
            net_id: gnd,
            layer: 0,
            width: 0.25,
            path: vec![Point::new(2.85, 2.0), Point::new(4.0, 2.0)],
        });
        assert!(run_drc(&preflight, &preflight.rules).is_valid());
        let error = editor
            .assign_pad_net(&mut preflight, preflight_id, 0, Some(vcc))
            .expect_err("clearance preflight");
        assert!(matches!(error, PadNetEditError::DrcRejected { .. }), "unexpected: {error:?}");
        assert_eq!(preflight.footprints[0].pad_positions[0].net_id, Some(gnd));
    }

    #[test]
    fn missing_footprint_ids_are_assigned_deterministically_and_uniquely() {
        let mut first = design();
        for reference in ["R1", "R1"] {
            first.footprints.push(Footprint {
                name: "R_0603".into(),
                reference_designator: reference.into(),
                pad_positions: vec![PadPosition::default()],
                ..Footprint::default()
            });
        }
        first.ensure_footprint_ids();
        let ids: Vec<Uuid> = first.footprints.iter().map(|footprint| footprint.id).collect();
        assert!(ids.iter().all(|id| !id.is_nil()));
        assert_ne!(ids[0], ids[1]);
        assert_eq!(
            first.footprint_by_id(ids[0]).map(|f| f.reference_designator.as_str()),
            Some("R1")
        );
        assert_eq!(first.footprint_index(ids[1]), Some(1));

        let mut second = first.clone();
        for footprint in &mut second.footprints {
            footprint.id = Uuid::nil();
        }
        second.ensure_footprint_ids();
        let second_ids: Vec<Uuid> =
            second.footprints.iter().map(|footprint| footprint.id).collect();
        assert_eq!(ids, second_ids);
    }

    #[test]
    fn numeric_property_edits_are_validated_atomic_and_undoable() {
        let (mut design, _) = with_nets();
        let footprint_id = design.footprints[0].id;
        let declared = design.create_net("SIG").expect("net");
        design.tracks.push(pcb::Track {
            id: Uuid::from_u128(70),
            net_id: declared,
            layer: 0,
            width: 0.25,
            path: vec![Point::new(4.0, 10.0), Point::new(12.0, 10.0)],
        });
        design.vias.push(pcb::Via {
            id: Uuid::from_u128(71),
            net_id: Some(declared),
            position: Point::new(15.0, 15.0),
            layer_start: 0,
            layer_end: 1,
            diameter: 0.6,
            drill: 0.3,
        });
        let mut editor = TrackEditor::new(&design);
        let before = design.clone();

        editor
            .update_footprint_properties(
                &mut design,
                footprint_id,
                FootprintUpdate {
                    reference: Some("R2".into()),
                    value: Some("22k".into()),
                    position: Some(Point::new(3.0, 3.0)),
                    rotation: Some(90.0),
                },
            )
            .expect("footprint update");
        let footprint = design.footprint_by_id(footprint_id).expect("footprint");
        assert_eq!(footprint.reference_designator, "R2");
        assert_eq!(footprint.value, "22k");
        assert_eq!(footprint.position, Point::new(3.0, 3.0));
        assert_eq!(footprint.rotation, 90.0);
        assert!(editor.undo(&mut design));
        assert_eq!(design.footprints[0].reference_designator, "R1");
        assert_eq!(design.footprints[0].value, "");
        assert_eq!(design.footprints[0].position, Point::new(2.0, 2.0));
        assert!(editor.redo(&mut design));
        assert_eq!(design.footprints[0].reference_designator, "R2");

        design.footprints.push(Footprint {
            id: Uuid::from_u128(880),
            name: "R_0603".into(),
            reference_designator: "R9".into(),
            position: Point::new(10.0, 10.0),
            ..Footprint::default()
        });
        let history = editor.undo_len();
        let error = editor
            .update_footprint_properties(
                &mut design,
                footprint_id,
                FootprintUpdate { reference: Some("R9".into()), ..Default::default() },
            )
            .expect_err("duplicate reference");
        assert!(matches!(
            error,
            SelectionEditError::BoardEdit(pcb::BoardEditError::DuplicateReference(ref name)) if name == "R9"
        ));
        assert_eq!(editor.undo_len(), history);
        assert_eq!(design.footprints[0].reference_designator, "R2");

        editor
            .update_pad_properties(
                &mut design,
                footprint_id,
                0,
                PadUpdate {
                    x: Some(0.5),
                    width: Some(1.0),
                    height: Some(0.6),
                    rotation: Some(45.0),
                    ..Default::default()
                },
            )
            .expect("pad update");
        let pad = &design.footprint_by_id(footprint_id).expect("footprint").pad_positions[0];
        assert_eq!(pad.x, 0.5);
        assert_eq!(pad.width, 1.0);
        assert_eq!(pad.height, 0.6);
        assert_eq!(pad.rotation, 45.0);
        let before_failed_pad = design.clone();
        assert!(matches!(
            editor.update_pad_properties(
                &mut design,
                footprint_id,
                0,
                PadUpdate { width: Some(0.0), ..Default::default() }
            ),
            Err(SelectionEditError::BoardEdit(pcb::BoardEditError::InvalidNumber("pad width")))
        ));
        assert_eq!(snapshot(&design), snapshot(&before_failed_pad));

        editor
            .update_track_properties(
                &mut design,
                Uuid::from_u128(70),
                TrackUpdate { width: Some(0.5), layer: Some(1), ..Default::default() },
            )
            .expect("track update");
        let track =
            design.tracks.iter().find(|track| track.id == Uuid::from_u128(70)).expect("track");
        assert_eq!(track.width, 0.5);
        assert_eq!(track.layer, 1);
        assert!(editor.undo(&mut design));
        let track =
            design.tracks.iter().find(|track| track.id == Uuid::from_u128(70)).expect("track");
        assert_eq!(track.width, 0.25);
        assert_eq!(track.layer, 0);

        editor
            .update_via_properties(
                &mut design,
                Uuid::from_u128(71),
                ViaUpdate {
                    position: Some(Point::new(16.0, 16.0)),
                    diameter: Some(0.8),
                    drill: Some(0.4),
                    ..Default::default()
                },
            )
            .expect("via update");
        let via = design.vias.iter().find(|via| via.id == Uuid::from_u128(71)).expect("via");
        assert_eq!(via.position, Point::new(16.0, 16.0));
        assert_eq!(via.diameter, 0.8);
        assert_eq!(via.drill, 0.4);
        let before_failed_via = design.clone();
        assert!(matches!(
            editor.update_via_properties(
                &mut design,
                Uuid::from_u128(71),
                ViaUpdate { drill: Some(0.6), diameter: Some(0.6), ..Default::default() }
            ),
            Err(SelectionEditError::BoardEdit(pcb::BoardEditError::InvalidNumber("via drill")))
        ));
        assert_eq!(snapshot(&design), snapshot(&before_failed_via));
        assert_ne!(snapshot(&design), snapshot(&before));
    }

    #[test]
    fn multi_selection_filters_rectangles_and_clipboard_edits() {
        let mut design = design();
        let net = design.create_net("SIG").expect("net");
        let first_id = Uuid::from_u128(111);
        let second_id = Uuid::from_u128(222);
        for (id, reference, position) in
            [(first_id, "R1", Point::new(2.0, 2.0)), (second_id, "R2", Point::new(8.0, 8.0))]
        {
            design.footprints.push(Footprint {
                id,
                name: "R_0603".into(),
                reference_designator: reference.into(),
                position,
                pad_positions: vec![PadPosition {
                    number: "1".into(),
                    x: 0.0,
                    y: 0.0,
                    pad_type: PadType::SurfaceMount,
                    width: 1.0,
                    height: 0.5,
                    net_id: Some(net),
                    ..PadPosition::default()
                }],
                ..Footprint::default()
            });
        }
        design.tracks.push(pcb::Track {
            id: Uuid::from_u128(333),
            net_id: Uuid::nil(),
            layer: 0,
            width: 0.25,
            path: vec![Point::new(14.0, 14.0), Point::new(17.0, 14.0)],
        });
        design.vias.push(pcb::Via {
            id: Uuid::from_u128(444),
            net_id: Some(net),
            position: Point::new(17.0, 17.0),
            layer_start: 0,
            layer_end: 1,
            diameter: 0.6,
            drill: 0.3,
        });
        let mut editor = TrackEditor::new(&design);

        assert_eq!(editor.select_all(&design), 4);
        let filter = BoardSelectionFilter { tracks: false, ..BoardSelectionFilter::default() };
        editor.set_selection_filter(filter);
        assert_eq!(editor.select_all(&design), 3);
        assert_eq!(
            editor.select_in_rect(&design, Point::new(0.0, 0.0), Point::new(10.0, 10.0), false),
            2
        );
        editor.set_selection_filter(BoardSelectionFilter::default());
        assert_eq!(editor.select_all(&design), 4);
        assert_eq!(
            editor.select_in_rect(&design, Point::new(13.0, 13.0), Point::new(18.0, 18.0), false),
            2
        );

        assert_eq!(
            editor.select_at(&design, Point::new(2.0, 2.0), 0.5),
            Some(BoardSelection::Footprint(first_id))
        );
        assert_eq!(
            editor.select_at_additive(&design, Point::new(8.0, 8.0), 0.5, true),
            Some(BoardSelection::Footprint(second_id))
        );
        assert_eq!(editor.selection_count(), 2);
        assert_eq!(
            editor.select_at_additive(&design, Point::new(8.0, 8.0), 0.5, true),
            None,
            "additive click toggles an existing selection off"
        );
        assert_eq!(editor.selection_count(), 1);
        assert_eq!(editor.selection(), Some(BoardSelection::Footprint(first_id)));
        assert!(
            editor.select_in_rect(&design, Point::new(0.0, 0.0), Point::new(10.0, 10.0), false)
                == 2
        );

        assert_eq!(editor.copy_selection(&design), 2);
        let before_paste = design.clone();
        let pasted = editor.paste_clipboard(&mut design, Point::new(5.0, 5.0)).expect("paste");
        assert_eq!(pasted.len(), 2);
        assert_eq!(design.footprints.len(), 4);
        let pasted_footprint = design
            .footprints
            .iter()
            .find(|footprint| pasted.contains(&BoardSelection::Footprint(footprint.id)))
            .expect("pasted footprint");
        assert_ne!(pasted_footprint.id, first_id);
        assert_ne!(pasted_footprint.reference_designator, "R1");
        assert_ne!(pasted_footprint.reference_designator, "R2");
        assert_eq!(pasted_footprint.position, Point::new(7.0, 7.0));

        let doubled =
            editor.duplicate_selection(&mut design, Point::new(0.0, 5.0)).expect("duplicate");
        assert_eq!(doubled.len(), 2);
        assert_eq!(design.footprints.len(), 6);
        assert!(editor.undo(&mut design));
        assert_eq!(design.footprints.len(), 4);
        assert!(editor.undo(&mut design));
        assert_eq!(design.footprints.len(), 2);
        assert!(editor.redo(&mut design));
        assert_eq!(design.footprints.len(), 4);

        editor.select_at(&design, Point::new(2.0, 2.0), 0.5);
        assert!(editor.cut_selection(&mut design).is_ok());
        assert_eq!(design.footprints.len(), 3);
        assert!(!design.footprints.iter().any(|footprint| footprint.id == first_id));
        assert!(editor.undo(&mut design));
        assert_eq!(design.footprints.len(), 4);
        assert!(design.footprints.iter().any(|footprint| footprint.id == first_id));
        assert_eq!(design.tracks.len(), before_paste.tracks.len());
    }

    #[test]
    fn align_distribute_drag_and_live_route_are_previewed_and_undoable() {
        let mut design = design();
        for (id, y, start_x, end_x) in [
            (Uuid::from_u128(1), 1.0, 1.0, 2.0),
            (Uuid::from_u128(2), 3.0, 4.0, 5.0),
            (Uuid::from_u128(3), 7.0, 9.0, 10.0),
        ] {
            design.tracks.push(pcb::Track {
                id,
                net_id: Uuid::nil(),
                layer: 0,
                width: 0.25,
                path: vec![Point::new(start_x, y), Point::new(end_x, y)],
            });
        }
        let mut editor = TrackEditor::new(&design);
        assert!(matches!(
            editor.align_selected(&mut design, BoardAlign::Left),
            Err(SelectionEditError::TooFewSelected { required: 2 })
        ));
        assert_eq!(editor.select_all(&design), 3);
        assert_eq!(editor.align_selected(&mut design, BoardAlign::Left).expect("align"), 2);
        let bounds: Vec<[f64; 4]> = design
            .tracks
            .iter()
            .map(|track| pcb::geometry::track_bounds(track).expect("bounds"))
            .collect();
        assert!((bounds[0][0] - bounds[1][0]).abs() < 1e-9);
        assert!((bounds[0][0] - bounds[2][0]).abs() < 1e-9);
        assert!(editor.undo(&mut design));
        assert_eq!(design.tracks[1].path[0], Point::new(4.0, 3.0));
        assert!(editor.redo(&mut design));
        assert!(!editor.redo(&mut design));

        assert!(editor.undo(&mut design));
        assert_eq!(editor.select_all(&design), 3);
        assert_eq!(
            editor
                .distribute_selected(&mut design, BoardDistribute::Horizontal)
                .expect("distribute"),
            1
        );
        assert_eq!(design.tracks[1].path[0], Point::new(5.0, 3.0));
        assert!(editor.undo(&mut design));
        assert_eq!(design.tracks[1].path[0], Point::new(4.0, 3.0));

        let (mut routed_design, _) = with_nets();
        let before = routed_design.clone();
        let mut editor = TrackEditor::new(&routed_design);
        editor.set_corner_style(RouteCornerStyle::Arc);
        editor.set_corner_radius(1.0);
        assert_eq!(editor.corner_style(), RouteCornerStyle::Arc);
        assert_eq!(editor.corner_radius(), 1.0);
        assert_eq!(
            editor.begin_live_route(&routed_design, Point::new(2.0, 2.0)).expect("start"),
            RouteClick::Started
        );
        assert!(editor.route_preview().is_none());
        let preview_tracks = editor
            .preview_route_at(&routed_design, Point::new(8.0, 2.0))
            .expect("preview")
            .tracks
            .len();
        assert!(preview_tracks > 0);
        assert_eq!(
            snapshot(&routed_design),
            snapshot(&before),
            "preview must not mutate the board"
        );
        assert!(editor.switch_live_layer(&routed_design, 1).expect("switch"));
        assert_eq!(editor.live_route_layer(), Some(1));
        assert!(!editor.route_preview().expect("preview after switch").vias.is_empty());
        assert_eq!(snapshot(&routed_design), snapshot(&before));
        editor.preview_route_at(&routed_design, Point::new(8.0, 6.0)).expect("second leg");
        assert_eq!(snapshot(&routed_design), snapshot(&before));
        let click = editor.commit_live_route(&mut routed_design).expect("commit");
        assert!(
            matches!(click, RouteClick::Routed { tracks, vias } if tracks > 0 && vias >= 1),
            "{click:?}"
        );
        assert!(!routed_design.tracks.is_empty());
        assert!(!routed_design.vias.is_empty());
        assert!(editor.undo(&mut routed_design));
        assert_eq!(snapshot(&routed_design), snapshot(&before));
        assert!(editor.redo(&mut routed_design));
        assert!(!routed_design.tracks.is_empty());

        let (mut drag_design, _) = with_nets();
        let before_drag = drag_design.clone();
        let mut drag_editor = TrackEditor::new(&drag_design);
        assert!(drag_editor.begin_drag_at(&drag_design, Point::new(2.0, 2.0), 0.5));
        assert!(drag_editor.is_dragging());
        assert!(drag_editor.preview_drag(Point::new(4.26, 4.26), true, 0.5));
        assert_eq!(drag_editor.drag_delta(), Point::new(2.5, 2.5));
        assert_eq!(
            snapshot(&drag_design),
            snapshot(&before_drag),
            "drag preview must not mutate the board"
        );
        assert_eq!(drag_editor.commit_drag(&mut drag_design).expect("drag commit"), 1);
        assert_eq!(drag_design.footprints[0].position, Point::new(4.5, 4.5));
        assert!(drag_editor.undo(&mut drag_design));
        assert_eq!(drag_design.footprints[0].position, Point::new(2.0, 2.0));

        assert!(drag_editor.begin_drag_at(&drag_design, Point::new(2.0, 2.0), 0.5));
        drag_editor.preview_drag(Point::new(5.0, 5.0), false, MOVE_GRID);
        drag_editor.cancel_drag();
        assert!(!drag_editor.is_dragging());
        assert_eq!(drag_design.footprints[0].position, Point::new(2.0, 2.0));

        let (mut reroute_design, net) = with_nets();
        reroute_design.tracks.push(pcb::Track {
            id: Uuid::from_u128(77),
            net_id: Uuid::from_u128(1),
            layer: 0,
            width: 0.25,
            path: vec![Point::new(5.0, 5.0), Point::new(12.0, 5.0)],
        });
        let mut reroute_editor = TrackEditor::new(&reroute_design);
        assert_eq!(
            reroute_editor.select_at(&reroute_design, Point::new(8.0, 5.0), 0.2),
            Some(BoardSelection::Track(Uuid::from_u128(77)))
        );
        let before_reroute = reroute_design.clone();
        let result = reroute_editor.reroute_selected_track(&mut reroute_design).expect("reroute");
        assert!(matches!(result, RouteClick::Routed { tracks, .. } if tracks > 0));
        assert!(!reroute_design.tracks.iter().any(|track| track.id == Uuid::from_u128(77)));
        assert!(reroute_editor.undo(&mut reroute_design));
        assert_eq!(snapshot(&reroute_design), snapshot(&before_reroute));
        let _ = net;
    }

    #[test]
    fn draw_tools_create_graphics_zones_and_keepouts_as_undoable_edits() {
        let mut design = design();
        let mut editor = TrackEditor::new(&design);
        let before = design.clone();

        editor.set_draw_tool(Some(BoardDrawTool::Line));
        assert_eq!(editor.draw_click(&mut design, Point::new(2.0, 2.0)).expect("point"), None);
        let selected =
            editor.draw_click(&mut design, Point::new(8.0, 2.0)).expect("line").expect("selection");
        assert!(matches!(selected, BoardSelection::Graphic(_)));
        assert_eq!(design.graphics.len(), 1);
        assert!(editor.undo(&mut design));
        assert_eq!(snapshot(&design), snapshot(&before));

        editor.set_draw_tool(Some(BoardDrawTool::Text));
        let selected =
            editor.draw_click(&mut design, Point::new(4.0, 4.0)).expect("text").expect("selection");
        let BoardSelection::Graphic(text_id) = selected else {
            panic!("text graphic should be selected");
        };
        let text = design.graphics.iter().find(|graphic| graphic.id == text_id).expect("text");
        assert!(matches!(&text.kind, pcb::BoardGraphicKind::Text { text, .. } if text == "TEXT"));
        assert!(editor.undo(&mut design));

        editor.set_draw_tool(Some(BoardDrawTool::Arc));
        assert_eq!(editor.draw_click(&mut design, Point::new(2.0, 2.0)).expect("a"), None);
        assert_eq!(editor.draw_click(&mut design, Point::new(5.0, 5.0)).expect("b"), None);
        let selected =
            editor.draw_click(&mut design, Point::new(8.0, 2.0)).expect("arc").expect("selection");
        assert!(matches!(selected, BoardSelection::Graphic(_)));
        assert!(editor.undo(&mut design));

        editor.set_draw_tool(Some(BoardDrawTool::Zone));
        editor.draw_click(&mut design, Point::new(2.0, 2.0)).expect("z1");
        editor.draw_click(&mut design, Point::new(18.0, 2.0)).expect("z2");
        editor.draw_click(&mut design, Point::new(18.0, 18.0)).expect("z3");
        editor.draw_click(&mut design, Point::new(2.0, 18.0)).expect("z4");
        let zone = editor.finish_draw(&mut design).expect("zone");
        let BoardSelection::Zone(zone_id) = zone else {
            panic!("zone should be selected");
        };
        let created = design.zones.iter().find(|zone| zone.id == zone_id).expect("zone");
        assert!(!created.is_keepout());
        assert_eq!(created.layers, vec![0]);
        assert_eq!(created.polygons[0].len(), 4);
        assert!(editor.undo(&mut design));
        assert!(design.zones.is_empty());

        editor.set_draw_tool(Some(BoardDrawTool::Keepout));
        editor.draw_click(&mut design, Point::new(4.0, 4.0)).expect("k1");
        editor.draw_click(&mut design, Point::new(8.0, 4.0)).expect("k2");
        editor.draw_click(&mut design, Point::new(8.0, 8.0)).expect("k3");
        let keepout = editor.finish_draw(&mut design).expect("keepout");
        let BoardSelection::Zone(keepout_id) = keepout else {
            panic!("keepout should be selected");
        };
        let created = design.zones.iter().find(|zone| zone.id == keepout_id).expect("keepout");
        assert!(created.is_keepout());
        assert_eq!(created.layers, vec![0, 1]);
        let flags = created.keepout.clone().expect("keepout flags");
        assert!(flags.tracks && flags.vias && flags.pads && flags.copper_pour);
        assert!(editor.undo(&mut design));

        editor.set_draw_tool(Some(BoardDrawTool::Polygon));
        editor.draw_click(&mut design, Point::new(5.0, 5.0)).expect("p1");
        editor.draw_click(&mut design, Point::new(9.0, 5.0)).expect("p2");
        assert_eq!(editor.finish_draw(&mut design), Err(SelectionEditError::IncompleteShape));
        editor.draw_click(&mut design, Point::new(9.0, 9.0)).expect("p3");
        assert!(matches!(editor.finish_draw(&mut design), Ok(BoardSelection::Graphic(_))));
        assert_eq!(design.graphics.len(), 1);
        editor.cancel_draw();
        editor.set_draw_tool(Some(BoardDrawTool::Line));
        editor.draw_click(&mut design, Point::new(1.0, 1.0)).expect("l1");
        editor.cancel_draw();
        assert!(editor.draw_points().is_empty());
        assert_eq!(editor.finish_draw(&mut design), Err(SelectionEditError::IncompleteShape));
    }

    #[test]
    fn zone_pour_and_property_updates_are_undoable_and_previews_do_not_mutate() {
        let mut design = design();
        let net = Uuid::from_u128(5);
        design.nets.push(pcb::PcbNet { id: net, name: "GND".into() });
        let mut editor = TrackEditor::new(&design);
        editor.set_net(net);
        editor.set_draw_tool(Some(BoardDrawTool::Zone));
        editor.draw_click(&mut design, Point::new(2.0, 2.0)).expect("z1");
        editor.draw_click(&mut design, Point::new(18.0, 2.0)).expect("z2");
        editor.draw_click(&mut design, Point::new(18.0, 18.0)).expect("z3");
        editor.draw_click(&mut design, Point::new(2.0, 18.0)).expect("z4");
        let BoardSelection::Zone(zone_id) = editor.finish_draw(&mut design).expect("zone") else {
            panic!("zone selection");
        };
        assert!(design.zones[0].fills.is_empty());
        let filled = editor.pour_zones(&mut design).expect("pour");
        assert_eq!(filled, 1);
        assert!(!design.zones[0].fills.is_empty());
        let after_pour = design.clone();
        assert_eq!(editor.pour_zones(&mut design).expect("second pour"), 0);
        assert_eq!(snapshot(&design), snapshot(&after_pour));

        editor
            .update_zone_properties(
                &mut design,
                zone_id,
                ZoneUpdate {
                    priority: Some(3),
                    name: Some("GND pour".into()),
                    ..Default::default()
                },
            )
            .expect("zone update");
        let zone = design.zones.iter().find(|zone| zone.id == zone_id).expect("zone");
        assert_eq!(zone.priority, 3);
        assert_eq!(zone.name, "GND pour");
        assert!(zone.fills.is_empty(), "priority change must clear stale fills");
        assert!(editor.undo(&mut design));
        assert_eq!(design.zones[0].priority, 0);
        assert!(design.zones[0].name.is_empty());
        assert!(!design.zones[0].fills.is_empty());

        editor.set_draw_tool(Some(BoardDrawTool::Line));
        editor.draw_click(&mut design, Point::new(3.0, 3.0)).expect("line start");
        let BoardSelection::Graphic(graphic_id) =
            editor.draw_click(&mut design, Point::new(9.0, 3.0)).expect("line").expect("selection")
        else {
            panic!("graphic selection");
        };
        editor
            .update_graphic_properties(
                &mut design,
                graphic_id,
                GraphicUpdate {
                    width: Some(0.3),
                    layer: Some(1),
                    fill: Some("solid".into()),
                    ..Default::default()
                },
            )
            .expect("graphic update");
        let graphic =
            design.graphics.iter().find(|graphic| graphic.id == graphic_id).expect("graphic");
        assert_eq!(graphic.width, 0.3);
        assert_eq!(graphic.layer, 1);
        assert!(graphic.is_filled());
        assert!(editor.undo(&mut design));
        assert_eq!(design.graphics[0].width, 0.15);
        assert_eq!(design.graphics[0].layer, 0);
    }

    #[test]
    fn outline_updates_validate_simple_polygon_and_undo() {
        let mut design = design();
        let before = design.clone();
        let mut editor = TrackEditor::new(&design);
        let square = vec![
            Point::new(1.0, 1.0),
            Point::new(18.0, 1.0),
            Point::new(18.0, 18.0),
            Point::new(1.0, 18.0),
        ];
        editor.update_outline(&mut design, &square).expect("outline update");
        assert_eq!(design.outline.points, square);
        assert!(editor.undo(&mut design));
        assert_eq!(snapshot(&design), snapshot(&before));

        let bowtie = vec![
            Point::new(1.0, 1.0),
            Point::new(10.0, 10.0),
            Point::new(10.0, 1.0),
            Point::new(1.0, 10.0),
        ];
        assert!(matches!(
            editor.update_outline(&mut design, &bowtie),
            Err(SelectionEditError::BoardEdit(pcb::BoardEditError::InvalidOutline))
        ));
        let too_short = vec![Point::new(1.0, 1.0), Point::new(5.0, 1.0)];
        assert!(matches!(
            editor.update_outline(&mut design, &too_short),
            Err(SelectionEditError::BoardEdit(pcb::BoardEditError::InvalidOutline))
        ));
        assert_eq!(snapshot(&design), snapshot(&before));
    }

    #[test]
    fn board_setup_constraints_validate_and_record_one_undo_step() {
        let mut design = design();
        let positive = Uuid::from_u128(11);
        let negative = Uuid::from_u128(12);
        design.nets.push(pcb::PcbNet { id: positive, name: "USB_P".into() });
        design.nets.push(pcb::PcbNet { id: negative, name: "USB_N".into() });
        let before = design.clone();
        let mut editor = TrackEditor::new(&design);

        let rules = DrcRules { min_track_width: 0.3, ..DrcRules::default() };
        let classes = vec![NetClass {
            name: "HighSpeed".into(),
            members: vec!["USB_P".into()],
            clearance: Some(0.4),
            track_width: Some(0.25),
            ..NetClass::default()
        }];
        let custom = vec![CustomRule {
            name: "Top thick".into(),
            net_class: "HighSpeed".into(),
            layer: Some(0),
            min_track_width: Some(0.25),
            ..CustomRule::default()
        }];
        let pairs = vec![DifferentialPair {
            name: "USB".into(),
            positive_net: positive,
            negative_net: negative,
            width: 0.2,
            gap: 0.15,
            max_length_delta: Some(1.0),
        }];
        editor
            .update_board_setup(
                &mut design,
                rules.clone(),
                classes.clone(),
                custom.clone(),
                pairs.clone(),
            )
            .expect("board setup");
        assert_eq!(design.rules.min_track_width, 0.3);
        assert_eq!(design.net_classes, classes);
        assert_eq!(design.custom_rules, custom);
        assert_eq!(design.differential_pairs, pairs);
        assert!(editor.undo(&mut design));
        assert_eq!(snapshot(&design), snapshot(&before));

        let invalid = vec![NetClass { name: String::new(), ..NetClass::default() }];
        assert!(matches!(
            editor.update_board_setup(&mut design, rules, invalid, Vec::new(), Vec::new()),
            Err(SelectionEditError::Constraint(pcb::ConstraintError::InvalidName(_)))
        ));
        assert_eq!(snapshot(&design), snapshot(&before));
    }

    #[test]
    fn graphics_and_zones_copy_paste_and_respect_selection_filter() {
        let mut design = design();
        let mut editor = TrackEditor::new(&design);
        editor.set_draw_tool(Some(BoardDrawTool::Line));
        editor.draw_click(&mut design, Point::new(2.0, 2.0)).expect("line start");
        let graphic =
            editor.draw_click(&mut design, Point::new(6.0, 2.0)).expect("line").expect("selection");
        editor.set_draw_tool(Some(BoardDrawTool::Zone));
        editor.draw_click(&mut design, Point::new(8.0, 8.0)).expect("z1");
        editor.draw_click(&mut design, Point::new(18.0, 8.0)).expect("z2");
        editor.draw_click(&mut design, Point::new(18.0, 18.0)).expect("z3");
        let zone = editor.finish_draw(&mut design).expect("zone");

        editor.set_selection_filter(BoardSelectionFilter { graphics: false, ..Default::default() });
        assert_eq!(editor.select_all(&design), 1);
        assert_eq!(editor.selections(), &[zone]);
        editor.set_selection_filter(BoardSelectionFilter::default());
        assert_eq!(editor.select_all(&design), 2);
        assert_eq!(editor.copy_selection(&design), 2);
        let pasted = editor.paste_clipboard(&mut design, Point::new(1.0, 1.0)).expect("paste");
        assert_eq!(pasted.len(), 2);
        assert_eq!(design.graphics.len(), 2);
        assert_eq!(design.zones.len(), 2);
        assert!(design.graphics.iter().any(|item| item.id
            != match graphic {
                BoardSelection::Graphic(id) => id,
                _ => unreachable!(),
            }));
        assert!(matches!(pasted[0], BoardSelection::Graphic(_)));
        assert!(matches!(pasted[1], BoardSelection::Zone(id) if id != match zone {
            BoardSelection::Zone(zone_id) => zone_id,
            _ => unreachable!(),
        }));
    }
}
