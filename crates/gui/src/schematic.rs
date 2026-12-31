//! Headless schematic document, canvas transform and wire-capture state.
//!
//! The document owns [`core::project::SchematicData`] and a bounded snapshot
//! history. It does not depend on egui: viewport coordinates are converted by
//! [`SchematicTransform`], and the Studio adapter draws the result. Editing
//! supports multi-object selection with an object-type selection filter and
//! rectangle selection, deterministic label/component search, component
//! transforms, general/custom field editing, clipboard cut/copy/paste/duplicate,
//! continuous preview-based wire chains with pin/wire endpoint snapping and
//! automatic junctions, and undoable object placement/deletion/movement.
//! Pointer-drag preview state and selection hit checks support the Studio
//! canvas adapter. Symbol placement, annotation, connectivity-derived nets and
//! child-sheet loading are later increments.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use core::component::{
    Component, ComponentMirror, ComponentPlacement, ComponentProperty, ComponentPropertyPlacement,
    DEFAULT_PROPERTY_FONT_SIZE,
};
use core::project::SchematicData;
use core::sheet::{
    Bus, BusAlias, BusEntry, DirectiveLabel, Junction, Label, LabelPosition, LabelType, NoConnect,
    RuleArea, Sheet, SheetGraphic, SheetPin, Wire,
};
use core::symbol::PinType;
use core::{Point, PreservedNode, SourceDocument};
use renderer::BoardView;
use uuid::Uuid;

use crate::document::DocumentError;
use crate::schematic_library::SymbolCatalog;

/// Smallest 2D schematic zoom multiplier supported by KiCad.
pub const MIN_SCHEMATIC_ZOOM: f64 = 0.01;
/// Largest 2D schematic zoom multiplier supported by KiCad.
pub const MAX_SCHEMATIC_ZOOM: f64 = 100.0;
/// Multiplier applied by one schematic zoom step.
pub const SCHEMATIC_ZOOM_STEP: f64 = 1.3;
/// KiCad's default A4 landscape page width in millimetres.
pub const SCHEMATIC_PAGE_WIDTH: f64 = 297.0;
/// KiCad's default A4 landscape page height in millimetres.
pub const SCHEMATIC_PAGE_HEIGHT: f64 = 210.0;
/// Default viewport margin around the complete drawing sheet in logical points.
pub const SCHEMATIC_PAGE_MARGIN: f64 = 12.0;
/// Wire endpoint snap grid in schematic millimetres.
pub const WIRE_GRID: f64 = 1.27;
/// Maximum number of schematic snapshots retained for undo.
pub const MAX_SCHEMATIC_HISTORY: usize = 64;
/// Maximum number of characters accepted in a placed net label name.
pub const LABEL_NAME_MAX_LEN: usize = 128;
/// Maximum number of characters accepted in a component reference designator.
pub const REFERENCE_MAX_LEN: usize = 64;
/// Maximum number of characters accepted in a component field name.
pub const FIELD_NAME_MAX_LEN: usize = 64;
/// Maximum distance in millimetres for wiring to snap to a pin or wire anchor.
pub const WIRE_CONNECT_SNAP: f64 = WIRE_GRID * 0.75;
/// Offset applied by a duplicated selection or an unanchored paste.
pub const PASTE_OFFSET: Point = Point { x: 2.0 * WIRE_GRID, y: 2.0 * WIRE_GRID };
/// Default horizontal and vertical extent of a new wire-to-bus entry.
pub const BUS_ENTRY_SIZE: f64 = 2.54;
/// Placeholder component body width in schematic millimetres.
pub(crate) const COMPONENT_WIDTH: f64 = 6.35;
/// Placeholder component body height in schematic millimetres.
pub(crate) const COMPONENT_HEIGHT: f64 = 5.08;

/// KiCad symbol attribute flags stored in preserved component source nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComponentAttribute {
    /// Exclude the symbol from simulation.
    ExcludeFromSimulation,
    /// Exclude the symbol from the bill of materials.
    ExcludeFromBillOfMaterials,
    /// Exclude the symbol from the board.
    ExcludeFromBoard,
    /// Exclude the symbol from position files.
    ExcludeFromPositionFiles,
    /// Mark the symbol as do not populate.
    DoNotPopulate,
}

impl ComponentAttribute {
    pub(crate) const fn token(self) -> &'static str {
        match self {
            Self::ExcludeFromSimulation => "exclude_from_sim",
            Self::ExcludeFromBillOfMaterials => "in_bom",
            Self::ExcludeFromBoard => "on_board",
            Self::ExcludeFromPositionFiles => "in_pos_files",
            Self::DoNotPopulate => "dnp",
        }
    }

    const fn positive(self) -> bool {
        matches!(
            self,
            Self::ExcludeFromBillOfMaterials
                | Self::ExcludeFromBoard
                | Self::ExcludeFromPositionFiles
        )
    }

    /// Whether the component currently has this exclusion attribute set.
    pub(crate) fn excluded(self, component: &Component) -> bool {
        let stored = component
            .preserved
            .iter()
            .find(|node| node.head == self.token())
            .and_then(|node| parse_attribute_boolean(&node.source));
        let value = stored.unwrap_or(self.positive());
        if self.positive() { !value } else { value }
    }

    fn node_source(self, excluded: bool) -> String {
        let value = if self.positive() { !excluded } else { excluded };
        format!("({} {})", self.token(), if value { "yes" } else { "no" })
    }
}

fn parse_attribute_boolean(source: &str) -> Option<bool> {
    let value = source.split_whitespace().nth(1)?.trim_end_matches(')');
    match value {
        "yes" | "true" => Some(true),
        "no" | "false" => Some(false),
        _ => None,
    }
}

/// Horizontal text alignment of a placed symbol field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldHorizontalAlign {
    Left,
    Center,
    Right,
}

impl FieldHorizontalAlign {
    pub(crate) const ALL: [Self; 3] = [Self::Left, Self::Center, Self::Right];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
        }
    }

    pub(crate) fn from_placement(placement: &ComponentPropertyPlacement) -> Self {
        if placement.justify_left && !placement.justify_right {
            Self::Left
        } else if placement.justify_right && !placement.justify_left {
            Self::Right
        } else {
            Self::Center
        }
    }

    fn apply(self, placement: &mut ComponentPropertyPlacement) {
        match self {
            Self::Left => {
                placement.justify_left = true;
                placement.justify_right = false;
            }
            Self::Center => {
                placement.justify_left = false;
                placement.justify_right = false;
            }
            Self::Right => {
                placement.justify_left = false;
                placement.justify_right = true;
            }
        }
    }
}

/// Vertical text alignment of a placed symbol field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldVerticalAlign {
    Top,
    Center,
    Bottom,
}

impl FieldVerticalAlign {
    pub(crate) const ALL: [Self; 3] = [Self::Top, Self::Center, Self::Bottom];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Center => "Center",
            Self::Bottom => "Bottom",
        }
    }

    pub(crate) fn from_placement(placement: &ComponentPropertyPlacement) -> Self {
        if placement.justify_top && !placement.justify_bottom {
            Self::Top
        } else if placement.justify_bottom && !placement.justify_top {
            Self::Bottom
        } else {
            Self::Center
        }
    }

    fn apply(self, placement: &mut ComponentPropertyPlacement) {
        match self {
            Self::Top => {
                placement.justify_top = true;
                placement.justify_bottom = false;
            }
            Self::Center => {
                placement.justify_top = false;
                placement.justify_bottom = false;
            }
            Self::Bottom => {
                placement.justify_top = false;
                placement.justify_bottom = true;
            }
        }
    }
}

/// One field row in the Symbol Properties dialog apply request.
#[derive(Debug, Clone)]
pub(crate) struct SymbolPropertiesFieldEdit {
    pub name: String,
    /// Original property name for dialog renames; `None` marks a new field.
    pub original_name: Option<String>,
    pub value: String,
    pub visible: bool,
    pub show_name: bool,
    pub italic: bool,
    pub bold: bool,
    pub horizontal: FieldHorizontalAlign,
    pub vertical: FieldVerticalAlign,
}

/// Complete edit request produced by the Symbol Properties dialog.
#[derive(Debug, Clone, Default)]
pub(crate) struct SymbolPropertiesDialogEdits {
    pub fields: Vec<SymbolPropertiesFieldEdit>,
    pub attributes: Vec<(ComponentAttribute, bool)>,
    pub rotation: Option<f64>,
    pub mirror: Option<Option<ComponentMirror>>,
    pub unit: Option<u32>,
    pub body_style: Option<u32>,
    pub pin_numbers_visible: Option<bool>,
    pub pin_names_visible: Option<bool>,
    pub embedded_files: Option<Vec<core::symbol::SymbolEmbeddedFile>>,
    pub pins: Vec<SymbolPropertiesPinEdit>,
}

/// One editable row of the Pin Functions tab.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SymbolPropertiesPinEdit {
    /// Index of the pin in the resolved library symbol.
    pub pin_index: usize,
    /// Base pin name; empty becomes `~`.
    pub name: String,
    pub electrical_type: core::PinType,
    pub graphic: core::symbol::PinGraphic,
    /// Chosen alternate pin-function name; empty selects the base function.
    pub alternate: String,
}

/// Active pointer tool in the schematic canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicTool {
    /// Select existing objects without inserting geometry.
    Select,
    /// Preview a connected wire chain and finish it as one undoable edit.
    Wire,
    /// Preview a connected bus chain and finish it as one undoable edit.
    Bus,
    /// Preview a sheet polyline and finish it as one undoable edit.
    Line,
    /// Draw a rectangle with two clicks.
    Rectangle,
    /// Draw a circle from a centre and edge point with two clicks.
    Circle,
    /// Draw a cubic Bezier curve from four clicks.
    Bezier,
    /// Draw a circular arc from start, end and midpoint clicks.
    Arc,
    /// Place a wire-to-bus entry on the grid.
    BusEntry,
    /// Place a text note on the grid.
    Text,
    /// Draw a bordered text box with two clicks.
    TextBox,
    /// Place a text table with rows and columns.
    Table,
    /// Place a directive label that assigns design classes.
    DirectiveLabel,
    /// Draw a closed rule area polygon.
    RuleArea,
    /// Place a junction on the grid.
    Junction,
    /// Place a no-connect marker on the grid.
    NoConnect,
    /// Place a local net label on the grid.
    LocalLabel,
    /// Place a global net label on the grid.
    GlobalLabel,
    /// Place a hierarchical net label on the active child sheet.
    HierarchicalLabel,
    /// Place a library symbol from the active symbol catalog.
    PlaceSymbol,
    /// Place a power symbol from the active symbol catalog.
    PlacePower,
}

/// Selected root-sheet object, identified independently of list positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchematicSelection {
    /// A placed component.
    Component(Uuid),
    /// One pin of a placed component, as `(component id, pin index)`.
    Pin(Uuid, usize),
    /// A wire on the active root sheet.
    Wire(Uuid),
    /// A bus line on the active sheet.
    Bus(Uuid),
    /// A wire-to-bus entry on the active sheet.
    BusEntry(Uuid),
    /// A non-electrical sheet graphic on the active sheet.
    SheetGraphic(Uuid),
    /// A directive label on the active sheet.
    DirectiveLabel(Uuid),
    /// A rule area on the active sheet.
    RuleArea(Uuid),
    /// A junction on the active root sheet.
    Junction(Uuid),
    /// A no-connect marker on the active root sheet.
    NoConnect(Uuid),
    /// A net label on the active root sheet.
    Label(Uuid),
}

/// How a primary Select-tool drag on empty canvas behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicSelectionMode {
    /// Dragging empty canvas pans the view.
    Cursor,
    /// Dragging empty canvas draws a selection rectangle.
    Rectangle,
    /// Dragging empty canvas draws a freehand lasso that selects enclosed objects.
    Lasso,
}

/// Edge or centre used by [`SchematicDocument::align_selected`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicAlign {
    /// Align left edges.
    Left,
    /// Align horizontal centres.
    HorizontalCenter,
    /// Align right edges.
    Right,
    /// Align top edges.
    Top,
    /// Align vertical centres.
    VerticalCenter,
    /// Align bottom edges.
    Bottom,
}

/// Axis used by [`SchematicDocument::distribute_selected`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicDistribute {
    /// Space centres evenly from left to right.
    Horizontal,
    /// Space centres evenly from top to bottom.
    Vertical,
}

/// Objects copied from the root sheet for paste or duplicate.
///
/// The clipboard is preview data outside document history. Preserved source
/// text gets fresh deterministic UUIDs when objects are pasted.
#[derive(Debug, Clone, Default)]
pub struct SchematicClipboard {
    components: Vec<Component>,
    wires: Vec<Wire>,
    buses: Vec<Bus>,
    bus_entries: Vec<BusEntry>,
    directive_labels: Vec<DirectiveLabel>,
    rule_areas: Vec<RuleArea>,
    graphics: Vec<SheetGraphic>,
    junctions: Vec<Junction>,
    no_connects: Vec<NoConnect>,
    labels: Vec<Label>,
    origin: Point,
}

impl SchematicClipboard {
    /// Number of copied objects.
    pub fn len(&self) -> usize {
        self.components.len()
            + self.wires.len()
            + self.buses.len()
            + self.bus_entries.len()
            + self.directive_labels.len()
            + self.rule_areas.len()
            + self.graphics.len()
            + self.junctions.len()
            + self.no_connects.len()
            + self.labels.len()
    }

    /// Whether the clipboard contains no objects.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Top-left anchor used to place the copies when pasting at a pointer.
    pub fn origin(&self) -> Point {
        self.origin
    }
}

/// Wire drawing constraint used for preview and clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WireLineMode {
    /// Draw segments at any angle.
    #[default]
    Free,
    /// Constrain each segment to horizontal or vertical.
    Orthogonal,
    /// Constrain each segment to horizontal, vertical or 45 degrees.
    Diagonal45,
}

impl WireLineMode {
    /// Short label shown in notices and toolbar tooltips.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Free => "Free angle",
            Self::Orthogonal => "90 degree",
            Self::Diagonal45 => "45 degree",
        }
    }
}

/// Which object types the Select tool can hit on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionFilter {
    /// Placed symbols and components.
    pub components: bool,
    /// Root-sheet wires.
    pub wires: bool,
    /// Root-sheet junctions.
    pub junctions: bool,
    /// Root-sheet no-connect markers.
    pub no_connects: bool,
    /// Root-sheet net labels.
    pub labels: bool,
}

impl Default for SelectionFilter {
    fn default() -> Self {
        Self::all()
    }
}

impl SelectionFilter {
    /// Allow every supported object type.
    pub const fn all() -> Self {
        Self { components: true, wires: true, junctions: true, no_connects: true, labels: true }
    }

    /// Whether every object type can be selected.
    pub const fn is_all(&self) -> bool {
        self.components && self.wires && self.junctions && self.no_connects && self.labels
    }

    /// Enable or disable every object type together.
    pub fn set_all(&mut self, enabled: bool) {
        self.components = enabled;
        self.wires = enabled;
        self.junctions = enabled;
        self.no_connects = enabled;
        self.labels = enabled;
    }
}

/// Kind of object returned by the Search bottom pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicSearchKind {
    /// A placed component.
    Component,
    /// A root-sheet net label.
    Label,
}

/// Matching options for schematic Find and the Search pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchematicSearchOptions {
    /// Match the query case exactly.
    pub match_case: bool,
    /// Only match whole words, not substrings inside a word.
    pub whole_words: bool,
    /// Treat the query as a regular expression.
    pub use_regex: bool,
    /// When regular expressions are off, `*` and `?` act as wildcards.
    pub use_wildcards: bool,
    /// Search labels and symbols on every loaded sheet, not only the active sheet.
    pub cross_sheets: bool,
}

impl Default for SchematicSearchOptions {
    fn default() -> Self {
        Self {
            match_case: false,
            whole_words: false,
            use_regex: false,
            use_wildcards: true,
            cross_sheets: true,
        }
    }
}

/// One Search-panel result with its stable object ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchematicSearchHit {
    /// Stable component or label ID.
    pub id: Uuid,
    /// Object type that owns `id`.
    pub kind: SchematicSearchKind,
    /// Sheet that owns the component or label.
    pub sheet: Uuid,
    /// Short display line for the result list.
    pub description: String,
}

fn is_search_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn page_dimensions(data: &SchematicData) -> (f64, f64) {
    let block = kicad_parser::read_title_block(data.source.as_ref());
    kicad_parser::paper_size_mm(&block.paper, block.portrait)
        .unwrap_or((SCHEMATIC_PAGE_WIDTH, SCHEMATIC_PAGE_HEIGHT))
}

fn active_source(data: &SchematicData, active_sheet: Uuid) -> Option<&SourceDocument> {
    let root = data.sheets.iter().find(|sheet| sheet.parent.is_none()).map(|sheet| sheet.id);
    if root == Some(active_sheet) {
        data.source.as_ref()
    } else {
        data.sheets.iter().find(|sheet| sheet.id == active_sheet)?.source.as_ref()
    }
}

fn active_source_mut(data: &mut SchematicData, active_sheet: Uuid) -> &mut Option<SourceDocument> {
    let root = data.sheets.iter().find(|sheet| sheet.parent.is_none()).map(|sheet| sheet.id);
    if root == Some(active_sheet) {
        &mut data.source
    } else if data.sheets.iter().any(|sheet| sheet.id == active_sheet) {
        &mut data
            .sheets
            .iter_mut()
            .find(|sheet| sheet.id == active_sheet)
            .expect("active sheet exists")
            .source
    } else {
        &mut data.source
    }
}

fn csv_field_escape(value: &str) -> String {
    if value.chars().any(|character| matches!(character, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

enum SearchMatcher {
    Any,
    Substring { needle: String, match_case: bool, whole_words: bool },
    Pattern(regex::Regex),
}

impl SearchMatcher {
    fn new(query: &str, options: SchematicSearchOptions) -> Result<Self, SchematicEditError> {
        if query.is_empty() {
            return Ok(Self::Any);
        }
        if options.use_regex {
            let mut pattern = String::new();
            if !options.match_case {
                pattern.push_str("(?i)");
            }
            if options.whole_words {
                pattern.push_str(r"\b(?:");
                pattern.push_str(query);
                pattern.push_str(r")\b");
            } else {
                pattern.push_str(query);
            }
            return regex::Regex::new(&pattern)
                .map(Self::Pattern)
                .map_err(|_| SchematicEditError::InvalidSearchPattern);
        }
        if options.use_wildcards && query.chars().any(|ch| ch == '*' || ch == '?') {
            let mut pattern = String::new();
            if !options.match_case {
                pattern.push_str("(?i)");
            }
            if options.whole_words {
                pattern.push_str(r"\b");
            }
            for ch in query.chars() {
                match ch {
                    '*' => pattern.push_str(".*"),
                    '?' => pattern.push('.'),
                    other => pattern.push_str(&regex::escape(&other.to_string())),
                }
            }
            if options.whole_words {
                pattern.push_str(r"\b");
            }
            return regex::Regex::new(&pattern)
                .map(Self::Pattern)
                .map_err(|_| SchematicEditError::InvalidSearchPattern);
        }
        Ok(Self::Substring {
            needle: if options.match_case { query.to_string() } else { query.to_lowercase() },
            match_case: options.match_case,
            whole_words: options.whole_words,
        })
    }

    fn matches(&self, text: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Pattern(pattern) => pattern.is_match(text),
            Self::Substring { needle, match_case, whole_words } => {
                let haystack = if *match_case { text.to_string() } else { text.to_lowercase() };
                if !*whole_words {
                    return haystack.contains(needle.as_str());
                }
                haystack.match_indices(needle.as_str()).any(|(index, _)| {
                    let before = haystack[..index].chars().next_back();
                    let after = haystack[index + needle.len()..].chars().next();
                    !before.is_some_and(is_search_word_char)
                        && !after.is_some_and(is_search_word_char)
                })
            }
        }
    }
}

/// What a schematic click did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireClick {
    /// The first click set a wire start point.
    Started,
    /// A later click fixed another vertex without committing document history.
    Continued,
    /// The legacy two-click operation committed the pending wire immediately.
    Added,
}

/// Result of KiCad-style no-connect placement at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoConnectClick {
    /// A new marker was committed.
    Placed(Uuid),
    /// The marker already at that point was removed.
    Removed(Uuid),
}

/// Why a wire-capture click could not change the schematic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchematicEditError {
    /// The schematic has no root sheet.
    NoRootSheet,
    /// The point is not finite.
    InvalidPoint,
    /// A finish/legacy-commit operation arrived before a start point was set.
    NotStarted,
    /// Consecutive resolved wire points are identical.
    SamePoint,
    /// A selection-based action had no selection.
    NoSelection,
    /// The selected component no longer exists.
    MissingComponent,
    /// A selected component does not have exactly one of each requested field.
    MissingComponentField,
    /// Legacy error retained for API compatibility; components are now deletable.
    ComponentDeletionUnsupported,
    /// The selected component placement cannot be rotated or mirrored.
    InvalidComponentPlacement,
    /// The selected wire is not on the root sheet.
    MissingWire,
    /// The selected junction is not on the root sheet.
    MissingJunction,
    /// The selected no-connect marker is not on the root sheet.
    MissingNoConnect,
    /// The selected label is not on the root sheet.
    MissingLabel,
    /// A label name was empty after trimming, or longer than
    /// `LABEL_NAME_MAX_LEN` characters.
    InvalidLabelName,
    /// A reference designator was empty, too long or contained whitespace.
    InvalidReference,
    /// A component field name was empty, too long or contained control characters.
    InvalidFieldName,
    /// Reference, Value and Footprint cannot be removed as custom fields.
    CannotRemoveCoreField,
    /// Reference, Value, Footprint, Datasheet and Description cannot be renamed.
    CannotRenameCoreField,
    /// The clipboard has no objects to paste.
    EmptyClipboard,
    /// The requested label type has no toolbar placement tool (power labels).
    UnsupportedLabelType,
    /// A symbol definition is empty or has no pins for the requested unit.
    InvalidSymbol,
    /// A sheet name, file name or size is not valid.
    InvalidSheet,
    /// The search regular expression does not compile.
    InvalidSearchPattern,
    /// The paper size name is unknown or the page settings cannot be written.
    InvalidPageSettings,
    /// An align or distribute action needs more selected objects.
    TooFewSelected {
        /// Minimum number of selected objects.
        required: usize,
    },
}

impl fmt::Display for SchematicEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRootSheet => write!(formatter, "the schematic has no root sheet"),
            Self::InvalidPoint => write!(formatter, "the schematic point is not finite"),
            Self::NotStarted => write!(formatter, "click a wire start point first"),
            Self::SamePoint => write!(formatter, "consecutive wire points are the same"),
            Self::NoSelection => write!(formatter, "select a schematic object first"),
            Self::MissingComponent => write!(formatter, "the selected component no longer exists"),
            Self::ComponentDeletionUnsupported => write!(
                formatter,
                "component deletion is deferred until reference instance records are editable"
            ),
            Self::InvalidComponentPlacement => {
                write!(formatter, "the component placement cannot be transformed")
            }
            Self::MissingWire => write!(formatter, "the selected wire is not on the root sheet"),
            Self::MissingJunction => {
                write!(formatter, "the selected junction is not on the root sheet")
            }
            Self::MissingNoConnect => {
                write!(formatter, "the selected no-connect is not on the root sheet")
            }
            Self::MissingLabel => write!(formatter, "the selected label is not on the root sheet"),
            Self::MissingComponentField => write!(
                formatter,
                "component field editing requires exactly one existing field of that name"
            ),
            Self::InvalidLabelName => write!(
                formatter,
                "the label name must be nonempty and at most {LABEL_NAME_MAX_LEN} characters"
            ),
            Self::InvalidReference => write!(
                formatter,
                "the reference must be 1 to {REFERENCE_MAX_LEN} characters without whitespace"
            ),
            Self::InvalidFieldName => write!(
                formatter,
                "the field name must be 1 to {FIELD_NAME_MAX_LEN} characters without control characters"
            ),
            Self::CannotRemoveCoreField => {
                write!(formatter, "Reference, Value and Footprint fields cannot be removed")
            }
            Self::CannotRenameCoreField => {
                write!(
                    formatter,
                    "Reference, Value, Footprint, Datasheet and Description fields cannot be renamed"
                )
            }
            Self::EmptyClipboard => write!(formatter, "the schematic clipboard is empty"),
            Self::UnsupportedLabelType => {
                write!(
                    formatter,
                    "power labels are placed by power symbols; use local, global or hierarchical labels"
                )
            }
            Self::InvalidSymbol => {
                write!(formatter, "the symbol has no library id or no pins for the selected unit")
            }
            Self::InvalidSheet => {
                write!(formatter, "the sheet name, file name or size is not valid")
            }
            Self::InvalidSearchPattern => {
                write!(formatter, "the search pattern is not a valid regular expression")
            }
            Self::InvalidPageSettings => {
                write!(formatter, "the page size is not supported or the title block is invalid")
            }
            Self::TooFewSelected { required } => {
                write!(formatter, "select at least {required} schematic objects")
            }
        }
    }
}

impl std::error::Error for SchematicEditError {}

/// Which symbols an annotation operation touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotationScope {
    /// Every sheet in the schematic.
    #[default]
    EntireSchematic,
    /// Components on the active sheet only.
    CurrentSheet,
    /// Only components in the current selection.
    SelectedItems,
}

/// Reading order used when assigning new references.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotationSortOrder {
    /// Sort by X position, then Y position.
    #[default]
    XPosition,
    /// Sort by Y position, then X position.
    YPosition,
}

/// How existing references in scope are handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotationMode {
    /// Keep unique existing references and fix only unannotated or duplicate ones.
    #[default]
    KeepExisting,
    /// Give every symbol in scope a new reference.
    ResetExisting,
}

/// Numbering method used for new references.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotationNumbering {
    /// Start after the explicit start number.
    #[default]
    FirstFreeAfterStart,
    /// Start after sheet page number × 100.
    FirstFreeAfterSheet100,
    /// Start after sheet page number × 1000.
    FirstFreeAfterSheet1000,
}

/// Options for [`SchematicDocument::annotate_with_options`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnnotationOptions {
    /// Symbols to annotate.
    pub scope: AnnotationScope,
    /// Order used to assign new references.
    pub sort_order: AnnotationSortOrder,
    /// Whether to keep existing references.
    pub mode: AnnotationMode,
    /// Numbering method.
    pub numbering: AnnotationNumbering,
    /// Number to start after for [`AnnotationNumbering::FirstFreeAfterStart`].
    pub start_number: u32,
    /// Keep the units of one multi-unit symbol under one shared reference.
    pub regroup_units: bool,
}

impl Default for AnnotationOptions {
    fn default() -> Self {
        Self {
            scope: AnnotationScope::EntireSchematic,
            sort_order: AnnotationSortOrder::XPosition,
            mode: AnnotationMode::KeepExisting,
            numbering: AnnotationNumbering::FirstFreeAfterStart,
            start_number: 0,
            regroup_units: false,
        }
    }
}

/// Result of updating symbols or library links from the catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SymbolUpdateReport {
    /// Components changed by the operation.
    pub updated: usize,
    /// Embedded symbol definitions replaced in the schematic cache.
    pub symbols: usize,
    /// Library links that were not found in the catalog.
    pub missing: Vec<String>,
}

/// Mapping between schematic millimetres and logical viewport points.
///
/// Screen coordinates have their origin at the top-left of the canvas;
/// schematic Y increases upward.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SchematicTransform {
    center_x: f64,
    center_y: f64,
    scale: f64,
    width: f64,
    height: f64,
}

impl SchematicTransform {
    /// Fit the complete A4 drawing sheet into a `width` by `height` viewport.
    pub fn for_data(data: &SchematicData, width: f64, height: f64) -> Option<Self> {
        Self::for_view(data, width, height, BoardView::default())
    }

    /// Fit the complete A4 drawing sheet and apply a zoom and pan view.
    pub fn for_view(
        _data: &SchematicData,
        width: f64,
        height: f64,
        view: BoardView,
    ) -> Option<Self> {
        if !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
            || !view.zoom.is_finite()
            || view.zoom <= 0.0
        {
            return None;
        }
        let (page_width, page_height) = page_dimensions(_data);
        let center = view.center.unwrap_or([page_width / 2.0, page_height / 2.0]);
        if center.iter().any(|value| !value.is_finite()) {
            return None;
        }

        let margin = SCHEMATIC_PAGE_MARGIN.min(width.min(height) / 4.0);
        let usable_width = (width - margin * 2.0).max(1.0);
        let usable_height = (height - margin * 2.0).max(1.0);
        let fit_scale = (usable_width / page_width).min(usable_height / page_height);
        let scale = fit_scale * view.zoom;
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }

        Some(Self { center_x: center[0], center_y: center[1], scale, width, height })
    }

    /// Screen points per schematic millimetre.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Convert schematic millimetres to viewport points.
    pub fn schematic_to_screen(&self, x: f64, y: f64) -> [f64; 2] {
        [
            self.width / 2.0 + (x - self.center_x) * self.scale,
            self.height / 2.0 + (y - self.center_y) * self.scale,
        ]
    }

    /// Convert viewport points to schematic millimetres.
    pub fn screen_to_schematic(&self, x: f64, y: f64) -> [f64; 2] {
        [
            self.center_x + (x - self.width / 2.0) / self.scale,
            self.center_y + (y - self.height / 2.0) / self.scale,
        ]
    }
}

/// Net-collision and disconnection markers shown during a schematic drag.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DragNetCollisionReport {
    /// Points where dragged pins contact a different net.
    pub collisions: Vec<Point>,
    /// Segments from an original pin position to its dragged position when a
    /// connection is broken.
    pub disconnections: Vec<(Point, Point)>,
}

impl DragNetCollisionReport {
    /// Whether there are no collision or disconnection markers.
    pub fn is_empty(&self) -> bool {
        self.collisions.is_empty() && self.disconnections.is_empty()
    }
}

/// A loaded schematic, selection, active tool and bounded edit history.
#[derive(Debug)]
pub struct SchematicDocument {
    data: SchematicData,
    path: Option<PathBuf>,
    view: BoardView,
    tool: SchematicTool,
    selections: Vec<SchematicSelection>,
    selection_mode: SchematicSelectionMode,
    filter: SelectionFilter,
    select_graphics: bool,
    select_text: bool,
    select_pins: bool,
    select_rule_areas: bool,
    show_directive_labels: bool,
    clipboard: Option<SchematicClipboard>,
    paste_serial: u64,
    line_mode: WireLineMode,
    pending_points: Vec<Point>,
    undo_stack: Vec<SchematicData>,
    redo_stack: Vec<SchematicData>,
    dirty: bool,
    warnings: Vec<String>,
    active_sheet: Uuid,
    sheet_history: Vec<Uuid>,
    sheet_history_index: usize,
    grid_mm: f64,
}

impl SchematicDocument {
    /// Create an empty schematic with one root sheet.
    pub fn empty() -> Self {
        let id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"kaicad-empty-schematic");
        let root = Sheet { id, name: "Root".to_string(), ..Sheet::default() };
        Self::from_data(SchematicData { sheets: vec![root], ..SchematicData::default() })
    }

    /// Build the built-in schematic available from the launcher.
    ///
    /// It exercises every construct the first canvas renders: wires, a
    /// junction, local/global labels, a no-connect, a component placeholder and
    /// a child-sheet symbol.
    pub fn demo() -> Self {
        let root_id = Uuid::from_u128(0x00CA_1CAD_5C01);
        let child_id = Uuid::from_u128(0x00CA_1CAD_5C02);
        let component_id = Uuid::from_u128(0x00CA_1CAD_5C03);
        let mut root = Sheet { id: root_id, name: "Root".to_string(), ..Sheet::default() };
        root.wires = vec![
            Wire {
                id: Uuid::from_u128(0x00CA_1CAD_5C11),
                points: vec![Point::new(30.0, 50.0), Point::new(40.0, 50.0)],
                preserved: Vec::new(),
            },
            Wire {
                id: Uuid::from_u128(0x00CA_1CAD_5C12),
                points: vec![Point::new(40.0, 50.0), Point::new(40.0, 40.0)],
                preserved: Vec::new(),
            },
            Wire {
                id: Uuid::from_u128(0x00CA_1CAD_5C13),
                points: vec![Point::new(40.0, 50.0), Point::new(52.0, 50.0)],
                preserved: Vec::new(),
            },
            Wire {
                id: Uuid::from_u128(0x00CA_1CAD_5C14),
                points: vec![Point::new(62.0, 50.0), Point::new(70.0, 50.0)],
                preserved: Vec::new(),
            },
        ];
        root.junctions = vec![Junction {
            id: Uuid::from_u128(0x00CA_1CAD_5C21),
            position: Point::new(40.0, 50.0),
            preserved: Vec::new(),
        }];
        root.no_connects = vec![NoConnect {
            id: Uuid::from_u128(0x00CA_1CAD_5C22),
            position: Point::new(70.0, 50.0),
            preserved: Vec::new(),
        }];
        root.labels = vec![
            Label {
                id: Uuid::from_u128(0x00CA_1CAD_5C31),
                name: "IN".to_string(),
                label_type: LabelType::Local,
                position: LabelPosition { x: 30.0, y: 50.0, rotation: 0.0 },
                preserved: Vec::new(),
            },
            Label {
                id: Uuid::from_u128(0x00CA_1CAD_5C32),
                name: "GND".to_string(),
                label_type: LabelType::Global,
                position: LabelPosition { x: 40.0, y: 40.0, rotation: 0.0 },
                preserved: Vec::new(),
            },
        ];
        root.components.push(component_id);
        root.children.push(child_id);

        let component = Component {
            id: component_id,
            reference_designator: "R1".to_string(),
            symbol_id: Uuid::new_v5(&Uuid::NAMESPACE_OID, b"Device:R"),
            footprint_id: Uuid::nil(),
            properties: vec![
                ComponentProperty { name: "Reference".to_string(), value: "R1".to_string() },
                ComponentProperty { name: "Value".to_string(), value: "10k".to_string() },
                ComponentProperty { name: "Footprint".to_string(), value: String::new() },
            ],
            // The demo has no imported property nodes to preserve.
            property_placements: Vec::new(),
            placement: ComponentPlacement {
                position: Point::new(57.0, 50.0),
                ..Default::default()
            },
            library_id: "Device:R".to_string(),
            lib_name: String::new(),
            pins: Vec::new(),
            preserved: Vec::new(),
            instance_references: Vec::new(),
        };
        let child = Sheet {
            id: child_id,
            name: "Power".to_string(),
            parent: Some(root_id),
            file_name: "power.kicad_sch".to_string(),
            position: Point::new(90.0, 25.0),
            size: Point::new(25.0, 20.0),
            ..Sheet::default()
        };

        Self::from_data(SchematicData {
            sheets: vec![root, child],
            components: vec![component],
            ..SchematicData::default()
        })
    }

    /// Wrap existing schematic data, discarding any previous path and history.
    pub fn from_data(data: SchematicData) -> Self {
        let active_sheet = data
            .sheets
            .iter()
            .find(|sheet| sheet.parent.is_none())
            .or_else(|| data.sheets.first())
            .map(|sheet| sheet.id)
            .unwrap_or_else(Uuid::nil);
        Self {
            data,
            path: None,
            view: BoardView::default(),
            tool: SchematicTool::Select,
            selections: Vec::new(),
            selection_mode: SchematicSelectionMode::Cursor,
            filter: SelectionFilter::default(),
            select_graphics: true,
            select_text: true,
            select_pins: true,
            select_rule_areas: true,
            show_directive_labels: true,
            clipboard: None,
            paste_serial: 0,
            line_mode: WireLineMode::Free,
            pending_points: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty: false,
            warnings: Vec::new(),
            active_sheet,
            sheet_history: vec![active_sheet],
            sheet_history_index: 0,
            grid_mm: WIRE_GRID,
        }
    }

    /// Current schematic editing grid pitch in millimetres.
    pub fn grid_mm(&self) -> f64 {
        self.grid_mm
    }

    /// Set the schematic editing grid pitch in millimetres.
    ///
    /// The grid is editor state: changing it does not dirty the document or
    /// add an undo entry. Invalid pitches are rejected without a change.
    pub fn set_grid_mm(&mut self, pitch_mm: f64) -> bool {
        if !pitch_mm.is_finite() || pitch_mm <= 0.0 {
            return false;
        }
        self.grid_mm = pitch_mm;
        true
    }

    /// Open a `.kicad_sch` file. On failure the previous document is unchanged.
    pub fn open_path(&mut self, path: impl AsRef<Path>) -> Result<(), DocumentError> {
        let path = path.as_ref();
        match crate::document::load_schematic(path) {
            Ok(loaded) => {
                self.data = loaded.data;
                self.path = Some(path.to_path_buf());
                self.warnings = loaded.warnings;
                self.reset_state();
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// Save the schematic to `path`, creating parent directories.
    pub fn save_path(&mut self, path: impl AsRef<Path>) -> Result<(), DocumentError> {
        let path = path.as_ref();
        crate::document::save_schematic(&self.data, path)?;
        self.path = Some(path.to_path_buf());
        self.dirty = false;
        Ok(())
    }

    /// The current schematic data.
    pub fn data(&self) -> &SchematicData {
        &self.data
    }

    /// Write the current hierarchy to a snapshot path without changing the
    /// document path or dirty flag. Used for autosave and recovery files.
    pub fn save_snapshot(&self, path: impl AsRef<Path>) -> Result<(), DocumentError> {
        crate::document::save_schematic(&self.data, path)
    }

    /// File path when opened or previously saved.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Current 2D zoom and pan.
    pub fn view(&self) -> BoardView {
        self.view.clone()
    }

    /// Whether the schematic has unsaved wire edits.
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// Import warnings retained from the last open.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Last fixed point of the pending wire, if drawing has started.
    pub fn pending_start(&self) -> Option<Point> {
        self.pending_points.last().copied()
    }

    /// Fixed vertices of the uncommitted wire chain, in drawing order.
    ///
    /// These points are preview state only: they do not dirty the document,
    /// create wires or add undo history until [`finish_wire`](Self::finish_wire).
    pub fn pending_points(&self) -> &[Point] {
        &self.pending_points
    }

    /// Whether an edit can be undone.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether an edit can be redone.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Number of snapshots available for undo.
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// The root sheet, if there is one.
    pub fn root_sheet(&self) -> Option<&Sheet> {
        self.root_sheet_index().map(|index| &self.data.sheets[index])
    }

    /// The sheet currently shown and edited.
    pub fn active_sheet(&self) -> Option<&Sheet> {
        self.active_sheet_index().map(|index| &self.data.sheets[index])
    }

    /// Stable ID of the sheet currently shown and edited.
    pub fn active_sheet_id(&self) -> Option<Uuid> {
        self.active_sheet_index().map(|index| self.data.sheets[index].id)
    }

    /// Bus alias definitions stored on the active sheet.
    pub fn active_bus_aliases(&self) -> &[BusAlias] {
        self.active_sheet().map(|sheet| sheet.bus_aliases.as_slice()).unwrap_or(&[])
    }

    /// Replace the active sheet's bus alias definitions as one undoable edit.
    ///
    /// Alias names must be unique, nonempty, at most `LABEL_NAME_MAX_LEN`
    /// characters, and must not contain whitespace, braces or brackets.
    /// Members must be nonempty and at most `LABEL_NAME_MAX_LEN` characters.
    /// Returns `Ok(false)` without an undo entry when nothing changed.
    pub fn set_active_bus_aliases(
        &mut self,
        aliases: &[BusAlias],
    ) -> Result<bool, SchematicEditError> {
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut normalized = Vec::with_capacity(aliases.len());
        let mut names = BTreeSet::new();
        for alias in aliases {
            let name = alias.name.trim();
            if name.is_empty()
                || name.chars().count() > LABEL_NAME_MAX_LEN
                || name.chars().any(|ch| {
                    ch.is_whitespace() || matches!(ch, '{' | '}' | '[' | ']') || ch.is_control()
                })
                || !names.insert(name.to_string())
            {
                return Err(SchematicEditError::InvalidLabelName);
            }
            let mut members = Vec::with_capacity(alias.members.len());
            for member in &alias.members {
                let member = member.trim();
                if member.is_empty()
                    || member.chars().count() > LABEL_NAME_MAX_LEN
                    || member.chars().any(char::is_control)
                {
                    return Err(SchematicEditError::InvalidLabelName);
                }
                members.push(member.to_string());
            }
            normalized.push(BusAlias {
                name: name.to_string(),
                members,
                preserved: alias.preserved.clone(),
            });
        }
        if self.data.sheets[index].bus_aliases == normalized {
            return Ok(false);
        }
        let mut candidate = self.data.clone();
        candidate.sheets[index].bus_aliases = normalized;
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Expand the bus members connected to a bus line on the active sheet.
    ///
    /// The search follows connected bus segments and uses bus alias
    /// definitions from every loaded sheet. If two sheets define the same
    /// alias differently, the first definition in sheet order is used and
    /// ERC reports `bus_definition_conflict`.
    pub fn bus_members_for_bus(&self, bus_id: Uuid) -> Option<Vec<String>> {
        let sheet_id = self.active_sheet_id()?;
        schematic::bus_members_for_bus(&self.data, sheet_id, bus_id)
    }

    /// Switch the active edit sheet and record it in navigation history.
    pub fn set_active_sheet(&mut self, id: Uuid) -> bool {
        if !self.data.sheets.iter().any(|sheet| sheet.id == id) {
            return false;
        }
        if self.active_sheet != id {
            self.sheet_history.truncate(self.sheet_history_index + 1);
            if self.sheet_history.len() >= 64 {
                self.sheet_history.remove(0);
            } else {
                self.sheet_history_index += 1;
            }
            self.sheet_history.push(id);
            self.active_sheet = id;
        }
        self.selections.clear();
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        true
    }

    /// Whether sheet back navigation has an earlier entry.
    pub fn can_navigate_back(&self) -> bool {
        self.sheet_history_index > 0
    }

    /// Whether sheet forward navigation has a later entry.
    pub fn can_navigate_forward(&self) -> bool {
        self.sheet_history_index + 1 < self.sheet_history.len()
    }

    /// Navigate to the previous sheet in history.
    pub fn navigate_back(&mut self) -> bool {
        if !self.can_navigate_back() {
            return false;
        }
        self.sheet_history_index -= 1;
        let id = self.sheet_history[self.sheet_history_index];
        self.show_sheet(id)
    }

    /// Navigate to the next sheet in history.
    pub fn navigate_forward(&mut self) -> bool {
        if !self.can_navigate_forward() {
            return false;
        }
        self.sheet_history_index += 1;
        let id = self.sheet_history[self.sheet_history_index];
        self.show_sheet(id)
    }

    /// Navigate to the parent of the active sheet.
    pub fn navigate_up(&mut self) -> bool {
        let Some(parent) = self.active_sheet().and_then(|sheet| sheet.parent) else {
            return false;
        };
        self.set_active_sheet(parent)
    }

    /// Navigate to the previous sheet in document order without wrapping.
    pub fn navigate_previous_sheet(&mut self) -> bool {
        let Some(index) = self.active_sheet_index() else {
            return false;
        };
        if index == 0 {
            return false;
        }
        let id = self.data.sheets[index - 1].id;
        self.set_active_sheet(id)
    }

    /// Navigate to the next sheet in document order without wrapping.
    pub fn navigate_next_sheet(&mut self) -> bool {
        let Some(index) = self.active_sheet_index() else {
            return false;
        };
        let Some(next) = self.data.sheets.get(index + 1) else {
            return false;
        };
        let id = next.id;
        self.set_active_sheet(id)
    }

    fn show_sheet(&mut self, id: Uuid) -> bool {
        if !self.data.sheets.iter().any(|sheet| sheet.id == id) {
            return false;
        }
        self.active_sheet = id;
        self.selections.clear();
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        true
    }

    /// Sheet chain from root to the active sheet, for breadcrumbs.
    pub fn active_sheet_chain(&self) -> Vec<Uuid> {
        let mut chain = Vec::new();
        let mut current = self.active_sheet_id();
        while let Some(id) = current {
            if chain.contains(&id) {
                break;
            }
            let Some(sheet) = self.data.sheets.iter().find(|sheet| sheet.id == id) else {
                break;
            };
            chain.push(id);
            current = sheet.parent;
        }
        chain.reverse();
        chain
    }

    /// Zoom by `factor` around the current centre.
    pub fn zoom_by(&mut self, factor: f64) -> bool {
        let Some(zoom) = clamped_zoom(self.view.zoom, factor) else {
            return false;
        };
        self.view.zoom = zoom;
        true
    }

    /// Zoom by `factor` around a viewport point, keeping the anchor fixed.
    pub fn zoom_at(&mut self, factor: f64, pixel: [f64; 2], size: [f64; 2]) -> bool {
        let Some(zoom) = clamped_zoom(self.view.zoom, factor) else {
            return false;
        };
        let Some(fit) = SchematicTransform::for_data(&self.data, size[0], size[1]) else {
            return false;
        };
        let Some(current) =
            SchematicTransform::for_view(&self.data, size[0], size[1], self.view.clone())
        else {
            return false;
        };
        let [anchor_x, anchor_y] = current.screen_to_schematic(pixel[0], pixel[1]);
        let scale = fit.scale() * zoom;
        let center = [
            anchor_x - (pixel[0] - size[0] / 2.0) / scale,
            anchor_y - (pixel[1] - size[1] / 2.0) / scale,
        ];
        if !scale.is_finite() || scale <= 0.0 || center.iter().any(|value| !value.is_finite()) {
            return false;
        }
        self.view.center = Some(center);
        self.view.zoom = zoom;
        true
    }

    /// Pan the view by a schematic-space delta in millimetres.
    pub fn pan(&mut self, dx: f64, dy: f64) -> bool {
        if !dx.is_finite() || !dy.is_finite() {
            return false;
        }
        let (page_width, page_height) = self.page_size_mm();
        let center = self.view.center.unwrap_or([page_width / 2.0, page_height / 2.0]);
        let next = [center[0] + dx, center[1] + dy];
        if next.iter().any(|value| !value.is_finite()) {
            return false;
        }
        self.view.center = Some(next);
        true
    }

    /// Restore the fitted view.
    pub fn reset_view(&mut self) {
        self.view = BoardView::default();
    }

    /// Centre the view on a schematic point without changing the zoom.
    pub fn center_on(&mut self, point: Point) -> bool {
        if !point.x.is_finite() || !point.y.is_finite() {
            return false;
        }
        self.view.center = Some([point.x, point.y]);
        true
    }

    /// Active pointer tool.
    pub fn tool(&self) -> SchematicTool {
        self.tool
    }

    /// Switch tools, cancelling an in-progress wire and clearing selection.
    pub fn set_tool(&mut self, tool: SchematicTool) {
        if self.tool == tool {
            return;
        }
        self.tool = tool;
        self.pending_points.clear();
        self.selections.clear();
    }

    /// Primary selected object (the first selected item), if any.
    pub fn selection(&self) -> Option<SchematicSelection> {
        self.selections.first().copied()
    }

    /// All selected objects in selection order.
    pub fn selections(&self) -> &[SchematicSelection] {
        &self.selections
    }

    /// Number of selected schematic objects.
    pub fn selection_count(&self) -> usize {
        self.selections.len()
    }

    /// Primary Select-tool drag behavior on empty canvas.
    pub fn selection_mode(&self) -> SchematicSelectionMode {
        self.selection_mode
    }

    /// Choose between cursor/pan, rectangle and lasso selection drags.
    pub fn set_selection_mode(&mut self, mode: SchematicSelectionMode) {
        self.selection_mode = mode;
    }

    /// Current wire drawing constraint.
    pub fn line_mode(&self) -> WireLineMode {
        self.line_mode
    }

    /// Change the wire drawing constraint used by preview and clicks.
    pub fn set_line_mode(&mut self, mode: WireLineMode) {
        self.line_mode = mode;
    }

    /// Union bounds of the current selection as `[min_x, min_y, max_x, max_y]`.
    pub fn selection_bounds(&self) -> Option<[f64; 4]> {
        let mut bounds: Option<[f64; 4]> = None;
        for selection in &self.selections {
            if let Some([x0, y0, x1, y1]) = self.selection_object_bounds(*selection)
                && [x0, y0, x1, y1].iter().all(|value| value.is_finite())
            {
                bounds = Some(match bounds {
                    None => [x0, y0, x1, y1],
                    Some(current) => [
                        current[0].min(x0),
                        current[1].min(y0),
                        current[2].max(x1),
                        current[3].max(y1),
                    ],
                });
            }
        }
        bounds
    }

    /// Bounds of one selected object in schematic millimetres.
    fn selection_object_bounds(&self, selection: SchematicSelection) -> Option<[f64; 4]> {
        match selection {
            SchematicSelection::Component(id) => {
                let component = self.data.components.iter().find(|item| item.id == id)?;
                let symbol = resolve_schematic_symbol(&self.data, component);
                component_bounds(component, symbol).or_else(|| {
                    let position = component.placement.position;
                    Some([position.x, position.y, position.x, position.y])
                })
            }
            SchematicSelection::Pin(component_id, index) => {
                let component = self.data.components.iter().find(|item| item.id == component_id)?;
                let symbol = resolve_schematic_symbol(&self.data, component)?;
                let pin = symbol.pins.get(index)?;
                let position = component.placement.pin_connection(pin)?;
                Some([position.x, position.y, position.x, position.y])
            }
            SchematicSelection::Wire(id) => {
                let wire = self.active_sheet()?.wires.iter().find(|wire| wire.id == id)?;
                points_bounds(&wire.points)
            }
            SchematicSelection::Bus(id) => {
                let bus = self.active_sheet()?.buses.iter().find(|bus| bus.id == id)?;
                points_bounds(&bus.points)
            }
            SchematicSelection::BusEntry(id) => {
                let entry = self.active_sheet()?.bus_entries.iter().find(|entry| entry.id == id)?;
                let end = entry.end();
                Some([
                    entry.position.x.min(end.x),
                    entry.position.y.min(end.y),
                    entry.position.x.max(end.x),
                    entry.position.y.max(end.y),
                ])
            }
            SchematicSelection::SheetGraphic(id) => self
                .active_sheet()?
                .graphics
                .iter()
                .find(|item| item.id() == id)
                .and_then(sheet_graphic_bounds),
            SchematicSelection::Junction(id) => {
                let position =
                    self.active_sheet()?.junctions.iter().find(|item| item.id == id)?.position;
                Some([position.x, position.y, position.x, position.y])
            }
            SchematicSelection::NoConnect(id) => {
                let position =
                    self.active_sheet()?.no_connects.iter().find(|item| item.id == id)?.position;
                Some([position.x, position.y, position.x, position.y])
            }
            SchematicSelection::Label(id) => {
                let position =
                    self.active_sheet()?.labels.iter().find(|item| item.id == id)?.position;
                Some([position.x, position.y, position.x, position.y])
            }
            SchematicSelection::DirectiveLabel(id) => {
                let position = self
                    .active_sheet()?
                    .directive_labels
                    .iter()
                    .find(|item| item.id == id)?
                    .position;
                Some([position.x, position.y, position.x, position.y])
            }
            SchematicSelection::RuleArea(id) => {
                let area = self.active_sheet()?.rule_areas.iter().find(|item| item.id == id)?;
                points_bounds(&area.points)
            }
        }
    }

    /// Center the view on the current selection without changing zoom.
    pub fn center_on_selection(&mut self) -> bool {
        let Some([min_x, min_y, max_x, max_y]) = self.selection_bounds() else {
            return false;
        };
        let center = [(min_x + max_x) / 2.0, (min_y + max_y) / 2.0];
        if center.iter().any(|value| !value.is_finite()) {
            return false;
        }
        self.view.center = Some(center);
        true
    }

    /// Center and zoom the view so the current selection fills the page view.
    pub fn zoom_to_selection(&mut self) -> bool {
        let Some([min_x, min_y, max_x, max_y]) = self.selection_bounds() else {
            return false;
        };
        let padding = 2.54;
        let width = (max_x - min_x + padding * 2.0).max(10.16);
        let height = (max_y - min_y + padding * 2.0).max(10.16);
        let (page_width, page_height) = self.page_size_mm();
        let zoom = ((page_width * 0.7 / width).min(page_height * 0.7 / height))
            .clamp(MIN_SCHEMATIC_ZOOM, MAX_SCHEMATIC_ZOOM);
        let center = [(min_x + max_x) / 2.0, (min_y + max_y) / 2.0];
        if !zoom.is_finite() || zoom <= 0.0 || center.iter().any(|value| !value.is_finite()) {
            return false;
        }
        self.view.center = Some(center);
        self.view.zoom = zoom;
        true
    }

    /// Select a placed component by stable ID without changing document data.
    pub fn select_component(&mut self, id: Uuid) -> bool {
        if !self.data.components.iter().any(|component| component.id == id) {
            return false;
        }
        if let Some(sheet_id) = self.sheet_of_component(id)
            && Some(sheet_id) != self.active_sheet_id()
        {
            self.set_active_sheet(sheet_id);
        }
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        self.selections = vec![SchematicSelection::Component(id)];
        true
    }

    /// Clear selection without editing the schematic or switching tools.
    pub fn clear_selection(&mut self) {
        self.selections.clear();
    }

    /// Current Select-tool object filter.
    pub fn selection_filter(&self) -> SelectionFilter {
        self.filter
    }

    /// Replace the Select-tool object filter without changing the document.
    pub fn set_selection_filter(&mut self, filter: SelectionFilter) {
        self.filter = filter;
    }

    /// Set the app-local sheet-graphic and text selection flags.
    ///
    /// The public [`SelectionFilter`] keeps its existing fields. Buses and
    /// bus entries follow its `wires` flag; these flags gate non-electrical
    /// sheet graphics and text notes.
    pub(crate) fn set_graphic_selection_filter(&mut self, graphics: bool, text: bool) {
        self.select_graphics = graphics;
        self.select_text = text;
    }

    /// Current app-local sheet-graphic and text selection flags.
    pub(crate) fn graphic_selection_filter(&self) -> (bool, bool) {
        (self.select_graphics, self.select_text)
    }

    /// Set the app-local rule-area selection flag.
    pub(crate) fn set_rule_area_selection_filter(&mut self, enabled: bool) {
        self.select_rule_areas = enabled;
    }

    /// Current app-local rule-area selection flag.
    pub(crate) fn rule_area_selection_filter(&self) -> bool {
        self.select_rule_areas
    }

    /// Set the app-local pin selection flag.
    pub(crate) fn set_pin_selection_filter(&mut self, enabled: bool) {
        self.select_pins = enabled;
    }

    /// Current app-local pin selection flag.
    pub(crate) fn pin_selection_filter(&self) -> bool {
        self.select_pins
    }

    /// Whether directive labels are shown and selectable.
    pub fn show_directive_labels(&self) -> bool {
        self.show_directive_labels
    }

    /// Show or hide directive labels and directive-only rule areas.
    ///
    /// This is view state: it does not edit the document or add history.
    pub fn set_show_directive_labels(&mut self, shown: bool) {
        self.show_directive_labels = shown;
        if !shown {
            self.selections
                .retain(|selection| !matches!(selection, SchematicSelection::DirectiveLabel(_)));
        }
    }

    /// Place the visible fields of every selected symbol around its body.
    ///
    /// This is a deterministic subset of KiCad's autoplacer: it chooses the
    /// first pin-free side in KiCad's preference order and stacks the visible
    /// fields next to that side on the current schematic grid. One undo step
    /// covers all selected symbols.
    pub fn autoplace_selected_fields(&mut self) -> Result<bool, SchematicEditError> {
        let selected: Vec<Uuid> = self
            .selections
            .iter()
            .filter_map(|selection| match *selection {
                SchematicSelection::Component(id) => Some(id),
                _ => None,
            })
            .collect();
        if selected.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        let mut candidate = self.data.clone();
        let mut changed = false;
        for id in selected {
            let index = candidate
                .components
                .iter()
                .position(|component| component.id == id)
                .ok_or(SchematicEditError::MissingComponent)?;
            let (bounds, pin_sides) = {
                let component = &candidate.components[index];
                let symbol = resolve_schematic_symbol(&candidate, component);
                let Some(bounds) = component_bounds(component, symbol) else {
                    return Err(SchematicEditError::InvalidComponentPlacement);
                };
                // Left, right, top and bottom pin counts.
                let mut pins = [0usize; 4];
                if let Some(symbol) = symbol {
                    for pin in &symbol.pins {
                        if !symbol_pin_applies(pin, component) {
                            continue;
                        }
                        if pin.position.x < 0.0 {
                            pins[0] += 1;
                        } else if pin.position.x > 0.0 {
                            pins[1] += 1;
                        } else if pin.position.y < 0.0 {
                            pins[2] += 1;
                        } else if pin.position.y > 0.0 {
                            pins[3] += 1;
                        }
                    }
                }
                (bounds, pins)
            };
            // KiCad's preferred side order: right, top, left, bottom.
            let side = [1usize, 2, 0, 3]
                .into_iter()
                .find(|side| pin_sides[*side] == 0)
                .unwrap_or_else(|| {
                    [1usize, 2, 0, 3].into_iter().min_by_key(|side| pin_sides[*side]).unwrap_or(1)
                });
            let [x0, y0, x1, y1] = bounds;
            let center_x = (x0 + x1) / 2.0;
            let center_y = (y0 + y1) / 2.0;
            let component = &mut candidate.components[index];
            let visible_fields: Vec<String> = component
                .properties
                .iter()
                .filter(|property| {
                    component
                        .property_placements
                        .iter()
                        .find(|placement| placement.name == property.name)
                        .is_none_or(|placement| placement.visible)
                })
                .map(|property| property.name.clone())
                .collect();
            let count = visible_fields.len();
            let spacing = self.grid_mm;
            for (order, name) in visible_fields.iter().enumerate() {
                let stack_offset = (order as f64 - (count as f64 - 1.0) / 2.0) * spacing;
                let aligned_x = (center_x / spacing).round() * spacing;
                let aligned_y = (center_y / spacing).round() * spacing;
                let (x, y, justify_left, justify_right) = match side {
                    0 => (x0 - spacing, aligned_y + stack_offset, true, false),
                    1 => (x1 + spacing, aligned_y + stack_offset, false, true),
                    2 => (aligned_x, y0 - spacing * (count as f64 - order as f64), false, false),
                    _ => (aligned_x, y1 + spacing * (order as f64 + 1.0), false, false),
                };
                let position = Point::new(x, y);
                if let Some(placement) = component
                    .property_placements
                    .iter_mut()
                    .find(|placement| placement.name == *name)
                {
                    if placement.position != position
                        || placement.rotation != 0.0
                        || placement.justify_left != justify_left
                        || placement.justify_right != justify_right
                    {
                        placement.position = position;
                        placement.rotation = 0.0;
                        placement.justify_left = justify_left;
                        placement.justify_right = justify_right;
                        placement.justify_top = false;
                        placement.justify_bottom = false;
                        changed = true;
                    }
                } else {
                    component.property_placements.push(
                        core::component::ComponentPropertyPlacement {
                            name: name.clone(),
                            position,
                            rotation: 0.0,
                            justify_left,
                            justify_right,
                            ..Default::default()
                        },
                    );
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Select a label by stable ID on any loaded sheet.
    ///
    /// If the label is on another sheet, that sheet becomes active first.
    /// Document data, path and edit history do not change.
    pub fn select_label(&mut self, id: Uuid) -> bool {
        let Some(sheet_id) = self
            .data
            .sheets
            .iter()
            .find(|sheet| sheet.labels.iter().any(|label| label.id == id))
            .map(|sheet| sheet.id)
        else {
            return false;
        };
        if Some(sheet_id) != self.active_sheet_id() {
            self.set_active_sheet(sheet_id);
        }
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        self.selections = vec![SchematicSelection::Label(id)];
        true
    }

    /// The currently selected label on the active sheet.
    pub fn selected_label(&self) -> Option<&Label> {
        let SchematicSelection::Label(id) = self.selection()? else {
            return None;
        };
        self.active_sheet()?.labels.iter().find(|label| label.id == id)
    }

    /// Select a directive label on the active sheet by stable ID.
    pub fn select_directive_label(&mut self, id: Uuid) -> bool {
        if !self
            .active_sheet()
            .is_some_and(|sheet| sheet.directive_labels.iter().any(|label| label.id == id))
        {
            return false;
        }
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        self.selections = vec![SchematicSelection::DirectiveLabel(id)];
        true
    }

    /// The selected directive label on the active sheet.
    pub fn selected_directive_label(&self) -> Option<&DirectiveLabel> {
        let SchematicSelection::DirectiveLabel(id) = self.selection()? else {
            return None;
        };
        self.active_sheet()?.directive_labels.iter().find(|label| label.id == id)
    }

    /// Edit the selected directive label's net and component classes.
    ///
    /// `None` leaves a class unchanged; an empty string clears it. Names are
    /// trimmed, limited to `LABEL_NAME_MAX_LEN` characters and cannot contain
    /// control characters. Returns `Ok(false)` when nothing changed.
    pub fn set_selected_directive_classes(
        &mut self,
        net_class: Option<&str>,
        component_class: Option<&str>,
    ) -> Result<bool, SchematicEditError> {
        let normalize = |value: &str| -> Result<String, SchematicEditError> {
            let value = value.trim();
            if value.chars().count() > LABEL_NAME_MAX_LEN || value.chars().any(char::is_control) {
                return Err(SchematicEditError::InvalidLabelName);
            }
            Ok(value.to_string())
        };
        let net_class = net_class.map(normalize).transpose()?;
        let component_class = component_class.map(normalize).transpose()?;
        let Some(SchematicSelection::DirectiveLabel(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let Some(label) =
            candidate.sheets[index].directive_labels.iter_mut().find(|label| label.id == id)
        else {
            return Err(SchematicEditError::NoSelection);
        };
        let mut changed = false;
        if let Some(value) = net_class
            && label.net_class() != value
        {
            label.set_net_class(&value);
            changed = true;
        }
        if let Some(value) = component_class
            && label.component_class() != value
        {
            label.set_component_class(&value);
            changed = true;
        }
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Select a rule area on the active sheet by stable ID.
    pub fn select_rule_area(&mut self, id: Uuid) -> bool {
        if !self
            .active_sheet()
            .is_some_and(|sheet| sheet.rule_areas.iter().any(|area| area.id == id))
        {
            return false;
        }
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        self.selections = vec![SchematicSelection::RuleArea(id)];
        true
    }

    /// The selected rule area on the active sheet.
    pub fn selected_rule_area(&self) -> Option<&RuleArea> {
        let SchematicSelection::RuleArea(id) = self.selection()? else {
            return None;
        };
        self.active_sheet()?.rule_areas.iter().find(|area| area.id == id)
    }

    /// Edit the selected rule area's symbol attributes and stroke width.
    ///
    /// `None` leaves a value unchanged. Returns `Ok(false)` when nothing changed.
    pub fn set_selected_rule_area_attributes(
        &mut self,
        exclude_from_sim: Option<bool>,
        in_bom: Option<bool>,
        on_board: Option<bool>,
        dnp: Option<bool>,
        width: Option<f64>,
    ) -> Result<bool, SchematicEditError> {
        if width.is_some_and(|value| !value.is_finite() || value < 0.0) {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(SchematicSelection::RuleArea(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let Some(area) = candidate.sheets[index].rule_areas.iter_mut().find(|area| area.id == id)
        else {
            return Err(SchematicEditError::NoSelection);
        };
        let mut changed = false;
        if let Some(value) = exclude_from_sim
            && area.exclude_from_sim != value
        {
            area.exclude_from_sim = value;
            changed = true;
        }
        if let Some(value) = in_bom
            && area.in_bom != value
        {
            area.in_bom = value;
            changed = true;
        }
        if let Some(value) = on_board
            && area.on_board != value
        {
            area.on_board = value;
            changed = true;
        }
        if let Some(value) = dnp
            && area.dnp != value
        {
            area.dnp = value;
            changed = true;
        }
        if let Some(value) = width
            && area.width != value
        {
            area.width = value;
            changed = true;
        }
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Rename the selected label as one undoable edit.
    pub fn set_selected_label_name(&mut self, name: &str) -> Result<bool, SchematicEditError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > LABEL_NAME_MAX_LEN {
            return Err(SchematicEditError::InvalidLabelName);
        }
        let Some(SchematicSelection::Label(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let Some(label) = candidate.sheets[index].labels.iter_mut().find(|label| label.id == id)
        else {
            return Err(SchematicEditError::MissingComponent);
        };
        if label.name == name {
            return Ok(false);
        }
        label.name = name.to_string();
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Set the selected label orientation as one undoable edit.
    pub fn set_selected_label_rotation(
        &mut self,
        rotation: f64,
    ) -> Result<bool, SchematicEditError> {
        if !rotation.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        let rotation = rotation.rem_euclid(360.0);
        let Some(SchematicSelection::Label(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let Some(label) = candidate.sheets[index].labels.iter_mut().find(|label| label.id == id)
        else {
            return Err(SchematicEditError::MissingLabel);
        };
        if label.position.rotation == rotation {
            return Ok(false);
        }
        label.position.rotation = rotation;
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Find components and labels whose names or fields contain `query`.
    ///
    /// Uses case-insensitive substring matching on every loaded sheet. An
    /// empty query lists every component and label in document order. For
    /// control over case, whole words, wildcards, regular expressions or
    /// cross-sheet search, use [`Self::search_with_options`].
    pub fn search(&self, query: &str) -> Vec<SchematicSearchHit> {
        self.search_with_options(query, SchematicSearchOptions::default()).unwrap_or_default()
    }

    /// Find components and labels with explicit matching options.
    ///
    /// Invalid regular expressions return
    /// [`SchematicEditError::InvalidSearchPattern`]. Component matches include
    /// all symbol fields, including hidden ones. Label matches include local,
    /// global, hierarchical and power labels on every loaded sheet when
    /// `options.cross_sheets` is set; otherwise only the active sheet is
    /// searched.
    pub fn search_with_options(
        &self,
        query: &str,
        options: SchematicSearchOptions,
    ) -> Result<Vec<SchematicSearchHit>, SchematicEditError> {
        let matcher = SearchMatcher::new(query.trim(), options)?;
        let active = self.active_sheet_id();
        let mut hits = Vec::new();
        for component in &self.data.components {
            let value = component
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .map(|property| property.value.as_str())
                .unwrap_or_default();
            let mut searchable =
                format!("{}\n{}\n", component.reference_designator, component.library_id);
            for property in &component.properties {
                searchable.push_str(&property.name);
                searchable.push(' ');
                searchable.push_str(&property.value);
                searchable.push('\n');
            }
            if matcher.matches(&searchable) {
                let description = if value.is_empty() {
                    format!("Symbol {} ({})", component.reference_designator, component.library_id)
                } else {
                    format!(
                        "Symbol {} = {} ({})",
                        component.reference_designator, value, component.library_id
                    )
                };
                let sheet = self.sheet_of_component(component.id).unwrap_or_else(|| {
                    active.unwrap_or_else(|| {
                        self.data.sheets.first().map(|sheet| sheet.id).unwrap_or_else(Uuid::nil)
                    })
                });
                let description = if Some(sheet) != active {
                    match self.data.sheets.iter().find(|item| item.id == sheet) {
                        Some(item) => format!("{description} [{}]", item.name),
                        None => description,
                    }
                } else {
                    description
                };
                hits.push(SchematicSearchHit {
                    id: component.id,
                    kind: SchematicSearchKind::Component,
                    sheet,
                    description,
                });
            }
        }
        for sheet in &self.data.sheets {
            if !options.cross_sheets && Some(sheet.id) != active {
                continue;
            }
            for label in &sheet.labels {
                if matcher.matches(&label.name) {
                    let kind = match label.label_type {
                        LabelType::Local => "local",
                        LabelType::Global => "global",
                        LabelType::Hierarchical => "hierarchical",
                        LabelType::Power => "power",
                    };
                    let description = if options.cross_sheets || Some(sheet.id) != active {
                        format!("Label {} ({kind}, sheet {})", label.name, sheet.name)
                    } else {
                        format!("Label {} ({kind})", label.name)
                    };
                    hits.push(SchematicSearchHit {
                        id: label.id,
                        kind: SchematicSearchKind::Label,
                        sheet: sheet.id,
                        description,
                    });
                }
            }
        }
        Ok(hits)
    }

    /// Title block and paper size of the active sheet's schematic file.
    pub fn title_block(&self) -> kicad_parser::SchematicTitleBlock {
        kicad_parser::read_title_block(active_source(&self.data, self.active_sheet))
    }

    /// Update the active sheet's paper size and title block as one undoable edit.
    ///
    /// Unknown paper names fail atomically with
    /// [`SchematicEditError::InvalidPageSettings`]. Unchanged settings add no
    /// history and return `false`. Comments and other title-block fields load
    /// from the current data, so the caller can change only the fields it edits.
    pub fn set_title_block(
        &mut self,
        block: &kicad_parser::SchematicTitleBlock,
    ) -> Result<bool, SchematicEditError> {
        if kicad_parser::paper_size_mm(&block.paper, block.portrait).is_none() {
            return Err(SchematicEditError::InvalidPageSettings);
        }
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        if self.title_block() == *block {
            return Ok(false);
        }
        let mut candidate = self.data.clone();
        let source = active_source_mut(&mut candidate, self.active_sheet);
        kicad_parser::write_title_block(source, block)
            .map_err(|_| SchematicEditError::InvalidPageSettings)?;
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Active sheet page size `(width, height)` in millimetres.
    pub fn page_size_mm(&self) -> (f64, f64) {
        let block = self.title_block();
        kicad_parser::paper_size_mm(&block.paper, block.portrait)
            .unwrap_or((SCHEMATIC_PAGE_WIDTH, SCHEMATIC_PAGE_HEIGHT))
    }

    /// Primary selected placed component, if the selection is still valid.
    pub fn selected_component(&self) -> Option<&Component> {
        let Some(SchematicSelection::Component(id)) = self.selection() else {
            return None;
        };
        self.data.components.iter().find(|component| component.id == id)
    }

    /// Current state of an attribute across all selected components.
    ///
    /// Returns `Some(true)` when every selected component has the exclusion,
    /// `Some(false)` when one or more do not, and `None` when no component is
    /// selected.
    pub(crate) fn selected_component_attribute(
        &self,
        attribute: ComponentAttribute,
    ) -> Option<bool> {
        let mut found = false;
        let mut all_excluded = true;
        for selection in &self.selections {
            let SchematicSelection::Component(id) = *selection else {
                continue;
            };
            let Some(component) = self.data.components.iter().find(|item| item.id == id) else {
                continue;
            };
            found = true;
            if !attribute.excluded(component) {
                all_excluded = false;
            }
        }
        found.then_some(all_excluded)
    }

    /// Set or clear a component attribute on every selected component.
    ///
    /// The flags are stored in the preserved KiCad `symbol` nodes and stay
    /// visible on export. The change is one undoable edit.
    pub(crate) fn set_selected_components_attribute(
        &mut self,
        attribute: ComponentAttribute,
        excluded: bool,
    ) -> Result<usize, SchematicEditError> {
        let mut ids: Vec<Uuid> = Vec::new();
        for selection in &self.selections {
            if let SchematicSelection::Component(id) = *selection
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        for id in &ids {
            if !self.data.components.iter().any(|component| component.id == *id) {
                return Err(SchematicEditError::MissingComponent);
            }
        }
        let mut candidate = self.data.clone();
        let mut changed = 0usize;
        for id in ids {
            let component = candidate
                .components
                .iter_mut()
                .find(|component| component.id == id)
                .ok_or(SchematicEditError::MissingComponent)?;
            if attribute.excluded(component) == excluded {
                continue;
            }
            let source = attribute.node_source(excluded);
            if let Some(node) =
                component.preserved.iter_mut().find(|node| node.head == attribute.token())
            {
                node.source = source;
            } else {
                component
                    .preserved
                    .push(PreservedNode { head: attribute.token().to_string(), source });
            }
            changed += 1;
        }
        if changed > 0 {
            self.commit_candidate(candidate);
        }
        Ok(changed)
    }

    /// Select the visible component body or nearest root-sheet wire at a point.
    ///
    /// `tolerance` is in schematic millimetres. Components with a resolved
    /// symbol use parsed body/pin geometry; unresolved symbols use the
    /// placeholder bounds. Components take priority over wires. Invalid input
    /// leaves the existing selection untouched. This is not pin snapping.
    pub fn select_at(&mut self, point: Point, tolerance: f64) -> Option<SchematicSelection> {
        if !point.x.is_finite() || !point.y.is_finite() || !tolerance.is_finite() || tolerance < 0.0
        {
            return self.selection();
        }
        let selection = self.hit_test(point, tolerance);
        self.pending_points.clear();
        self.selections =
            selection.map(|hit| self.expanded_group_selection(hit)).unwrap_or_default();
        selection
    }

    /// Expand one selected object to include every member of its group.
    fn expanded_group_selection(&self, hit: SchematicSelection) -> Vec<SchematicSelection> {
        let Some(root) = self.active_sheet() else {
            return vec![hit];
        };
        let member = selection_member_id(hit);
        let Some(group) = root.groups.iter().find(|group| group.members.contains(&member)) else {
            return vec![hit];
        };
        let mut selections = Vec::new();
        for id in &group.members {
            let selection = if self.data.components.iter().any(|component| component.id == *id) {
                Some(SchematicSelection::Component(*id))
            } else if root.wires.iter().any(|wire| wire.id == *id) {
                Some(SchematicSelection::Wire(*id))
            } else if root.buses.iter().any(|bus| bus.id == *id) {
                Some(SchematicSelection::Bus(*id))
            } else if root.bus_entries.iter().any(|entry| entry.id == *id) {
                Some(SchematicSelection::BusEntry(*id))
            } else if root.graphics.iter().any(|graphic| graphic.id() == *id) {
                Some(SchematicSelection::SheetGraphic(*id))
            } else if root.junctions.iter().any(|junction| junction.id == *id) {
                Some(SchematicSelection::Junction(*id))
            } else if root.no_connects.iter().any(|no_connect| no_connect.id == *id) {
                Some(SchematicSelection::NoConnect(*id))
            } else if root.labels.iter().any(|label| label.id == *id) {
                Some(SchematicSelection::Label(*id))
            } else if root.directive_labels.iter().any(|label| label.id == *id) {
                Some(SchematicSelection::DirectiveLabel(*id))
            } else if root.rule_areas.iter().any(|area| area.id == *id) {
                Some(SchematicSelection::RuleArea(*id))
            } else {
                None
            };
            if let Some(selection) = selection
                && !selections.contains(&selection)
            {
                selections.push(selection);
            }
        }
        if selections.is_empty() { vec![hit] } else { selections }
    }

    /// Add or remove the object under `point` from the current selection.
    ///
    /// This is the Select-tool Shift/Ctrl click path. Clicking empty canvas
    /// keeps the selection unchanged. Invalid input returns `None` without
    /// changing selection or history.
    pub fn select_at_additive(
        &mut self,
        point: Point,
        tolerance: f64,
    ) -> Option<SchematicSelection> {
        if !point.x.is_finite() || !point.y.is_finite() || !tolerance.is_finite() || tolerance < 0.0
        {
            return None;
        }
        let hit = self.hit_test(point, tolerance);
        self.pending_points.clear();
        if let Some(selection) = hit {
            self.tool = SchematicTool::Select;
            let members = self.expanded_group_selection(selection);
            if members.iter().any(|member| self.selections.contains(member)) {
                self.selections.retain(|item| !members.contains(item));
            } else {
                for member in members {
                    if !self.selections.contains(&member) {
                        self.selections.push(member);
                    }
                }
            }
        }
        hit
    }

    /// Select every object type allowed by the current selection filter.
    ///
    /// Returns the number of selected objects. Components come first, then
    /// wires, buses, bus entries, junctions, no-connects, labels and sheet
    /// graphics in document order.
    pub fn select_all(&mut self) -> usize {
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        let mut selections = Vec::new();
        let active_id = self.active_sheet_id();
        if self.filter.components {
            selections.extend(
                self.data
                    .components
                    .iter()
                    .filter(|component| self.sheet_of_component(component.id) == active_id)
                    .map(|c| SchematicSelection::Component(c.id)),
            );
        }
        if let Some(root) = self.active_sheet() {
            if self.filter.wires {
                selections.extend(root.wires.iter().map(|w| SchematicSelection::Wire(w.id)));
                selections.extend(root.buses.iter().map(|b| SchematicSelection::Bus(b.id)));
                selections
                    .extend(root.bus_entries.iter().map(|e| SchematicSelection::BusEntry(e.id)));
            }
            if self.filter.junctions {
                selections
                    .extend(root.junctions.iter().map(|j| SchematicSelection::Junction(j.id)));
            }
            if self.filter.no_connects {
                selections
                    .extend(root.no_connects.iter().map(|n| SchematicSelection::NoConnect(n.id)));
            }
            if self.filter.labels {
                selections.extend(root.labels.iter().map(|l| SchematicSelection::Label(l.id)));
                if self.show_directive_labels {
                    selections.extend(
                        root.directive_labels
                            .iter()
                            .map(|l| SchematicSelection::DirectiveLabel(l.id)),
                    );
                }
            }
            selections.extend(
                root.graphics
                    .iter()
                    .filter(|g| self.graphic_filter_allows(g))
                    .map(|g| SchematicSelection::SheetGraphic(g.id())),
            );
            if self.select_rule_areas {
                selections.extend(
                    root.rule_areas
                        .iter()
                        .filter(|area| {
                            self.show_directive_labels || !area.is_directive_label_only()
                        })
                        .map(|area| SchematicSelection::RuleArea(area.id)),
                );
            }
        }
        self.selections = selections;
        self.selections.len()
    }

    fn graphic_filter_allows(&self, graphic: &SheetGraphic) -> bool {
        match graphic {
            SheetGraphic::Text { .. } | SheetGraphic::TextBox { .. } => self.select_text,
            _ => self.select_graphics,
        }
    }

    /// Select objects fully enclosed by a schematic-space rectangle.
    ///
    /// Corners may be given in any order. The selection filter is respected
    /// and replaces the current selection. Invalid input returns zero and
    /// leaves the selection unchanged.
    pub fn select_in_rect(&mut self, first: Point, second: Point) -> usize {
        if !first.x.is_finite()
            || !first.y.is_finite()
            || !second.x.is_finite()
            || !second.y.is_finite()
        {
            return 0;
        }
        let min_x = first.x.min(second.x);
        let max_x = first.x.max(second.x);
        let min_y = first.y.min(second.y);
        let max_y = first.y.max(second.y);
        let inside = |point: &Point| {
            point.x >= min_x && point.x <= max_x && point.y >= min_y && point.y <= max_y
        };
        let mut selections = Vec::new();
        let active_id = self.active_sheet_id();
        if self.filter.components {
            for component in &self.data.components {
                if self.sheet_of_component(component.id) != active_id {
                    continue;
                }
                let symbol = resolve_schematic_symbol(&self.data, component);
                let bounds = component_bounds(component, symbol);
                if bounds.is_some_and(|[x0, y0, x1, y1]| {
                    x0 >= min_x && x1 <= max_x && y0 >= min_y && y1 <= max_y
                }) {
                    selections.push(SchematicSelection::Component(component.id));
                }
            }
        }
        if let Some(root) = self.active_sheet() {
            if self.filter.wires {
                for wire in &root.wires {
                    if !wire.points.is_empty() && wire.points.iter().all(inside) {
                        selections.push(SchematicSelection::Wire(wire.id));
                    }
                }
                for bus in &root.buses {
                    if !bus.points.is_empty() && bus.points.iter().all(inside) {
                        selections.push(SchematicSelection::Bus(bus.id));
                    }
                }
                for entry in &root.bus_entries {
                    if inside(&entry.position) && inside(&entry.end()) {
                        selections.push(SchematicSelection::BusEntry(entry.id));
                    }
                }
            }
            if self.filter.junctions {
                for junction in &root.junctions {
                    if inside(&junction.position) {
                        selections.push(SchematicSelection::Junction(junction.id));
                    }
                }
            }
            if self.filter.no_connects {
                for no_connect in &root.no_connects {
                    if inside(&no_connect.position) {
                        selections.push(SchematicSelection::NoConnect(no_connect.id));
                    }
                }
            }
            if self.filter.labels {
                for label in &root.labels {
                    if inside(&Point::new(label.position.x, label.position.y)) {
                        selections.push(SchematicSelection::Label(label.id));
                    }
                }
                if self.show_directive_labels {
                    for label in &root.directive_labels {
                        if inside(&label.position) {
                            selections.push(SchematicSelection::DirectiveLabel(label.id));
                        }
                    }
                }
            }
            if self.select_rule_areas {
                for area in &root.rule_areas {
                    if !self.show_directive_labels && area.is_directive_label_only() {
                        continue;
                    }
                    if !area.points.is_empty() && area.points.iter().all(inside) {
                        selections.push(SchematicSelection::RuleArea(area.id));
                    }
                }
            }
            for graphic in &root.graphics {
                if !self.graphic_filter_allows(graphic) {
                    continue;
                }
                if sheet_graphic_bounds(graphic).is_some_and(|[x0, y0, x1, y1]| {
                    x0 >= min_x && x1 <= max_x && y0 >= min_y && y1 <= max_y
                }) {
                    selections.push(SchematicSelection::SheetGraphic(graphic.id()));
                }
            }
        }
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        self.selections = selections;
        self.selections.len()
    }

    /// Select objects fully enclosed by a schematic-space lasso polygon.
    ///
    /// The polygon closes automatically and needs at least three finite
    /// vertices. Objects need all defining points and bounding-box corners
    /// inside the polygon. The selection filter is respected and replaces the
    /// current selection. Invalid input returns zero and leaves the selection
    /// unchanged.
    pub fn select_in_polygon(&mut self, polygon: &[Point]) -> usize {
        if polygon.len() < 3
            || polygon.iter().any(|point| !point.x.is_finite() || !point.y.is_finite())
        {
            return 0;
        }
        let inside = |point: &Point| point_in_polygon(*point, polygon);
        let bounds_inside = |[x0, y0, x1, y1]: [f64; 4]| {
            [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)]
                .iter()
                .all(|corner| point_in_polygon(*corner, polygon))
        };
        let mut selections = Vec::new();
        let active_id = self.active_sheet_id();
        if self.filter.components {
            for component in &self.data.components {
                if self.sheet_of_component(component.id) != active_id {
                    continue;
                }
                let symbol = resolve_schematic_symbol(&self.data, component);
                let bounds = component_bounds(component, symbol);
                if bounds.is_some_and(bounds_inside) {
                    selections.push(SchematicSelection::Component(component.id));
                }
            }
        }
        if let Some(root) = self.active_sheet() {
            if self.filter.wires {
                for wire in &root.wires {
                    if !wire.points.is_empty() && wire.points.iter().all(inside) {
                        selections.push(SchematicSelection::Wire(wire.id));
                    }
                }
                for bus in &root.buses {
                    if !bus.points.is_empty() && bus.points.iter().all(inside) {
                        selections.push(SchematicSelection::Bus(bus.id));
                    }
                }
                for entry in &root.bus_entries {
                    if inside(&entry.position) && inside(&entry.end()) {
                        selections.push(SchematicSelection::BusEntry(entry.id));
                    }
                }
            }
            if self.filter.junctions {
                for junction in &root.junctions {
                    if inside(&junction.position) {
                        selections.push(SchematicSelection::Junction(junction.id));
                    }
                }
            }
            if self.filter.no_connects {
                for no_connect in &root.no_connects {
                    if inside(&no_connect.position) {
                        selections.push(SchematicSelection::NoConnect(no_connect.id));
                    }
                }
            }
            if self.filter.labels {
                for label in &root.labels {
                    if inside(&Point::new(label.position.x, label.position.y)) {
                        selections.push(SchematicSelection::Label(label.id));
                    }
                }
                if self.show_directive_labels {
                    for label in &root.directive_labels {
                        if inside(&label.position) {
                            selections.push(SchematicSelection::DirectiveLabel(label.id));
                        }
                    }
                }
            }
            if self.select_rule_areas {
                for area in &root.rule_areas {
                    if !self.show_directive_labels && area.is_directive_label_only() {
                        continue;
                    }
                    if !area.points.is_empty() && area.points.iter().all(inside) {
                        selections.push(SchematicSelection::RuleArea(area.id));
                    }
                }
            }
            for graphic in &root.graphics {
                if !self.graphic_filter_allows(graphic) {
                    continue;
                }
                if sheet_graphic_bounds(graphic).is_some_and(bounds_inside) {
                    selections.push(SchematicSelection::SheetGraphic(graphic.id()));
                }
            }
        }
        self.pending_points.clear();
        self.tool = SchematicTool::Select;
        self.selections = selections;
        self.selections.len()
    }

    /// Check whether `selection` still exists and its geometry covers `point`.
    ///
    /// `tolerance` is in schematic millimetres. Invalid input returns false.
    /// This read-only check lets a pointer drag start only on the selected
    /// object without changing the selection or document history.
    pub(crate) fn selection_hit_at(
        &self,
        selection: SchematicSelection,
        point: Point,
        tolerance: f64,
    ) -> bool {
        if !point.x.is_finite() || !point.y.is_finite() || !tolerance.is_finite() || tolerance < 0.0
        {
            return false;
        }
        match selection {
            SchematicSelection::Component(id) => {
                self.data.components.iter().find(|component| component.id == id).is_some_and(
                    |component| {
                        component_hit_test(
                            component,
                            resolve_schematic_symbol(&self.data, component),
                            point,
                            tolerance,
                        )
                    },
                )
            }
            SchematicSelection::Pin(component_id, index) => self
                .data
                .components
                .iter()
                .find(|component| component.id == component_id)
                .and_then(|component| {
                    let symbol = resolve_schematic_symbol(&self.data, component)?;
                    let pin = symbol.pins.get(index)?;
                    symbol_pin_applies(pin, component).then(|| {
                        let connection = component.placement.pin_connection(pin);
                        let root = component.placement.pin_root(pin);
                        match (connection, root) {
                            (Some(connection), Some(root)) => {
                                point.distance_to_segment(&root, &connection) <= tolerance
                            }
                            (Some(connection), None) => point.distance_to(&connection) <= tolerance,
                            _ => false,
                        }
                    })
                })
                .unwrap_or(false),
            SchematicSelection::Wire(id) => self.active_sheet().is_some_and(|root| {
                root.wires.iter().find(|wire| wire.id == id).is_some_and(|wire| {
                    wire.points.windows(2).any(|segment| {
                        point.distance_to_segment(&segment[0], &segment[1]) <= tolerance
                    })
                })
            }),
            SchematicSelection::Bus(id) => self.active_sheet().is_some_and(|root| {
                root.buses.iter().find(|bus| bus.id == id).is_some_and(|bus| {
                    bus.points.windows(2).any(|segment| {
                        point.distance_to_segment(&segment[0], &segment[1]) <= tolerance
                    })
                })
            }),
            SchematicSelection::BusEntry(id) => self.active_sheet().is_some_and(|root| {
                root.bus_entries.iter().find(|entry| entry.id == id).is_some_and(|entry| {
                    point.distance_to_segment(&entry.position, &entry.end()) <= tolerance
                })
            }),
            SchematicSelection::SheetGraphic(id) => self.active_sheet().is_some_and(|root| {
                root.graphics
                    .iter()
                    .find(|graphic| graphic.id() == id)
                    .is_some_and(|graphic| sheet_graphic_distance(graphic, point) <= tolerance)
            }),
            SchematicSelection::Junction(id) => self.active_sheet().is_some_and(|root| {
                root.junctions
                    .iter()
                    .find(|junction| junction.id == id)
                    .is_some_and(|junction| point.distance_to(&junction.position) <= tolerance)
            }),
            SchematicSelection::NoConnect(id) => self.active_sheet().is_some_and(|root| {
                root.no_connects
                    .iter()
                    .find(|no_connect| no_connect.id == id)
                    .is_some_and(|no_connect| point.distance_to(&no_connect.position) <= tolerance)
            }),
            SchematicSelection::Label(id) => self.active_sheet().is_some_and(|root| {
                root.labels.iter().find(|label| label.id == id).is_some_and(|label| {
                    point.distance_to(&Point::new(label.position.x, label.position.y)) <= tolerance
                })
            }),
            SchematicSelection::DirectiveLabel(id) => {
                self.show_directive_labels
                    && self.active_sheet().is_some_and(|root| {
                        root.directive_labels
                            .iter()
                            .find(|label| label.id == id)
                            .is_some_and(|label| point.distance_to(&label.position) <= tolerance)
                    })
            }
            SchematicSelection::RuleArea(id) => {
                self.select_rule_areas
                    && self.active_sheet().is_some_and(|root| {
                        root.rule_areas.iter().find(|area| area.id == id).is_some_and(|area| {
                            sheet_polyline_distance(&closed_polygon_points(&area.points), point)
                                <= tolerance
                        })
                    })
            }
        }
    }

    /// Delete the selected component or root-sheet object as one undoable
    /// operation.
    ///
    /// Deleting a component removes its placed symbol and its preserved
    /// KiCad instance records together; shared `lib_symbols` definitions stay
    /// intact for other instances and for round-trip fidelity.
    pub fn delete_selected(&mut self) -> Result<SchematicSelection, SchematicEditError> {
        let removed = self.delete_selection_set()?;
        removed.into_iter().next().ok_or(SchematicEditError::NoSelection)
    }

    /// Delete every selected object as one undoable operation.
    ///
    /// The returned list is the deleted selection order. A stale or missing
    /// selection fails atomically; no object is removed before all are checked.
    pub fn delete_selection_set(&mut self) -> Result<Vec<SchematicSelection>, SchematicEditError> {
        if self.selections.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let selections = self.selections.clone();
        let mut candidate = self.data.clone();
        let mut removed = Vec::with_capacity(selections.len());
        let mut suppressed_junctions = Vec::new();
        for selection in selections {
            if removed.contains(&selection) {
                continue;
            }
            match selection {
                SchematicSelection::Component(id) => {
                    let index = candidate
                        .components
                        .iter()
                        .position(|component| component.id == id)
                        .ok_or(SchematicEditError::MissingComponent)?;
                    candidate.components.remove(index);
                    for sheet in &mut candidate.sheets {
                        sheet.components.retain(|component| *component != id);
                    }
                }
                SchematicSelection::Wire(id) => {
                    if !self.data.sheets[root].wires.iter().any(|wire| wire.id == id) {
                        return Err(SchematicEditError::MissingWire);
                    }
                    candidate.sheets[root].wires.retain(|wire| wire.id != id);
                }
                SchematicSelection::Bus(id) => {
                    if !self.data.sheets[root].buses.iter().any(|bus| bus.id == id) {
                        return Err(SchematicEditError::MissingWire);
                    }
                    candidate.sheets[root].buses.retain(|bus| bus.id != id);
                }
                SchematicSelection::BusEntry(id) => {
                    if !self.data.sheets[root].bus_entries.iter().any(|entry| entry.id == id) {
                        return Err(SchematicEditError::MissingWire);
                    }
                    candidate.sheets[root].bus_entries.retain(|entry| entry.id != id);
                }
                SchematicSelection::SheetGraphic(id) => {
                    if !self.data.sheets[root].graphics.iter().any(|item| item.id() == id) {
                        return Err(SchematicEditError::NoSelection);
                    }
                    candidate.sheets[root].graphics.retain(|item| item.id() != id);
                }
                SchematicSelection::Junction(id) => {
                    let Some(junction) =
                        self.data.sheets[root].junctions.iter().find(|junction| junction.id == id)
                    else {
                        return Err(SchematicEditError::MissingJunction);
                    };
                    suppressed_junctions.push(junction.position);
                    candidate.sheets[root].junctions.retain(|junction| junction.id != id);
                }
                SchematicSelection::NoConnect(id) => {
                    if !self.data.sheets[root]
                        .no_connects
                        .iter()
                        .any(|no_connect| no_connect.id == id)
                    {
                        return Err(SchematicEditError::MissingNoConnect);
                    }
                    candidate.sheets[root].no_connects.retain(|no_connect| no_connect.id != id);
                }
                SchematicSelection::Label(id) => {
                    if !self.data.sheets[root].labels.iter().any(|label| label.id == id) {
                        return Err(SchematicEditError::MissingLabel);
                    }
                    candidate.sheets[root].labels.retain(|label| label.id != id);
                }
                SchematicSelection::DirectiveLabel(id) => {
                    if !self.data.sheets[root].directive_labels.iter().any(|label| label.id == id) {
                        return Err(SchematicEditError::MissingLabel);
                    }
                    candidate.sheets[root].directive_labels.retain(|label| label.id != id);
                }
                SchematicSelection::RuleArea(id) => {
                    if !self.data.sheets[root].rule_areas.iter().any(|area| area.id == id) {
                        return Err(SchematicEditError::NoSelection);
                    }
                    candidate.sheets[root].rule_areas.retain(|area| area.id != id);
                }
                SchematicSelection::Pin(_, _) => continue,
            }
            removed.push(selection);
        }
        let removed_ids: BTreeSet<Uuid> =
            removed.iter().map(|selection| selection_member_id(*selection)).collect();
        for sheet in &mut candidate.sheets {
            for group in &mut sheet.groups {
                group.members.retain(|member| !removed_ids.contains(member));
            }
            sheet.groups.retain(|group| !group.members.is_empty());
        }
        if removed.iter().any(|selection| {
            matches!(selection, SchematicSelection::Wire(_) | SchematicSelection::NoConnect(_))
        }) {
            normalize_auto_junctions(&mut candidate.sheets[root], &suppressed_junctions);
        }
        self.commit_candidate(candidate);
        self.selections.clear();
        Ok(removed)
    }

    /// Move every selected object by `delta` millimetres in one undoable edit.
    ///
    /// Component property placements move with the component so fields stay
    /// attached. A zero delta adds no history; invalid input fails atomically.
    /// Connected wire ends stay in place; use [`Self::drag_selected`] to keep
    /// connections with the moved objects.
    pub fn move_selected(&mut self, delta: Point) -> Result<bool, SchematicEditError> {
        self.translate_selected(delta, false)
    }

    /// Drag every selected object by `delta` and keep connected wires attached.
    ///
    /// Connected wire points and unselected markers, labels, junctions and bus
    /// entries at selected pin or wire points move by the same delta. Automatic
    /// junctions are added or removed after the move. The whole drag is one
    /// undoable edit; a zero delta adds no history.
    pub fn drag_selected(&mut self, delta: Point) -> Result<bool, SchematicEditError> {
        self.translate_selected(delta, true)
    }

    /// Set the start and end points of the selected wire as one undoable edit.
    ///
    /// Middle points of a multi-point wire stay unchanged. Automatic junctions
    /// are normalized after the edit.
    pub fn set_selected_wire_endpoints(
        &mut self,
        start: Point,
        end: Point,
    ) -> Result<bool, SchematicEditError> {
        if ![start.x, start.y, end.x, end.y].iter().all(|value| value.is_finite()) {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(SchematicSelection::Wire(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let Some(wire) = candidate.sheets[root].wires.iter_mut().find(|wire| wire.id == id) else {
            return Err(SchematicEditError::MissingWire);
        };
        if wire.points.is_empty() {
            return Err(SchematicEditError::MissingWire);
        }
        if start.x == end.x && start.y == end.y {
            return Err(SchematicEditError::SamePoint);
        }
        let first = *wire.points.first().expect("wire has points");
        let last = *wire.points.last().expect("wire has points");
        if first == start && last == end {
            return Ok(false);
        }
        if wire.points.len() == 1 {
            wire.points = vec![start, end];
        } else {
            wire.points[0] = start;
            let last_index = wire.points.len() - 1;
            wire.points[last_index] = end;
        }
        if wire.points.windows(2).any(|segment| segment[0] == segment[1]) {
            return Err(SchematicEditError::SamePoint);
        }
        normalize_auto_junctions(&mut candidate.sheets[root], &[]);
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Move one vertex of the selected wire to `target` as one undoable edit.
    ///
    /// `vertex` identifies the current point within epsilon. Other wires and
    /// markers attached at that point move by the same delta. Automatic
    /// junctions are normalized after the move. A zero-length segment or
    /// invalid point fails atomically. A target already at the vertex adds no
    /// history and returns `false`.
    pub fn move_selected_wire_vertex(
        &mut self,
        vertex: Point,
        target: Point,
    ) -> Result<bool, SchematicEditError> {
        if ![vertex.x, vertex.y, target.x, target.y].iter().all(|value| value.is_finite()) {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(SchematicSelection::Wire(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let old = {
            let Some(wire) = candidate.sheets[root].wires.iter_mut().find(|wire| wire.id == id)
            else {
                return Err(SchematicEditError::MissingWire);
            };
            let Some(index) =
                wire.points.iter().position(|point| point.distance_to(&vertex) <= 1e-6)
            else {
                return Err(SchematicEditError::MissingWire);
            };
            let old = wire.points[index];
            if old.distance_to(&target) <= 1e-6 {
                return Ok(false);
            }
            wire.points[index] = target;
            if wire.points.windows(2).any(|segment| segment[0].distance_to(&segment[1]) <= 1e-6) {
                return Err(SchematicEditError::SamePoint);
            }
            old
        };
        let delta = Point::new(target.x - old.x, target.y - old.y);
        let sheet = &mut candidate.sheets[root];
        break_wires_at_point(sheet, old);
        translate_wire_attachments(sheet, id, &[old], delta)?;
        normalize_auto_junctions(sheet, &[]);
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Move both endpoints of one selected-wire segment by `delta` in one
    /// undoable edit.
    ///
    /// `segment` is the zero-based start point index of the segment. The
    /// segment moves as one piece, and its two old endpoint points pull
    /// attached other wire endpoints, labels, directive labels, manual
    /// junctions, no-connects and bus entries by the same delta. Automatic
    /// junctions normalize after the move. A zero-length segment result or
    /// invalid point fails atomically. A zero delta adds no history and
    /// returns `false`.
    pub fn move_selected_wire_segment(
        &mut self,
        segment: usize,
        delta: Point,
    ) -> Result<bool, SchematicEditError> {
        if !delta.x.is_finite() || !delta.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(SchematicSelection::Wire(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let [old_start, old_end] = {
            let sheet = &mut candidate.sheets[root];
            let Some(wire) = sheet.wires.iter_mut().find(|wire| wire.id == id) else {
                return Err(SchematicEditError::MissingWire);
            };
            if segment >= wire.points.len().saturating_sub(1) {
                return Err(SchematicEditError::MissingWire);
            }
            let start = wire.points[segment];
            let end = wire.points[segment + 1];
            if delta.x == 0.0 && delta.y == 0.0 {
                return Ok(false);
            }
            wire.points[segment] = translated(start, delta)?;
            wire.points[segment + 1] = translated(end, delta)?;
            if wire.points.windows(2).any(|segment| segment[0].distance_to(&segment[1]) <= 1e-6) {
                return Err(SchematicEditError::SamePoint);
            }
            [start, end]
        };
        let sheet = &mut candidate.sheets[root];
        break_wires_at_point(sheet, old_start);
        break_wires_at_point(sheet, old_end);
        translate_wire_attachments(sheet, id, &[old_start, old_end], delta)?;
        normalize_auto_junctions(sheet, &[]);
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Split the selected wire into two wires at `point` as one undoable edit.
    ///
    /// `point` is projected onto the nearest wire segment and must be within
    /// `tolerance` millimetres. Both wire pieces keep the source style and
    /// share the split point. A point at an endpoint, or farther than the
    /// tolerance, adds no edit and returns `false`.
    pub fn split_selected_wire(
        &mut self,
        point: Point,
        tolerance: f64,
    ) -> Result<bool, SchematicEditError> {
        if !point.x.is_finite() || !point.y.is_finite() || !tolerance.is_finite() || tolerance < 0.0
        {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(SchematicSelection::Wire(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let (wire_index, wire) = {
            let sheet = &candidate.sheets[root];
            let Some(index) = sheet.wires.iter().position(|wire| wire.id == id) else {
                return Err(SchematicEditError::MissingWire);
            };
            (index, sheet.wires[index].clone())
        };
        if wire.points.len() < 2 {
            return Err(SchematicEditError::MissingWire);
        }
        let Some((segment_index, projected, distance)) =
            nearest_segment_projection(&wire.points, point)
        else {
            return Err(SchematicEditError::MissingWire);
        };
        if distance > tolerance + 1e-9 {
            return Ok(false);
        }
        let first = wire.points[0];
        let last = *wire.points.last().expect("wire has points");
        if projected.distance_to(&first) <= 1e-6 || projected.distance_to(&last) <= 1e-6 {
            return Ok(false);
        }
        let mut points = wire.points.clone();
        let split_index = if let Some(index) =
            points.iter().position(|existing| existing.distance_to(&projected) <= 1e-6)
        {
            index
        } else {
            let insert_index = segment_index + 1;
            points.insert(insert_index, projected);
            if points.windows(2).any(|segment| segment[0].distance_to(&segment[1]) <= 1e-9) {
                return Ok(false);
            }
            insert_index
        };
        if split_index == 0 || split_index + 1 >= points.len() {
            return Ok(false);
        }
        let first_points = points[..=split_index].to_vec();
        let second_points = points[split_index..].to_vec();
        let mut seed = 0usize;
        let second_id = loop {
            let next_id = Uuid::new_v5(
                &candidate.sheets[root].id,
                format!(
                    "kaicad-schematic-wire-split|{}|{}|{}|{}|{}",
                    wire.id, split_index, projected.x, projected.y, seed
                )
                .as_bytes(),
            );
            if next_id != id && !candidate.sheets[root].wires.iter().any(|wire| wire.id == next_id)
            {
                break next_id;
            }
            seed += 1;
        };
        let sheet = &mut candidate.sheets[root];
        sheet.wires[wire_index].points = first_points;
        sheet.wires.insert(
            wire_index + 1,
            Wire { id: second_id, points: second_points, preserved: wire.preserved.clone() },
        );
        normalize_auto_junctions(sheet, &[]);
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Insert a 45-degree bend in the selected wire segment nearest `point`.
    ///
    /// The nearest segment must lie within `tolerance` millimetres and must
    /// not already be horizontal, vertical or exactly 45 degrees. The edit
    /// keeps both endpoints, adds one 45-degree segment and one orthogonal
    /// segment, and normalizes automatic junctions. A no-op returns `false`.
    pub fn dogleg_selected_wire(
        &mut self,
        point: Point,
        tolerance: f64,
    ) -> Result<bool, SchematicEditError> {
        if !point.x.is_finite() || !point.y.is_finite() || !tolerance.is_finite() || tolerance < 0.0
        {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(SchematicSelection::Wire(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let (wire_index, wire) = {
            let sheet = &candidate.sheets[root];
            let Some(index) = sheet.wires.iter().position(|wire| wire.id == id) else {
                return Err(SchematicEditError::MissingWire);
            };
            (index, sheet.wires[index].clone())
        };
        if wire.points.len() < 2 {
            return Err(SchematicEditError::MissingWire);
        }
        let Some((segment_index, _, distance)) = nearest_segment_projection(&wire.points, point)
        else {
            return Err(SchematicEditError::MissingWire);
        };
        if distance > tolerance + 1e-9 {
            return Ok(false);
        }
        let start = wire.points[segment_index];
        let end = wire.points[segment_index + 1];
        let Some(elbow) = dogleg_elbow(start, end) else {
            return Ok(false);
        };
        let mut points = wire.points.clone();
        points.insert(segment_index + 1, elbow);
        if points.windows(2).any(|segment| segment[0].distance_to(&segment[1]) <= 1e-9) {
            return Ok(false);
        }
        let sheet = &mut candidate.sheets[root];
        sheet.wires[wire_index].points = points;
        normalize_auto_junctions(sheet, &[]);
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Insert a symmetric two-bend 45-degree elbow in the selected wire segment.
    ///
    /// The nearest segment must lie within `tolerance` millimetres and must
    /// not already be horizontal, vertical or exactly 45 degrees. Both
    /// endpoints stay fixed. The shorter axis splits in half, so the route has
    /// two equal 45-degree bends with a straight middle leg. Automatic
    /// junctions normalize after the edit. A no-op returns `false`.
    pub fn dogleg_selected_wire_multi(
        &mut self,
        point: Point,
        tolerance: f64,
    ) -> Result<bool, SchematicEditError> {
        if !point.x.is_finite() || !point.y.is_finite() || !tolerance.is_finite() || tolerance < 0.0
        {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(SchematicSelection::Wire(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let (wire_index, wire) = {
            let sheet = &candidate.sheets[root];
            let Some(index) = sheet.wires.iter().position(|wire| wire.id == id) else {
                return Err(SchematicEditError::MissingWire);
            };
            (index, sheet.wires[index].clone())
        };
        if wire.points.len() < 2 {
            return Err(SchematicEditError::MissingWire);
        }
        let Some((segment_index, _, distance)) = nearest_segment_projection(&wire.points, point)
        else {
            return Err(SchematicEditError::MissingWire);
        };
        if distance > tolerance + 1e-9 {
            return Ok(false);
        }
        let start = wire.points[segment_index];
        let end = wire.points[segment_index + 1];
        let Some((first_bend, second_bend)) = multi_dogleg_bends(start, end) else {
            return Ok(false);
        };
        let mut points = wire.points.clone();
        points.insert(segment_index + 1, first_bend);
        points.insert(segment_index + 2, second_bend);
        if points.windows(2).any(|segment| segment[0].distance_to(&segment[1]) <= 1e-9) {
            return Ok(false);
        }
        let sheet = &mut candidate.sheets[root];
        sheet.wires[wire_index].points = points;
        normalize_auto_junctions(sheet, &[]);
        self.commit_candidate(candidate);
        Ok(true)
    }

    fn translate_selected(&mut self, delta: Point, drag: bool) -> Result<bool, SchematicEditError> {
        if self.selections.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        if !delta.x.is_finite() || !delta.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        if delta.x == 0.0 && delta.y == 0.0 {
            return Ok(false);
        }
        let Some(candidate) = self.translated_candidate(delta, drag)? else {
            return Ok(false);
        };
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Build a temporary document for live rendering of a connected drag.
    ///
    /// Returns `None` when there is no selection, when `delta` is zero or
    /// invalid, or when the active sheet is missing. The original document and
    /// its undo history stay unchanged.
    pub fn drag_preview(&self, delta: Point) -> Option<SchematicDocument> {
        let data = self.translated_candidate(delta, true).ok()??;
        let mut preview = SchematicDocument::from_data(data);
        preview.view = self.view.clone();
        preview.tool = self.tool;
        preview.selections = self.selections.clone();
        preview.selection_mode = self.selection_mode;
        preview.filter = self.filter;
        preview.select_graphics = self.select_graphics;
        preview.select_text = self.select_text;
        preview.select_pins = self.select_pins;
        preview.select_rule_areas = self.select_rule_areas;
        preview.show_directive_labels = self.show_directive_labels;
        preview.active_sheet = self.active_sheet;
        preview.grid_mm = self.grid_mm;
        Some(preview)
    }

    /// Approximate net-collision markers for a connected drag by `delta`.
    ///
    /// A collision marker is placed where a dragged pin contacts a pin from a
    /// different original net. A disconnection marker joins the original and
    /// dragged positions of a pin that loses an attached pin connection.
    pub fn drag_net_collision_report(&self, delta: Point) -> DragNetCollisionReport {
        let mut report = DragNetCollisionReport::default();
        let Ok(Some(preview)) = self.translated_candidate(delta, true) else {
            return report;
        };
        let original = ::schematic::derive_connectivity(&self.data);
        let updated = ::schematic::derive_connectivity(&preview);
        for net in &updated.nets {
            let mut original_nets: BTreeSet<Uuid> = BTreeSet::new();
            for pin in &net.pins {
                if let Some(original_net) = original.pin_net(pin.component_id, &pin.pin_number) {
                    original_nets.insert(original_net.id);
                }
            }
            if original_nets.len() > 1 {
                if let Some(point) = net.pins.first().map(|pin| pin.position)
                    && !report.collisions.iter().any(|item| item.distance_to(&point) <= 1e-6)
                {
                    report.collisions.push(point);
                }
            }
        }
        let selected_components: BTreeSet<Uuid> = self
            .selections
            .iter()
            .filter_map(|selection| match selection {
                SchematicSelection::Component(id) | SchematicSelection::Pin(id, _) => Some(*id),
                _ => None,
            })
            .collect();
        if selected_components.is_empty() {
            return report;
        }
        for original_net in &original.nets {
            let attached: Vec<&::schematic::NetPin> = original_net
                .pins
                .iter()
                .filter(|pin| !selected_components.contains(&pin.component_id))
                .collect();
            if attached.is_empty() {
                continue;
            }
            for pin in &original_net.pins {
                if !selected_components.contains(&pin.component_id) {
                    continue;
                }
                let Some(new_pin) = updated.pin_net(pin.component_id, &pin.pin_number) else {
                    continue;
                };
                let still_connected = attached.iter().any(|other| {
                    updated
                        .pin_net(other.component_id, &other.pin_number)
                        .is_some_and(|net| net.id == new_pin.id)
                });
                if !still_connected {
                    let new_position = new_pin
                        .pins
                        .iter()
                        .find(|item| {
                            item.component_id == pin.component_id
                                && item.pin_number == pin.pin_number
                        })
                        .map(|item| item.position)
                        .unwrap_or(pin.position);
                    report.disconnections.push((pin.position, new_position));
                }
            }
        }
        report
    }

    fn translated_candidate(
        &self,
        delta: Point,
        drag: bool,
    ) -> Result<Option<SchematicData>, SchematicEditError> {
        if self.selections.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        if !delta.x.is_finite() || !delta.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        if delta.x == 0.0 && delta.y == 0.0 {
            return Ok(None);
        }
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let selections = self.selections.clone();
        let anchors = if drag { self.drag_anchor_points(root, &selections) } else { Vec::new() };
        let mut candidate = self.data.clone();
        for selection in &selections {
            Self::translate_object(&mut candidate, root, *selection, delta)?;
        }
        if drag && !anchors.is_empty() {
            let selected_wires: Vec<Uuid> = selections
                .iter()
                .filter_map(|selection| match selection {
                    SchematicSelection::Wire(id) => Some(*id),
                    _ => None,
                })
                .collect();
            let selected_entries: Vec<Uuid> = selections
                .iter()
                .filter_map(|selection| match selection {
                    SchematicSelection::BusEntry(id) => Some(*id),
                    _ => None,
                })
                .collect();
            let selected_junctions: Vec<Uuid> = selections
                .iter()
                .filter_map(|selection| match selection {
                    SchematicSelection::Junction(id) => Some(*id),
                    _ => None,
                })
                .collect();
            let selected_no_connects: Vec<Uuid> = selections
                .iter()
                .filter_map(|selection| match selection {
                    SchematicSelection::NoConnect(id) => Some(*id),
                    _ => None,
                })
                .collect();
            let selected_labels: Vec<Uuid> = selections
                .iter()
                .filter_map(|selection| match selection {
                    SchematicSelection::Label(id) => Some(*id),
                    _ => None,
                })
                .collect();
            let selected_directives: Vec<Uuid> = selections
                .iter()
                .filter_map(|selection| match selection {
                    SchematicSelection::DirectiveLabel(id) => Some(*id),
                    _ => None,
                })
                .collect();
            let anchor_at =
                |point: Point| anchors.iter().any(|anchor| anchor.distance_to(&point) <= 1e-6);
            let sheet = &mut candidate.sheets[root];
            for wire in &mut sheet.wires {
                if selected_wires.contains(&wire.id) {
                    continue;
                }
                for point in &mut wire.points {
                    if anchor_at(*point) {
                        *point = translated(*point, delta)?;
                    }
                }
            }
            for entry in &mut sheet.bus_entries {
                if !selected_entries.contains(&entry.id)
                    && (anchor_at(entry.position) || anchor_at(entry.end()))
                {
                    entry.position = translated(entry.position, delta)?;
                }
            }
            for junction in &mut sheet.junctions {
                if !selected_junctions.contains(&junction.id) && anchor_at(junction.position) {
                    junction.position = translated(junction.position, delta)?;
                }
            }
            for no_connect in &mut sheet.no_connects {
                if !selected_no_connects.contains(&no_connect.id) && anchor_at(no_connect.position)
                {
                    no_connect.position = translated(no_connect.position, delta)?;
                }
            }
            for label in &mut sheet.labels {
                let position = Point::new(label.position.x, label.position.y);
                if !selected_labels.contains(&label.id) && anchor_at(position) {
                    let next = translated(position, delta)?;
                    label.position.x = next.x;
                    label.position.y = next.y;
                }
            }
            for label in &mut sheet.directive_labels {
                if !selected_directives.contains(&label.id) && anchor_at(label.position) {
                    label.position = translated(label.position, delta)?;
                }
            }
        }
        if drag
            || selections.iter().any(|selection| matches!(selection, SchematicSelection::Wire(_)))
        {
            normalize_auto_junctions(&mut candidate.sheets[root], &[]);
        }
        Ok(Some(candidate))
    }

    fn translate_object(
        candidate: &mut SchematicData,
        root: usize,
        selection: SchematicSelection,
        delta: Point,
    ) -> Result<(), SchematicEditError> {
        match selection {
            SchematicSelection::Component(id) | SchematicSelection::Pin(id, _) => {
                let index = candidate
                    .components
                    .iter()
                    .position(|component| component.id == id)
                    .ok_or(SchematicEditError::MissingComponent)?;
                let component = &mut candidate.components[index];
                let next = Point::new(
                    component.placement.position.x + delta.x,
                    component.placement.position.y + delta.y,
                );
                if !next.x.is_finite() || !next.y.is_finite() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                if !component.translate_property_placements(delta) {
                    return Err(SchematicEditError::InvalidPoint);
                }
                component.placement.position = next;
            }
            SchematicSelection::Wire(id) => {
                let wire = candidate.sheets[root]
                    .wires
                    .iter_mut()
                    .find(|wire| wire.id == id)
                    .ok_or(SchematicEditError::MissingWire)?;
                if wire.points.iter().any(|point| {
                    !(point.x + delta.x).is_finite() || !(point.y + delta.y).is_finite()
                }) {
                    return Err(SchematicEditError::InvalidPoint);
                }
                for point in &mut wire.points {
                    point.x += delta.x;
                    point.y += delta.y;
                }
            }
            SchematicSelection::Bus(id) => {
                let bus = candidate.sheets[root]
                    .buses
                    .iter_mut()
                    .find(|bus| bus.id == id)
                    .ok_or(SchematicEditError::MissingWire)?;
                if bus.points.iter().any(|point| {
                    !(point.x + delta.x).is_finite() || !(point.y + delta.y).is_finite()
                }) {
                    return Err(SchematicEditError::InvalidPoint);
                }
                for point in &mut bus.points {
                    point.x += delta.x;
                    point.y += delta.y;
                }
            }
            SchematicSelection::BusEntry(id) => {
                let entry = candidate.sheets[root]
                    .bus_entries
                    .iter_mut()
                    .find(|entry| entry.id == id)
                    .ok_or(SchematicEditError::MissingWire)?;
                entry.position = translated(entry.position, delta)?;
            }
            SchematicSelection::SheetGraphic(id) => {
                let graphic = candidate.sheets[root]
                    .graphics
                    .iter_mut()
                    .find(|item| item.id() == id)
                    .ok_or(SchematicEditError::NoSelection)?;
                if !translate_sheet_graphic(graphic, delta) {
                    return Err(SchematicEditError::InvalidPoint);
                }
            }
            SchematicSelection::Junction(id) => {
                let junction = candidate.sheets[root]
                    .junctions
                    .iter_mut()
                    .find(|junction| junction.id == id)
                    .ok_or(SchematicEditError::MissingJunction)?;
                let next = Point::new(junction.position.x + delta.x, junction.position.y + delta.y);
                if !next.x.is_finite() || !next.y.is_finite() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                junction.position = next;
            }
            SchematicSelection::NoConnect(id) => {
                let no_connect = candidate.sheets[root]
                    .no_connects
                    .iter_mut()
                    .find(|no_connect| no_connect.id == id)
                    .ok_or(SchematicEditError::MissingNoConnect)?;
                let next =
                    Point::new(no_connect.position.x + delta.x, no_connect.position.y + delta.y);
                if !next.x.is_finite() || !next.y.is_finite() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                no_connect.position = next;
            }
            SchematicSelection::Label(id) => {
                let label = candidate.sheets[root]
                    .labels
                    .iter_mut()
                    .find(|label| label.id == id)
                    .ok_or(SchematicEditError::MissingLabel)?;
                let next_x = label.position.x + delta.x;
                let next_y = label.position.y + delta.y;
                if !next_x.is_finite() || !next_y.is_finite() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                label.position.x = next_x;
                label.position.y = next_y;
            }
            SchematicSelection::DirectiveLabel(id) => {
                let label = candidate.sheets[root]
                    .directive_labels
                    .iter_mut()
                    .find(|label| label.id == id)
                    .ok_or(SchematicEditError::MissingLabel)?;
                label.position = translated(label.position, delta)?;
            }
            SchematicSelection::RuleArea(id) => {
                let area = candidate.sheets[root]
                    .rule_areas
                    .iter_mut()
                    .find(|area| area.id == id)
                    .ok_or(SchematicEditError::NoSelection)?;
                if area.points.iter().any(|point| {
                    !(point.x + delta.x).is_finite() || !(point.y + delta.y).is_finite()
                }) {
                    return Err(SchematicEditError::InvalidPoint);
                }
                for point in &mut area.points {
                    point.x += delta.x;
                    point.y += delta.y;
                }
            }
        }
        Ok(())
    }

    /// Align at least two selected objects to the selection bounds.
    ///
    /// Returns the number of moved objects and commits one undoable edit.
    pub fn align_selected(
        &mut self,
        alignment: SchematicAlign,
    ) -> Result<usize, SchematicEditError> {
        if self.selections.len() < 2 {
            return Err(SchematicEditError::TooFewSelected { required: 2 });
        }
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let items: Vec<(SchematicSelection, [f64; 4])> = self
            .selections
            .iter()
            .filter_map(|selection| {
                let bounds = self.selection_object_bounds(*selection)?;
                bounds.iter().all(|value| value.is_finite()).then_some((*selection, bounds))
            })
            .collect();
        if items.len() < 2 {
            return Err(SchematicEditError::TooFewSelected { required: 2 });
        }
        let mut union = items[0].1;
        for (_, bounds) in &items[1..] {
            union[0] = union[0].min(bounds[0]);
            union[1] = union[1].min(bounds[1]);
            union[2] = union[2].max(bounds[2]);
            union[3] = union[3].max(bounds[3]);
        }
        let union_center = [(union[0] + union[2]) / 2.0, (union[1] + union[3]) / 2.0];
        let mut candidate = self.data.clone();
        let mut moved = 0usize;
        for (selection, bounds) in &items {
            let center = [(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0];
            let (dx, dy) = match alignment {
                SchematicAlign::Left => (union[0] - bounds[0], 0.0),
                SchematicAlign::HorizontalCenter => (union_center[0] - center[0], 0.0),
                SchematicAlign::Right => (union[2] - bounds[2], 0.0),
                SchematicAlign::Top => (0.0, union[1] - bounds[1]),
                SchematicAlign::VerticalCenter => (0.0, union_center[1] - center[1]),
                SchematicAlign::Bottom => (0.0, union[3] - bounds[3]),
            };
            if dx.abs() <= 1e-12 && dy.abs() <= 1e-12 {
                continue;
            }
            Self::translate_object(&mut candidate, root, *selection, Point::new(dx, dy))?;
            moved += 1;
        }
        if moved == 0 {
            return Ok(0);
        }
        if self.selections.iter().any(|selection| matches!(selection, SchematicSelection::Wire(_)))
        {
            normalize_auto_junctions(&mut candidate.sheets[root], &[]);
        }
        self.commit_candidate(candidate);
        Ok(moved)
    }

    /// Distribute at least three selected objects by centre along one axis.
    ///
    /// The outer two objects stay fixed and interior centres are spaced evenly.
    pub fn distribute_selected(
        &mut self,
        axis: SchematicDistribute,
    ) -> Result<usize, SchematicEditError> {
        if self.selections.len() < 3 {
            return Err(SchematicEditError::TooFewSelected { required: 3 });
        }
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let items: Vec<(SchematicSelection, [f64; 4])> = self
            .selections
            .iter()
            .filter_map(|selection| {
                let bounds = self.selection_object_bounds(*selection)?;
                bounds.iter().all(|value| value.is_finite()).then_some((*selection, bounds))
            })
            .collect();
        if items.len() < 3 {
            return Err(SchematicEditError::TooFewSelected { required: 3 });
        }
        let centers: Vec<Point> = items
            .iter()
            .map(|(_, bounds)| {
                Point::new((bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0)
            })
            .collect();
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by(|left, right| {
            let (a, b) = match axis {
                SchematicDistribute::Horizontal => (centers[*left].x, centers[*right].x),
                SchematicDistribute::Vertical => (centers[*left].y, centers[*right].y),
            };
            a.total_cmp(&b).then_with(|| left.cmp(right))
        });
        let first = match axis {
            SchematicDistribute::Horizontal => centers[order[0]].x,
            SchematicDistribute::Vertical => centers[order[0]].y,
        };
        let last = match axis {
            SchematicDistribute::Horizontal => centers[*order.last().expect("ordered items")].x,
            SchematicDistribute::Vertical => centers[*order.last().expect("ordered items")].y,
        };
        let steps = (order.len() - 1) as f64;
        let mut candidate = self.data.clone();
        let mut moved = 0usize;
        for (position, index) in order.iter().enumerate().skip(1).take(order.len() - 2) {
            let target = first + (last - first) * position as f64 / steps;
            let (dx, dy) = match axis {
                SchematicDistribute::Horizontal => (target - centers[*index].x, 0.0),
                SchematicDistribute::Vertical => (0.0, target - centers[*index].y),
            };
            if dx.abs() <= 1e-12 && dy.abs() <= 1e-12 {
                continue;
            }
            Self::translate_object(&mut candidate, root, items[*index].0, Point::new(dx, dy))?;
            moved += 1;
        }
        if moved == 0 {
            return Ok(0);
        }
        if self.selections.iter().any(|selection| matches!(selection, SchematicSelection::Wire(_)))
        {
            normalize_auto_junctions(&mut candidate.sheets[root], &[]);
        }
        self.commit_candidate(candidate);
        Ok(moved)
    }

    /// Rotate the selected component 90 degrees counter-clockwise.
    pub fn rotate_selected_component_ccw(&mut self) -> Result<bool, SchematicEditError> {
        self.transform_selected_component(Component::rotate_ccw)
    }

    /// Rotate the selected component 90 degrees clockwise.
    pub fn rotate_selected_component_cw(&mut self) -> Result<bool, SchematicEditError> {
        self.transform_selected_component(Component::rotate_cw)
    }

    /// Mirror the selected component across a schematic axis.
    pub fn mirror_selected_component(
        &mut self,
        axis: ComponentMirror,
    ) -> Result<bool, SchematicEditError> {
        self.transform_selected_component(|component| component.mirror_in_place(axis))
    }

    fn transform_selected_component(
        &mut self,
        mut transform: impl FnMut(&mut Component) -> bool,
    ) -> Result<bool, SchematicEditError> {
        let ids: Vec<Uuid> = self
            .selections
            .iter()
            .filter_map(|selection| match selection {
                SchematicSelection::Component(id) => Some(*id),
                _ => None,
            })
            .collect();
        if ids.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        let mut indices = Vec::with_capacity(ids.len());
        for id in ids {
            let index = self
                .data
                .components
                .iter()
                .position(|component| component.id == id)
                .ok_or(SchematicEditError::MissingComponent)?;
            if !indices.contains(&index) {
                indices.push(index);
            }
        }
        let mut candidate = self.data.clone();
        for index in indices {
            if !transform(&mut candidate.components[index]) {
                return Err(SchematicEditError::InvalidComponentPlacement);
            }
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Edit existing Value and/or Footprint fields on the selected component.
    ///
    /// `None` leaves a field unchanged. A single Apply updates both fields in
    /// one undoable operation; a no-op adds no history and preserves redo.
    /// Missing or ambiguous fields fail before changing data. Unlike a
    /// reference edit, changing these text fields does not alter annotation
    /// instance records. Library resolution is intentionally deferred.
    pub fn set_selected_component_fields(
        &mut self,
        value: Option<&str>,
        footprint: Option<&str>,
    ) -> Result<bool, SchematicEditError> {
        self.set_selected_component_properties(None, value, footprint)
    }

    /// Edit existing Reference, Value and/or Footprint fields in one undoable edit.
    ///
    /// `None` leaves a field unchanged. References are trimmed, must contain
    /// no whitespace and must be at most `REFERENCE_MAX_LEN` characters. The
    /// typed reference and preserved KiCad instance records are updated by the
    /// schematic exporter.
    pub fn set_selected_component_properties(
        &mut self,
        reference: Option<&str>,
        value: Option<&str>,
        footprint: Option<&str>,
    ) -> Result<bool, SchematicEditError> {
        let Some(SchematicSelection::Component(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self
            .data
            .components
            .iter()
            .position(|component| component.id == id)
            .ok_or(SchematicEditError::MissingComponent)?;
        let reference = match reference {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty()
                    || trimmed.chars().count() > REFERENCE_MAX_LEN
                    || trimmed.chars().any(char::is_whitespace)
                {
                    return Err(SchematicEditError::InvalidReference);
                }
                Some(trimmed)
            }
            None => None,
        };
        let component = &self.data.components[index];
        for (name, requested) in
            [("Reference", reference), ("Value", value), ("Footprint", footprint)]
        {
            if requested.is_some()
                && component.properties.iter().filter(|property| property.name == name).count() != 1
            {
                return Err(SchematicEditError::MissingComponentField);
            }
        }
        let reference_changed = reference.is_some_and(|new_value| {
            component.reference_designator != new_value
                || component
                    .properties
                    .iter()
                    .find(|property| property.name == "Reference")
                    .is_some_and(|property| property.value != new_value)
        });
        let changed = reference_changed
            || [("Value", value), ("Footprint", footprint)].into_iter().any(|(name, requested)| {
                requested.is_some_and(|new_value| {
                    component
                        .properties
                        .iter()
                        .find(|property| property.name == name)
                        .is_some_and(|property| property.value != new_value)
                })
            });
        if !changed {
            return Ok(false);
        }

        let mut candidate = self.data.clone();
        let component_id = candidate.components[index].id;
        let path = self.component_instance_path(component_id);
        let component = &mut candidate.components[index];
        if let Some(reference) = reference {
            set_component_reference(component, path.as_deref(), reference);
        }
        if let Some(value) = value {
            component
                .properties
                .iter_mut()
                .find(|property| property.name == "Value")
                .expect("validated Value field")
                .value = value.to_string();
        }
        if let Some(footprint) = footprint {
            component
                .properties
                .iter_mut()
                .find(|property| property.name == "Footprint")
                .expect("validated Footprint field")
                .value = footprint.to_string();
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Set or add one named field on the selected component.
    ///
    /// A missing custom field is added with a derived text placement. Reference
    /// edits share the validated reference rules. An ambiguous duplicate
    /// field fails atomically; a no-op adds no history.
    pub fn set_selected_component_field(
        &mut self,
        name: &str,
        value: &str,
    ) -> Result<bool, SchematicEditError> {
        let name = validate_field_name(name)?;
        self.set_selected_component_field_edits(&[(name.to_string(), value.to_string())])
    }

    /// Set or add several named fields on the selected component atomically.
    ///
    /// All edits share one undo step. Missing custom fields get a derived text
    /// placement. Reference edits share the validated reference rules.
    pub fn set_selected_component_field_edits(
        &mut self,
        edits: &[(String, String)],
    ) -> Result<bool, SchematicEditError> {
        let Some(SchematicSelection::Component(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self
            .data
            .components
            .iter()
            .position(|component| component.id == id)
            .ok_or(SchematicEditError::MissingComponent)?;
        let mut candidate = self.data.clone();
        let path = self.component_instance_path(id);
        let mut changed = false;
        for (raw_name, value) in edits {
            let name = validate_field_name(raw_name)?;
            let component = &mut candidate.components[index];
            let count =
                component.properties.iter().filter(|property| property.name == name).count();
            let stored_value = if name == "Reference" {
                let trimmed = value.trim();
                if trimmed.is_empty()
                    || trimmed.chars().count() > REFERENCE_MAX_LEN
                    || trimmed.chars().any(char::is_whitespace)
                {
                    return Err(SchematicEditError::InvalidReference);
                }
                if count != 1 {
                    return Err(SchematicEditError::MissingComponentField);
                }
                trimmed
            } else {
                if count > 1 {
                    return Err(SchematicEditError::MissingComponentField);
                }
                value.as_str()
            };
            if count == 0 {
                component.properties.push(ComponentProperty {
                    name: name.to_string(),
                    value: stored_value.to_string(),
                });
                if !component.property_placements.iter().any(|p| p.name == name) {
                    let position = Point::new(
                        component.placement.position.x,
                        component.placement.position.y
                            + COMPONENT_HEIGHT / 2.0
                            + DEFAULT_PROPERTY_FONT_SIZE,
                    );
                    component.property_placements.push(
                        core::component::ComponentPropertyPlacement {
                            name: name.to_string(),
                            position,
                            rotation: 0.0,
                            justify_left: true,
                            ..Default::default()
                        },
                    );
                }
                changed = true;
            } else {
                let property = component
                    .properties
                    .iter_mut()
                    .find(|property| property.name == name)
                    .expect("validated unique field");
                if property.value != stored_value {
                    property.value = stored_value.to_string();
                    changed = true;
                }
            }
            if name == "Reference" && component.reference_designator != stored_value {
                set_component_reference(component, path.as_deref(), stored_value);
                changed = true;
            }
        }
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Remove a custom field from the selected component.
    ///
    /// Reference, Value and Footprint are core fields and cannot be removed.
    /// Removing a missing field fails without editing the document.
    pub fn remove_selected_component_field(
        &mut self,
        name: &str,
    ) -> Result<bool, SchematicEditError> {
        let name = validate_field_name(name)?;
        if matches!(name, "Reference" | "Value" | "Footprint") {
            return Err(SchematicEditError::CannotRemoveCoreField);
        }
        let Some(SchematicSelection::Component(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self
            .data
            .components
            .iter()
            .position(|component| component.id == id)
            .ok_or(SchematicEditError::MissingComponent)?;
        let present =
            self.data.components[index].properties.iter().any(|property| property.name == name);
        if !present {
            return Err(SchematicEditError::MissingComponentField);
        }
        let mut candidate = self.data.clone();
        let component = &mut candidate.components[index];
        component.properties.retain(|property| property.name != name);
        component.property_placements.retain(|placement| placement.name != name);
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Copy the current selection into the clipboard without editing history.
    ///
    /// Returns the number of copied objects. Stale selections fail atomically.
    /// Assign references to unannotated components and duplicate references.
    ///
    /// Unique annotated references are preserved. The first occurrence of a
    /// duplicate keeps its reference; later duplicates and unannotated
    /// references get the next free number for their prefix. Returns the number
    /// of changed references; a no-op adds no undo entry.
    pub fn annotate(&mut self) -> Result<usize, SchematicEditError> {
        let mut candidate = self.data.clone();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for component in &candidate.components {
            let reference = component.reference_designator.trim();
            if annotated_reference_prefix(reference).is_some() {
                *counts.entry(reference.to_string()).or_insert(0) += 1;
            }
        }
        let mut used: BTreeSet<String> = counts
            .iter()
            .filter(|(_, count)| **count == 1)
            .map(|(reference, _)| reference.clone())
            .collect();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut next_number: BTreeMap<String, u32> = BTreeMap::new();
        let mut changed = 0usize;
        for component in &mut candidate.components {
            let current = component.reference_designator.trim().to_string();
            let annotated = annotated_reference_prefix(&current).is_some();
            if annotated && !seen.contains(&current) {
                seen.insert(current.clone());
                used.insert(current);
                continue;
            }
            let prefix = annotation_prefix(&current);
            let mut number = next_number.get(&prefix).copied().unwrap_or(1);
            let reference = loop {
                let generated = format!("{prefix}{number}");
                if !used.contains(&generated) {
                    used.insert(generated.clone());
                    next_number.insert(prefix.clone(), number + 1);
                    break generated;
                }
                number += 1;
            };
            let path = self.component_instance_path(component.id);
            set_component_reference(component, path.as_deref(), &reference);
            changed += 1;
        }
        if changed > 0 {
            self.commit_candidate(candidate);
        }
        Ok(changed)
    }

    /// Annotate symbols using KiCad-style scope, order and numbering options.
    ///
    /// `KeepExisting` preserves the first unique annotated reference in sorted
    /// order and renumbers unannotated references and later duplicates.
    /// `ResetExisting` assigns new references to every symbol in scope.
    /// References of symbols outside the scope stay reserved. Changes commit
    /// as one undoable edit; a no-op adds no history.
    pub fn annotate_with_options(
        &mut self,
        options: AnnotationOptions,
    ) -> Result<usize, SchematicEditError> {
        let target_ids = self.annotation_scope_ids(options.scope)?;
        if target_ids.is_empty() {
            return Ok(0);
        }
        let page_numbers = sheet_page_numbers(&self.data);
        let scope_set: BTreeSet<Uuid> = target_ids.into_iter().collect();
        let mut candidate = self.data.clone();
        let mut used: BTreeSet<String> = BTreeSet::new();
        for component in &candidate.components {
            if scope_set.contains(&component.id) {
                continue;
            }
            let reference = component.reference_designator.trim();
            if annotated_reference_prefix(reference).is_some() {
                used.insert(reference.to_string());
            }
        }
        let mut regroup_leader: BTreeMap<Uuid, Uuid> = BTreeMap::new();
        if options.regroup_units {
            let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
            for (index, component) in candidate.components.iter().enumerate() {
                if !scope_set.contains(&component.id) {
                    continue;
                }
                let reference = component.reference_designator.trim();
                if annotated_reference_prefix(reference).is_none() {
                    continue;
                }
                groups
                    .entry((component_library_key(component), reference.to_string()))
                    .or_default()
                    .push(index);
            }
            for indices in groups.values() {
                if indices.len() < 2 {
                    continue;
                }
                let mut units = BTreeSet::new();
                let distinct_units = indices.iter().all(|&index| {
                    let unit = candidate.components[index].placement.unit;
                    unit > 0 && units.insert(unit)
                });
                if !distinct_units {
                    continue;
                }
                let leader = candidate.components[indices[0]].id;
                for &index in indices {
                    regroup_leader.insert(candidate.components[index].id, leader);
                }
            }
        }
        let mut order: Vec<usize> = candidate
            .components
            .iter()
            .enumerate()
            .filter(|(_, component)| scope_set.contains(&component.id))
            .map(|(index, _)| index)
            .collect();
        order.sort_by(|left, right| {
            let a = &candidate.components[*left];
            let b = &candidate.components[*right];
            annotation_prefix(&a.reference_designator)
                .to_lowercase()
                .cmp(&annotation_prefix(&b.reference_designator).to_lowercase())
                .then_with(|| {
                    let page_a = self
                        .sheet_of_component(a.id)
                        .and_then(|sheet| page_numbers.get(&sheet).copied())
                        .unwrap_or(1);
                    let page_b = self
                        .sheet_of_component(b.id)
                        .and_then(|sheet| page_numbers.get(&sheet).copied())
                        .unwrap_or(1);
                    page_a.cmp(&page_b)
                })
                .then_with(|| match options.sort_order {
                    AnnotationSortOrder::XPosition => a
                        .placement
                        .position
                        .x
                        .total_cmp(&b.placement.position.x)
                        .then_with(|| a.placement.position.y.total_cmp(&b.placement.position.y)),
                    AnnotationSortOrder::YPosition => a
                        .placement
                        .position
                        .y
                        .total_cmp(&b.placement.position.y)
                        .then_with(|| a.placement.position.x.total_cmp(&b.placement.position.x)),
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        if !regroup_leader.is_empty() {
            let rank: BTreeMap<Uuid, usize> = order
                .iter()
                .enumerate()
                .map(|(position, &index)| (candidate.components[index].id, position))
                .collect();
            let mut groups: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
            for (&member, &leader) in &regroup_leader {
                groups.entry(leader).or_default().push(member);
            }
            regroup_leader.clear();
            for members in groups.values() {
                let leader = *members
                    .iter()
                    .min_by_key(|id| rank.get(id).copied().unwrap_or(usize::MAX))
                    .expect("non-empty regroup group");
                for member in members {
                    regroup_leader.insert(*member, leader);
                }
            }
        }
        let mut kept: BTreeSet<Uuid> = BTreeSet::new();
        if options.mode == AnnotationMode::KeepExisting {
            for &index in &order {
                let component = &candidate.components[index];
                if regroup_leader.get(&component.id).is_some_and(|leader| *leader != component.id) {
                    continue;
                }
                let current = component.reference_designator.trim();
                if annotated_reference_prefix(current).is_some() && used.insert(current.to_string())
                {
                    kept.insert(component.id);
                }
            }
        }
        let mut next_number: BTreeMap<String, u32> = BTreeMap::new();
        let mut group_references: BTreeMap<Uuid, String> = BTreeMap::new();
        let mut changed = 0usize;
        for index in order {
            let component_id = candidate.components[index].id;
            let leader = regroup_leader.get(&component_id).copied();
            if let Some(leader) = leader
                && leader != component_id
                && let Some(reference) = group_references.get(&leader).cloned()
            {
                let path = self.component_instance_path(component_id);
                let component = &mut candidate.components[index];
                if component.reference_designator != reference {
                    set_component_reference(component, path.as_deref(), &reference);
                    changed += 1;
                }
                continue;
            }
            let (current, page, kept_existing) = {
                let component = &candidate.components[index];
                let page = self
                    .sheet_of_component(component.id)
                    .and_then(|sheet| page_numbers.get(&sheet).copied())
                    .unwrap_or(1);
                (
                    component.reference_designator.trim().to_string(),
                    page,
                    kept.contains(&component.id),
                )
            };
            if kept_existing {
                if let Some(leader) = leader {
                    group_references.insert(
                        leader,
                        candidate.components[index].reference_designator.trim().to_string(),
                    );
                }
                continue;
            }
            let prefix = annotation_prefix(&current);
            let min = match options.numbering {
                AnnotationNumbering::FirstFreeAfterStart => options.start_number.saturating_add(1),
                AnnotationNumbering::FirstFreeAfterSheet100 => {
                    page.saturating_mul(100).saturating_add(1)
                }
                AnnotationNumbering::FirstFreeAfterSheet1000 => {
                    page.saturating_mul(1000).saturating_add(1)
                }
            };
            let mut number = next_number.get(&prefix).copied().map_or(min, |value| value.max(min));
            let reference = loop {
                let generated = format!("{prefix}{number}");
                if generated.chars().count() <= REFERENCE_MAX_LEN && !used.contains(&generated) {
                    used.insert(generated.clone());
                    next_number.insert(prefix.clone(), number.saturating_add(1));
                    break generated;
                }
                let Some(next) = number.checked_add(1) else {
                    return Err(SchematicEditError::InvalidReference);
                };
                number = next;
            };
            if let Some(leader) = leader {
                group_references.insert(leader, reference.clone());
            }
            let path = self.component_instance_path(component_id);
            let component = &mut candidate.components[index];
            if component.reference_designator == reference {
                continue;
            }
            set_component_reference(component, path.as_deref(), &reference);
            changed += 1;
        }
        if changed > 0 {
            self.commit_candidate(candidate);
        }
        Ok(changed)
    }

    /// Reset references in scope to their unannotated form, for example `R?`.
    ///
    /// Changes commit as one undoable edit; a no-op adds no history.
    pub fn clear_annotation(
        &mut self,
        scope: AnnotationScope,
    ) -> Result<usize, SchematicEditError> {
        let ids = self.annotation_scope_ids(scope)?;
        let scope_set: BTreeSet<Uuid> = ids.into_iter().collect();
        let mut candidate = self.data.clone();
        let mut changed = 0usize;
        for component in &mut candidate.components {
            if !scope_set.contains(&component.id) {
                continue;
            }
            let reference = format!("{}?", annotation_prefix(&component.reference_designator));
            if component.reference_designator == reference {
                continue;
            }
            let path = self.component_instance_path(component.id);
            set_component_reference(component, path.as_deref(), &reference);
            changed += 1;
        }
        if changed > 0 {
            self.commit_candidate(candidate);
        }
        Ok(changed)
    }

    fn annotation_scope_ids(
        &self,
        scope: AnnotationScope,
    ) -> Result<Vec<Uuid>, SchematicEditError> {
        match scope {
            AnnotationScope::EntireSchematic => {
                Ok(self.data.components.iter().map(|component| component.id).collect())
            }
            AnnotationScope::CurrentSheet => {
                let active = self.active_sheet_id();
                Ok(self
                    .data
                    .components
                    .iter()
                    .filter(|component| self.sheet_of_component(component.id) == active)
                    .map(|component| component.id)
                    .collect())
            }
            AnnotationScope::SelectedItems => {
                let ids: Vec<Uuid> = self
                    .selections
                    .iter()
                    .filter_map(|selection| match selection {
                        SchematicSelection::Component(id) => Some(*id),
                        _ => None,
                    })
                    .filter(|id| self.data.components.iter().any(|component| component.id == *id))
                    .collect();
                if ids.is_empty() { Err(SchematicEditError::NoSelection) } else { Ok(ids) }
            }
        }
    }

    /// Increment annotated references from `start_reference` by `increment`.
    ///
    /// Only symbols with the same reference prefix and a number at or above
    /// the start number change. The scope is either the active sheet or every
    /// sheet. Leading zero width in the number is preserved.
    pub(crate) fn increment_annotations(
        &mut self,
        start_reference: &str,
        increment: u32,
        all_sheets: bool,
    ) -> Result<usize, SchematicEditError> {
        let trimmed_start = start_reference.trim();
        let (prefix, start_number) =
            split_reference(trimmed_start).ok_or(SchematicEditError::InvalidReference)?;
        let start_digits = trimmed_start.len() - prefix.len();
        if increment == 0 {
            return Ok(0);
        }
        let active = self.active_sheet_id();
        let mut candidate = self.data.clone();
        let mut changed = 0usize;
        for component in &mut candidate.components {
            if !all_sheets && self.sheet_of_component(component.id) != active {
                continue;
            }
            let trimmed = component.reference_designator.trim();
            let Some((component_prefix, number)) = split_reference(trimmed) else {
                continue;
            };
            if component_prefix != prefix || number < start_number {
                continue;
            }
            let Some(next) = number.checked_add(increment) else {
                continue;
            };
            let width = (trimmed.len() - component_prefix.len()).max(start_digits);
            let digits = format!("{next:0width$}");
            let reference = format!("{prefix}{digits}");
            if reference.chars().count() > REFERENCE_MAX_LEN
                || reference == component.reference_designator
            {
                continue;
            }
            let path = self.component_instance_path(component.id);
            set_component_reference(component, path.as_deref(), &reference);
            changed += 1;
        }
        if changed > 0 {
            self.commit_candidate(candidate);
        }
        Ok(changed)
    }

    /// Update placed symbols and optional fields from the project catalog.
    ///
    /// With `selected_only`, only selected components are considered. Library
    /// entries that are not in the catalog are reported without changing the
    /// document. Changes commit as one undoable edit; a no-op adds no history.
    pub fn update_symbols_from_catalog(
        &mut self,
        catalog: &SymbolCatalog,
        selected_only: bool,
        update_value: bool,
        update_footprint: bool,
    ) -> Result<SymbolUpdateReport, SchematicEditError> {
        let indices: Vec<usize> = if selected_only {
            let ids: BTreeSet<Uuid> = self
                .selections
                .iter()
                .filter_map(|selection| match selection {
                    SchematicSelection::Component(id) => Some(*id),
                    _ => None,
                })
                .collect();
            if ids.is_empty() {
                return Err(SchematicEditError::NoSelection);
            }
            self.data
                .components
                .iter()
                .enumerate()
                .filter(|(_, component)| ids.contains(&component.id))
                .map(|(index, _)| index)
                .collect()
        } else {
            (0..self.data.components.len()).collect()
        };
        let mut report = SymbolUpdateReport::default();
        let mut candidate = self.data.clone();
        let mut changed = false;
        for index in indices {
            let key = component_library_key(&candidate.components[index]);
            match apply_catalog_symbol_update(
                &mut candidate,
                catalog,
                index,
                update_value,
                update_footprint,
            ) {
                CatalogUpdateOutcome::Updated { symbol_updated } => {
                    changed = true;
                    report.updated += 1;
                    if symbol_updated {
                        report.symbols += 1;
                    }
                }
                CatalogUpdateOutcome::Unchanged => {}
                CatalogUpdateOutcome::Missing => {
                    let missing =
                        if key.is_empty() { "(empty library link)".to_string() } else { key };
                    if !report.missing.contains(&missing) {
                        report.missing.push(missing);
                    }
                }
            }
        }
        if changed {
            self.commit_candidate(candidate);
        }
        Ok(report)
    }

    /// Update one component and its embedded symbol from the catalog.
    pub(crate) fn update_component_from_catalog(
        &mut self,
        catalog: &SymbolCatalog,
        component_id: Uuid,
        update_value: bool,
        update_footprint: bool,
    ) -> Result<SymbolUpdateReport, SchematicEditError> {
        let index = self
            .data
            .components
            .iter()
            .position(|component| component.id == component_id)
            .ok_or(SchematicEditError::MissingComponent)?;
        let key = component_library_key(&self.data.components[index]);
        let mut candidate = self.data.clone();
        let mut report = SymbolUpdateReport::default();
        match apply_catalog_symbol_update(
            &mut candidate,
            catalog,
            index,
            update_value,
            update_footprint,
        ) {
            CatalogUpdateOutcome::Updated { symbol_updated } => {
                self.commit_candidate(candidate);
                report.updated = 1;
                if symbol_updated {
                    report.symbols = 1;
                }
            }
            CatalogUpdateOutcome::Unchanged => {}
            CatalogUpdateOutcome::Missing => {
                report.missing.push(if key.is_empty() {
                    "(empty library link)".to_string()
                } else {
                    key
                });
            }
        }
        Ok(report)
    }

    /// Change component library links and embed the new catalog definitions.
    ///
    /// `links` holds `(old link, new link)` pairs. Every changed link must
    /// exist in the catalog; otherwise nothing changes and the missing links
    /// are returned. Changes commit as one undoable edit.
    pub(crate) fn bulk_edit_symbol_links(
        &mut self,
        catalog: &SymbolCatalog,
        links: &[(String, String)],
    ) -> Result<SymbolUpdateReport, SchematicEditError> {
        let mut replacements: BTreeMap<String, String> = BTreeMap::new();
        let mut report = SymbolUpdateReport::default();
        for (old_link, new_link) in links {
            let old_link = old_link.trim();
            let new_link = new_link.trim();
            if old_link == new_link {
                continue;
            }
            if catalog.find(new_link).is_none() {
                if !report.missing.contains(&new_link.to_string()) {
                    report.missing.push(new_link.to_string());
                }
                continue;
            }
            replacements.insert(old_link.to_string(), new_link.to_string());
        }
        if !report.missing.is_empty() || replacements.is_empty() {
            return Ok(report);
        }
        let mut candidate = self.data.clone();
        let mut embedded_links: BTreeSet<String> = BTreeSet::new();
        let mut changed = false;
        for index in 0..candidate.components.len() {
            let current = component_library_key(&candidate.components[index]);
            let Some(new_link) = replacements.get(&current) else {
                continue;
            };
            if new_link == &current {
                continue;
            }
            let Some(entry) = catalog.find(new_link) else {
                continue;
            };
            if embedded_links.insert(new_link.clone()) {
                let embedded = entry.symbol.clone();
                kicad_parser::set_embedded_symbol(&mut candidate, &embedded);
                report.symbols += 1;
            }
            let component = &mut candidate.components[index];
            component.library_id = new_link.clone();
            component.lib_name.clear();
            component.symbol_id = Uuid::new_v5(
                &Uuid::NAMESPACE_OID,
                format!("kicad-schematic-symbol|{new_link}").as_bytes(),
            );
            report.updated += 1;
            changed = true;
        }
        if changed {
            self.commit_candidate(candidate);
        }
        Ok(report)
    }

    /// Change symbols to another catalog symbol, keeping placement and fields.
    ///
    /// With `selected_only`, only selected components change; otherwise every
    /// component that uses a different link changes. The new link must exist
    /// in the catalog; otherwise nothing changes and the missing link is
    /// returned. Changes commit as one undoable edit.
    pub fn change_symbols(
        &mut self,
        catalog: &SymbolCatalog,
        new_link: &str,
        selected_only: bool,
    ) -> Result<SymbolUpdateReport, SchematicEditError> {
        let new_link = new_link.trim();
        let mut report = SymbolUpdateReport::default();
        if catalog.find(new_link).is_none() {
            report.missing.push(new_link.to_string());
            return Ok(report);
        }
        let scope: BTreeSet<Uuid> = if selected_only {
            let ids: BTreeSet<Uuid> = self
                .selections
                .iter()
                .filter_map(|selection| match selection {
                    SchematicSelection::Component(id) => Some(*id),
                    _ => None,
                })
                .collect();
            if ids.is_empty() {
                return Err(SchematicEditError::NoSelection);
            }
            ids
        } else {
            self.data.components.iter().map(|component| component.id).collect()
        };
        let entry = catalog.find(new_link).expect("validated catalog link");
        let mut candidate = self.data.clone();
        let scope_changed = candidate.components.iter().any(|component| {
            scope.contains(&component.id) && component_library_key(component) != new_link
        });
        if scope_changed {
            kicad_parser::set_embedded_symbol(&mut candidate, &entry.symbol);
            report.symbols += 1;
        }
        let mut changed = false;
        for component in &mut candidate.components {
            if !scope.contains(&component.id) || component_library_key(component) == new_link {
                continue;
            }
            component.library_id = new_link.to_string();
            component.lib_name.clear();
            component.symbol_id = Uuid::new_v5(
                &Uuid::NAMESPACE_OID,
                format!("kicad-schematic-symbol|{new_link}").as_bytes(),
            );
            report.updated += 1;
            changed = true;
        }
        if changed {
            self.commit_candidate(candidate);
        }
        Ok(report)
    }

    pub fn copy_selection(&mut self) -> Result<usize, SchematicEditError> {
        if self.selections.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[root];
        let mut clipboard = SchematicClipboard::default();
        let mut origin: Option<Point> = None;
        let mut include = |point: Point| {
            if point.x.is_finite() && point.y.is_finite() {
                origin = Some(match origin {
                    None => point,
                    Some(current) => Point::new(current.x.min(point.x), current.y.min(point.y)),
                });
            }
        };
        for selection in self.selections.clone() {
            match selection {
                SchematicSelection::Component(id) => {
                    let component = self
                        .data
                        .components
                        .iter()
                        .find(|component| component.id == id)
                        .ok_or(SchematicEditError::MissingComponent)?;
                    include(component.placement.position);
                    clipboard.components.push(component.clone());
                }
                SchematicSelection::Wire(id) => {
                    let wire = sheet
                        .wires
                        .iter()
                        .find(|wire| wire.id == id)
                        .ok_or(SchematicEditError::MissingWire)?;
                    for point in &wire.points {
                        include(*point);
                    }
                    clipboard.wires.push(wire.clone());
                }
                SchematicSelection::Bus(id) => {
                    let bus = sheet
                        .buses
                        .iter()
                        .find(|bus| bus.id == id)
                        .ok_or(SchematicEditError::MissingWire)?;
                    for point in &bus.points {
                        include(*point);
                    }
                    clipboard.buses.push(bus.clone());
                }
                SchematicSelection::BusEntry(id) => {
                    let entry = sheet
                        .bus_entries
                        .iter()
                        .find(|entry| entry.id == id)
                        .ok_or(SchematicEditError::MissingWire)?;
                    include(entry.position);
                    include(entry.end());
                    clipboard.bus_entries.push(entry.clone());
                }
                SchematicSelection::SheetGraphic(id) => {
                    let graphic = sheet
                        .graphics
                        .iter()
                        .find(|item| item.id() == id)
                        .ok_or(SchematicEditError::NoSelection)?;
                    if let Some([x0, y0, x1, y1]) = sheet_graphic_bounds(graphic) {
                        include(Point::new(x0, y0));
                        include(Point::new(x1, y1));
                    }
                    clipboard.graphics.push(graphic.clone());
                }
                SchematicSelection::Junction(id) => {
                    let junction = sheet
                        .junctions
                        .iter()
                        .find(|junction| junction.id == id)
                        .ok_or(SchematicEditError::MissingJunction)?;
                    include(junction.position);
                    clipboard.junctions.push(junction.clone());
                }
                SchematicSelection::NoConnect(id) => {
                    let no_connect = sheet
                        .no_connects
                        .iter()
                        .find(|no_connect| no_connect.id == id)
                        .ok_or(SchematicEditError::MissingNoConnect)?;
                    include(no_connect.position);
                    clipboard.no_connects.push(no_connect.clone());
                }
                SchematicSelection::Label(id) => {
                    let label = sheet
                        .labels
                        .iter()
                        .find(|label| label.id == id)
                        .ok_or(SchematicEditError::MissingLabel)?;
                    include(Point::new(label.position.x, label.position.y));
                    clipboard.labels.push(label.clone());
                }
                SchematicSelection::DirectiveLabel(id) => {
                    let label = sheet
                        .directive_labels
                        .iter()
                        .find(|label| label.id == id)
                        .ok_or(SchematicEditError::MissingLabel)?;
                    include(label.position);
                    clipboard.directive_labels.push(label.clone());
                }
                SchematicSelection::RuleArea(id) => {
                    let area = sheet
                        .rule_areas
                        .iter()
                        .find(|area| area.id == id)
                        .ok_or(SchematicEditError::NoSelection)?;
                    for point in &area.points {
                        include(*point);
                    }
                    clipboard.rule_areas.push(area.clone());
                }
                SchematicSelection::Pin(_, _) => continue,
            }
        }
        clipboard.origin = origin.unwrap_or_default();
        let count = clipboard.len();
        if count == 0 {
            return Err(SchematicEditError::NoSelection);
        }
        self.clipboard = Some(clipboard);
        Ok(count)
    }

    /// Copy the current selection, then delete it as one undoable edit.
    pub fn cut_selection(&mut self) -> Result<usize, SchematicEditError> {
        let count = self.copy_selection()?;
        self.delete_selection_set()?;
        Ok(count)
    }

    /// Whether the clipboard holds copied objects.
    pub fn has_clipboard(&self) -> bool {
        self.clipboard.as_ref().is_some_and(|clipboard| !clipboard.is_empty())
    }

    /// Copied-object anchor for pointer-anchored paste.
    pub fn clipboard_origin(&self) -> Option<Point> {
        self.clipboard.as_ref().map(SchematicClipboard::origin)
    }

    /// Paste copied objects at `offset` millimetres as one undoable edit.
    ///
    /// The pasted copies get deterministic fresh UUIDs, including UUIDs inside
    /// preserved source nodes. The new copies become the current selection.
    pub fn paste_clipboard(&mut self, offset: Point) -> Result<usize, SchematicEditError> {
        if !offset.x.is_finite() || !offset.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(clipboard) = self.clipboard.clone() else {
            return Err(SchematicEditError::EmptyClipboard);
        };
        if clipboard.is_empty() {
            return Err(SchematicEditError::EmptyClipboard);
        }
        let root = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let root_id = candidate.sheets[root].id;
        let population = candidate.components.len()
            + candidate
                .sheets
                .iter()
                .map(|sheet| {
                    sheet.wires.len()
                        + sheet.buses.len()
                        + sheet.bus_entries.len()
                        + sheet.directive_labels.len()
                        + sheet.rule_areas.len()
                        + sheet.graphics.len()
                        + sheet.junctions.len()
                        + sheet.no_connects.len()
                        + sheet.labels.len()
                })
                .sum::<usize>();
        let seed = format!("{}|{}", self.paste_serial, population);
        let mut pasted = Vec::with_capacity(clipboard.len());
        for component in &clipboard.components {
            let mut copy = component.clone();
            let old_id = copy.id;
            copy.id = remap_clipboard_uuid(root_id, old_id, &seed);
            for pin in &mut copy.pins {
                if let Some(uuid) = pin.uuid {
                    pin.uuid = Some(remap_clipboard_uuid(root_id, uuid, &seed));
                }
            }
            for node in &mut copy.preserved {
                if node.head != "instances" {
                    node.source = remap_uuid_tokens(&node.source, root_id, &seed);
                }
            }
            copy.placement.position = translated(copy.placement.position, offset)?;
            if !copy.translate_property_placements(offset) {
                return Err(SchematicEditError::InvalidPoint);
            }
            let id = copy.id;
            candidate.components.push(copy);
            candidate.sheets[root].components.push(id);
            pasted.push(SchematicSelection::Component(id));
        }
        for wire in &clipboard.wires {
            let mut copy = wire.clone();
            copy.id = remap_clipboard_uuid(root_id, copy.id, &seed);
            for point in &mut copy.points {
                *point = translated(*point, offset)?;
            }
            for node in &mut copy.preserved {
                node.source = remap_uuid_tokens(&node.source, root_id, &seed);
            }
            let id = copy.id;
            candidate.sheets[root].wires.push(copy);
            pasted.push(SchematicSelection::Wire(id));
        }
        for bus in &clipboard.buses {
            let mut copy = bus.clone();
            copy.id = remap_clipboard_uuid(root_id, copy.id, &seed);
            for point in &mut copy.points {
                *point = translated(*point, offset)?;
            }
            for node in &mut copy.preserved {
                node.source = remap_uuid_tokens(&node.source, root_id, &seed);
            }
            let id = copy.id;
            candidate.sheets[root].buses.push(copy);
            pasted.push(SchematicSelection::Bus(id));
        }
        for entry in &clipboard.bus_entries {
            let mut copy = entry.clone();
            copy.id = remap_clipboard_uuid(root_id, copy.id, &seed);
            copy.position = translated(copy.position, offset)?;
            for node in &mut copy.preserved {
                node.source = remap_uuid_tokens(&node.source, root_id, &seed);
            }
            let id = copy.id;
            candidate.sheets[root].bus_entries.push(copy);
            pasted.push(SchematicSelection::BusEntry(id));
        }
        for graphic in &clipboard.graphics {
            let mut copy = graphic.clone();
            let id = remap_clipboard_uuid(root_id, copy.id(), &seed);
            set_sheet_graphic_id(&mut copy, id);
            if !translate_sheet_graphic(&mut copy, offset) {
                return Err(SchematicEditError::InvalidPoint);
            }
            for node in sheet_graphic_preserved_mut(&mut copy) {
                node.source = remap_uuid_tokens(&node.source, root_id, &seed);
            }
            candidate.sheets[root].graphics.push(copy);
            pasted.push(SchematicSelection::SheetGraphic(id));
        }
        for junction in &clipboard.junctions {
            let mut copy = junction.clone();
            copy.id = remap_clipboard_uuid(root_id, copy.id, &seed);
            copy.position = translated(copy.position, offset)?;
            for node in &mut copy.preserved {
                node.source = remap_uuid_tokens(&node.source, root_id, &seed);
            }
            let id = copy.id;
            candidate.sheets[root].junctions.push(copy);
            pasted.push(SchematicSelection::Junction(id));
        }
        for no_connect in &clipboard.no_connects {
            let mut copy = no_connect.clone();
            copy.id = remap_clipboard_uuid(root_id, copy.id, &seed);
            copy.position = translated(copy.position, offset)?;
            for node in &mut copy.preserved {
                node.source = remap_uuid_tokens(&node.source, root_id, &seed);
            }
            let id = copy.id;
            candidate.sheets[root].no_connects.push(copy);
            pasted.push(SchematicSelection::NoConnect(id));
        }
        for label in &clipboard.labels {
            let mut copy = label.clone();
            copy.id = remap_clipboard_uuid(root_id, copy.id, &seed);
            let position = translated(Point::new(copy.position.x, copy.position.y), offset)?;
            copy.position.x = position.x;
            copy.position.y = position.y;
            for node in &mut copy.preserved {
                node.source = remap_uuid_tokens(&node.source, root_id, &seed);
            }
            let id = copy.id;
            candidate.sheets[root].labels.push(copy);
            pasted.push(SchematicSelection::Label(id));
        }
        for directive in &clipboard.directive_labels {
            let mut copy = directive.clone();
            copy.id = remap_clipboard_uuid(root_id, copy.id, &seed);
            copy.position = translated(copy.position, offset)?;
            for node in &mut copy.preserved {
                node.source = remap_uuid_tokens(&node.source, root_id, &seed);
            }
            for field in &mut copy.fields {
                for node in &mut field.preserved {
                    node.source = remap_uuid_tokens(&node.source, root_id, &seed);
                }
            }
            let id = copy.id;
            candidate.sheets[root].directive_labels.push(copy);
            pasted.push(SchematicSelection::DirectiveLabel(id));
        }
        for area in &clipboard.rule_areas {
            let mut copy = area.clone();
            copy.id = remap_clipboard_uuid(root_id, copy.id, &seed);
            for point in &mut copy.points {
                *point = translated(*point, offset)?;
            }
            for node in &mut copy.preserved {
                node.source = remap_uuid_tokens(&node.source, root_id, &seed);
            }
            let id = copy.id;
            candidate.sheets[root].rule_areas.push(copy);
            pasted.push(SchematicSelection::RuleArea(id));
        }
        self.paste_serial = self.paste_serial.wrapping_add(1);
        self.commit_candidate(candidate);
        self.selections = pasted;
        self.tool = SchematicTool::Select;
        Ok(clipboard.len())
    }

    /// Copy and paste the current selection in one undoable edit.
    pub fn duplicate_selection(&mut self, offset: Point) -> Result<usize, SchematicEditError> {
        if self.selections.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        if !offset.x.is_finite() || !offset.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        self.copy_selection()?;
        self.paste_clipboard(offset)
    }

    /// Group the selected objects as one persistent, named group.
    ///
    /// After a click on any member, every member becomes selected. Members
    /// leave any older group. At least two different objects are required.
    pub fn group_selected(&mut self) -> Result<Uuid, SchematicEditError> {
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut members = Vec::new();
        for selection in &self.selections {
            let id = selection_member_id(*selection);
            if !members.contains(&id) {
                members.push(id);
            }
        }
        if members.len() < 2 {
            return Err(SchematicEditError::TooFewSelected { required: 2 });
        }
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        for group in &mut sheet.groups {
            group.members.retain(|member| !members.contains(member));
        }
        sheet.groups.retain(|group| !group.members.is_empty());
        let mut ordinal = sheet.groups.len() + 1;
        let name = loop {
            let candidate_name = format!("Group {ordinal}");
            if !sheet.groups.iter().any(|group| group.name == candidate_name) {
                break candidate_name;
            }
            ordinal += 1;
        };
        let id = Uuid::new_v5(
            &sheet.id,
            format!("kaicad-sheet-group|{name}|{}|{}", members.len(), sheet.groups.len())
                .as_bytes(),
        );
        sheet.groups.push(core::sheet::SheetGroup { id, name, members });
        self.commit_candidate(candidate);
        Ok(id)
    }

    /// Remove every group that contains a selected object as one undoable edit.
    ///
    /// Returns the number of removed groups. A no-op adds no history.
    pub fn ungroup_selected(&mut self) -> Result<usize, SchematicEditError> {
        if self.selections.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let selected: BTreeSet<Uuid> =
            self.selections.iter().map(|selection| selection_member_id(*selection)).collect();
        let mut candidate = self.data.clone();
        let before = candidate.sheets[index].groups.len();
        candidate.sheets[index]
            .groups
            .retain(|group| !group.members.iter().any(|member| selected.contains(member)));
        let removed = before - candidate.sheets[index].groups.len();
        if removed == 0 {
            return Ok(0);
        }
        self.commit_candidate(candidate);
        Ok(removed)
    }

    /// Duplicate the selected objects in a rows by columns array.
    ///
    /// The original objects stay at the top-left cell. Each new copy has fresh
    /// deterministic UUIDs and the whole array is one undoable edit. All copies
    /// stay selected.
    pub fn create_array(
        &mut self,
        rows: usize,
        columns: usize,
        spacing_x: f64,
        spacing_y: f64,
    ) -> Result<usize, SchematicEditError> {
        if rows == 0 || columns == 0 || rows > 50 || columns > 50 || rows * columns <= 1 {
            return Err(SchematicEditError::InvalidPoint);
        }
        if !spacing_x.is_finite() || !spacing_y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        if rows > 1 && spacing_y == 0.0 {
            return Err(SchematicEditError::InvalidPoint);
        }
        if columns > 1 && spacing_x == 0.0 {
            return Err(SchematicEditError::InvalidPoint);
        }
        if self.selections.is_empty() {
            return Err(SchematicEditError::NoSelection);
        }
        self.copy_selection()?;
        let before = self.data.clone();
        let history_len = self.undo_stack.len();
        let mut all_selected = self.selections.clone();
        for row in 0..rows {
            for column in 0..columns {
                if row == 0 && column == 0 {
                    continue;
                }
                let offset = Point::new(column as f64 * spacing_x, row as f64 * spacing_y);
                self.paste_clipboard(offset)?;
                for selection in &self.selections {
                    if !all_selected.contains(selection) {
                        all_selected.push(*selection);
                    }
                }
            }
        }
        let final_data = self.data.clone();
        self.undo_stack.truncate(history_len);
        self.redo_stack.clear();
        self.data = before;
        self.commit_candidate(final_data);
        self.selections = all_selected;
        self.tool = SchematicTool::Select;
        Ok(self.selections.len())
    }

    /// Resolve a wire point, optionally bypassing snapping for this event.
    ///
    /// With snapping enabled, nearby resolved pin connection points, root-sheet
    /// wire endpoints and junctions win over the 1.27 mm grid. KiCad's drawing
    /// tools use Shift for the same temporary override. The resolved point is
    /// shared by preview and commit.
    pub fn resolve_wire_point(
        &self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<Point, SchematicEditError> {
        if !point.x.is_finite() || !point.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        let resolved = if snap_to_grid {
            self.nearest_wire_anchor(point, WIRE_CONNECT_SNAP)
                .unwrap_or_else(|| snap_point(point, self.grid_mm))
        } else {
            point
        };
        if !resolved.x.is_finite() || !resolved.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        Ok(resolved)
    }

    /// Resolve a preview or click point from the last fixed wire vertex.
    ///
    /// Applies the active [`WireLineMode`] constraint. With no pending wire it
    /// behaves like [`resolve_wire_point`](Self::resolve_wire_point).
    pub fn resolve_wire_preview(
        &self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<Point, SchematicEditError> {
        let resolved = self.resolve_wire_point(point, snap_to_grid)?;
        Ok(self
            .pending_points
            .last()
            .map_or(resolved, |start| constrain_wire_point(*start, resolved, self.line_mode)))
    }

    /// Closest connection anchor inside `tolerance`, if one exists.
    fn nearest_wire_anchor(&self, point: Point, tolerance: f64) -> Option<Point> {
        let mut best: Option<(f64, Point)> = None;
        let mut consider = |anchor: Point| {
            if !anchor.x.is_finite() || !anchor.y.is_finite() {
                return;
            }
            let distance = point.distance_to(&anchor);
            if distance <= tolerance
                && best.is_none_or(|(best_distance, _)| distance < best_distance)
            {
                best = Some((distance, anchor));
            }
        };
        let active_id = self.active_sheet_id();
        for component in &self.data.components {
            if self.sheet_of_component(component.id) != active_id {
                continue;
            }
            let Some(symbol) = resolve_schematic_symbol(&self.data, component) else {
                continue;
            };
            for pin in &symbol.pins {
                if !symbol_pin_applies(pin, component) {
                    continue;
                }
                if let Some(connection) = component.placement.pin_connection(pin) {
                    consider(connection);
                }
            }
        }
        if let Some(root) = self.active_sheet() {
            for wire in &root.wires {
                for endpoint in &wire.points {
                    consider(*endpoint);
                }
            }
            for junction in &root.junctions {
                consider(junction.position);
            }
        }
        best.map(|(_, anchor)| anchor)
    }

    /// Snap a wire endpoint to the one grid shared by preview and commit.
    pub fn snap_wire_point(&self, point: Point) -> Result<Point, SchematicEditError> {
        self.resolve_wire_point(point, true)
    }

    /// Start a new grid-snapped wire chain, replacing any pending chain.
    pub fn begin_wire(&mut self, point: Point) -> Result<WireClick, SchematicEditError> {
        self.begin_wire_with_snap(point, true)
    }

    /// Start a new wire chain with an event-specific grid override.
    pub fn begin_wire_with_snap(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_wire_point(point, snap_to_grid)?;
        self.pending_points.clear();
        self.pending_points.push(point);
        self.selections.clear();
        self.tool = SchematicTool::Wire;
        Ok(WireClick::Started)
    }

    /// Handle one click in the continuous wire tool.
    ///
    /// The first click starts a chain. Every later click fixes another vertex
    /// without changing document data or history; call [`finish_wire`](Self::finish_wire)
    /// or double-click to commit the complete chain as one undoable operation.
    pub fn wire_click(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.pending_points.is_empty() {
            return self.begin_wire_with_snap(point, snap_to_grid);
        }
        let point = self.resolve_wire_preview(point, snap_to_grid)?;
        let start = *self.pending_points.last().expect("pending wire has a point");
        if start.x == point.x && start.y == point.y {
            return Err(SchematicEditError::SamePoint);
        }
        self.pending_points.push(point);
        self.selections.clear();
        self.tool = SchematicTool::Wire;
        Ok(WireClick::Continued)
    }

    /// Remove the last fixed vertex without committing or cancelling the chain.
    pub fn undo_last_wire_point(&mut self) -> bool {
        if self.pending_points.len() <= 1 {
            return false;
        }
        self.pending_points.pop();
        true
    }

    /// Finish the pending chain and commit all of its segments in one history step.
    ///
    /// Finishing a start-only chain discards that preview and returns zero.
    pub fn finish_wire(&mut self) -> Result<usize, SchematicEditError> {
        if self.pending_points.is_empty() {
            return Err(SchematicEditError::NotStarted);
        }
        if self.pending_points.len() == 1 {
            self.pending_points.clear();
            return Ok(0);
        }
        let points = self.pending_points.clone();
        self.commit_wire_points(&points)
    }

    /// Compatibility helper: append `point` and immediately finish the chain.
    pub fn add_wire(&mut self, point: Point) -> Result<WireClick, SchematicEditError> {
        if self.pending_points.is_empty() {
            return Err(SchematicEditError::NotStarted);
        }
        let point = self.resolve_wire_preview(point, true)?;
        let start = *self.pending_points.last().expect("pending wire has a point");
        if start.x == point.x && start.y == point.y {
            return Err(SchematicEditError::SamePoint);
        }
        let mut points = self.pending_points.clone();
        points.push(point);
        self.commit_wire_points(&points)?;
        Ok(WireClick::Added)
    }

    /// Discard every uncommitted point in the pending wire chain.
    pub fn cancel_wire(&mut self) {
        self.pending_points.clear();
    }

    /// Start a new grid-snapped bus chain, replacing any pending chain.
    pub fn begin_bus(&mut self, point: Point) -> Result<WireClick, SchematicEditError> {
        self.begin_bus_with_snap(point, true)
    }

    /// Start a new bus chain with an event-specific grid override.
    pub fn begin_bus_with_snap(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_wire_point(point, snap_to_grid)?;
        self.pending_points.clear();
        self.pending_points.push(point);
        self.selections.clear();
        self.tool = SchematicTool::Bus;
        Ok(WireClick::Started)
    }

    /// Handle one click in the continuous bus tool.
    pub fn bus_click(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.pending_points.is_empty() {
            return self.begin_bus_with_snap(point, snap_to_grid);
        }
        let point = self.resolve_wire_preview(point, snap_to_grid)?;
        let start = *self.pending_points.last().expect("pending bus has a point");
        if start.x == point.x && start.y == point.y {
            return Err(SchematicEditError::SamePoint);
        }
        self.pending_points.push(point);
        self.selections.clear();
        self.tool = SchematicTool::Bus;
        Ok(WireClick::Continued)
    }

    /// Finish the pending bus chain and commit all segments in one history step.
    pub fn finish_bus(&mut self) -> Result<usize, SchematicEditError> {
        if self.pending_points.is_empty() {
            return Err(SchematicEditError::NotStarted);
        }
        if self.pending_points.len() == 1 {
            self.pending_points.clear();
            return Ok(0);
        }
        let points = self.pending_points.clone();
        self.commit_bus_points(&points)
    }

    fn commit_bus_points(&mut self, points: &[Point]) -> Result<usize, SchematicEditError> {
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        for segment in points.windows(2) {
            let [start, end] = segment else { unreachable!("a bus segment has two endpoints") };
            if [start.x, start.y, end.x, end.y].iter().any(|value| !value.is_finite()) {
                return Err(SchematicEditError::InvalidPoint);
            }
            if start.x == end.x && start.y == end.y {
                return Err(SchematicEditError::SamePoint);
            }
            let id = Uuid::new_v5(
                &sheet.id,
                format!(
                    "kaicad-schematic-bus|{}|{}|{}|{}|{}",
                    start.x,
                    start.y,
                    end.x,
                    end.y,
                    sheet.buses.len()
                )
                .as_bytes(),
            );
            sheet.buses.push(Bus { id, points: vec![*start, *end], preserved: Vec::new() });
        }
        let segments = points.len().saturating_sub(1);
        self.commit_candidate(candidate);
        self.tool = SchematicTool::Bus;
        Ok(segments)
    }

    /// Place one bus member with an auto-generated entry, wire and local label.
    ///
    /// `target` is the desired label location on the active sheet. The bus
    /// entry starts on the bus network connected to `bus_id` nearest to the
    /// target. Its diagonal stroke points toward the target, and a straight or
    /// L-shaped wire joins the entry end to the target. All three objects are
    /// one undo step. The wire tool then continues from the label location.
    pub fn unfold_bus_member(
        &mut self,
        bus_id: Uuid,
        target: Point,
        member: &str,
    ) -> Result<Uuid, SchematicEditError> {
        let member = member.trim();
        if member.is_empty() || member.chars().count() > LABEL_NAME_MAX_LEN {
            return Err(SchematicEditError::InvalidLabelName);
        }
        let target = self.snap_wire_point(target)?;
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet_id = self.data.sheets[index].id;
        let members = schematic::bus_members_for_bus(&self.data, sheet_id, bus_id)
            .ok_or(SchematicEditError::MissingWire)?;
        if !members.iter().any(|candidate| candidate == member) {
            return Err(SchematicEditError::MissingWire);
        }
        let sheet = &self.data.sheets[index];
        let buses = connected_bus_lines(sheet, bus_id);
        if buses.is_empty() {
            return Err(SchematicEditError::MissingWire);
        }
        let mut nearest: Option<(f64, Point)> = None;
        for bus in &buses {
            if let Some((distance, point)) = nearest_point_on_polyline(&bus.points, target) {
                if nearest.is_none_or(|(best, _)| distance < best) {
                    nearest = Some((distance, point));
                }
            }
        }
        let (_, bus_point) = nearest.ok_or(SchematicEditError::MissingWire)?;
        let sign_x = if target.x < bus_point.x { -1.0 } else { 1.0 };
        let sign_y = if target.y < bus_point.y { -1.0 } else { 1.0 };
        let mut size = Point::new(sign_x * BUS_ENTRY_SIZE, sign_y * BUS_ENTRY_SIZE);
        let mut entry_end = Point::new(bus_point.x + size.x, bus_point.y + size.y);
        if entry_end == target {
            size.x = -size.x;
            entry_end = Point::new(bus_point.x + size.x, bus_point.y + size.y);
        }
        let mut wire_points = vec![entry_end];
        if entry_end.x != target.x && entry_end.y != target.y {
            wire_points.push(Point::new(target.x, entry_end.y));
        }
        if wire_points.last().copied() != Some(target) {
            wire_points.push(target);
        }
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        let entry_id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-bus-entry|{}|{}|{}|{}|{}|unfold",
                bus_point.x,
                bus_point.y,
                size.x,
                size.y,
                sheet.bus_entries.len()
            )
            .as_bytes(),
        );
        sheet.bus_entries.push(BusEntry {
            id: entry_id,
            position: bus_point,
            size,
            preserved: Vec::new(),
        });
        let wire_id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-wire|unfold|{}|{}|{}|{}|{}",
                target.x,
                target.y,
                member,
                sheet.id,
                sheet.wires.len()
            )
            .as_bytes(),
        );
        sheet.wires.push(Wire { id: wire_id, points: wire_points, preserved: Vec::new() });
        let label_id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-label|local|{}|{}|{}|{}",
                target.x,
                target.y,
                member,
                sheet.labels.len()
            )
            .as_bytes(),
        );
        sheet.labels.push(Label {
            id: label_id,
            name: member.to_string(),
            label_type: LabelType::Local,
            position: LabelPosition { x: target.x, y: target.y, rotation: 0.0 },
            preserved: Vec::new(),
        });
        self.commit_candidate(candidate);
        self.selections.clear();
        self.selections.push(SchematicSelection::Label(label_id));
        self.pending_points.clear();
        self.pending_points.push(target);
        self.tool = SchematicTool::Wire;
        Ok(label_id)
    }

    /// Place a grid-snapped wire-to-bus entry as one undoable edit.
    pub fn place_bus_entry(
        &mut self,
        position: Point,
        size: Point,
    ) -> Result<Uuid, SchematicEditError> {
        if !size.x.is_finite() || !size.y.is_finite() || (size.x == 0.0 && size.y == 0.0) {
            return Err(SchematicEditError::InvalidPoint);
        }
        let position = self.snap_wire_point(position)?;
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        let id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-bus-entry|{}|{}|{}|{}|{}",
                position.x,
                position.y,
                size.x,
                size.y,
                sheet.bus_entries.len()
            )
            .as_bytes(),
        );
        sheet.bus_entries.push(BusEntry { id, position, size, preserved: Vec::new() });
        self.commit_candidate(candidate);
        Ok(id)
    }

    /// Place a grid-snapped directive label on the active sheet.
    ///
    /// The new label starts with empty `Net Class` and `Component Class`
    /// fields, ready for editing in the Properties pane.
    pub fn place_directive_label(&mut self, point: Point) -> Result<Uuid, SchematicEditError> {
        let position = self.snap_wire_point(point)?;
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-directive-label|{}|{}|{}",
                position.x,
                position.y,
                sheet.directive_labels.len()
            )
            .as_bytes(),
        );
        let mut candidate = self.data.clone();
        candidate.sheets[index].directive_labels.push(DirectiveLabel {
            id,
            position,
            fields: vec![
                core::sheet::DirectiveField {
                    name: "Net Class".to_string(),
                    value: String::new(),
                    preserved: Vec::new(),
                },
                core::sheet::DirectiveField {
                    name: "Component Class".to_string(),
                    value: String::new(),
                    preserved: Vec::new(),
                },
            ],
            ..DirectiveLabel::default()
        });
        self.commit_candidate(candidate);
        Ok(id)
    }

    /// Place a closed grid-snapped rule area on the active sheet.
    ///
    /// The polygon needs at least three distinct vertices. The closing point is
    /// added automatically, so callers may omit a repeated first point.
    pub fn place_rule_area(&mut self, points: &[Point]) -> Result<Uuid, SchematicEditError> {
        if points.iter().any(|point| !point.x.is_finite() || !point.y.is_finite()) {
            return Err(SchematicEditError::InvalidPoint);
        }
        let mut snapped: Vec<Point> =
            points.iter().map(|point| self.snap_wire_point(*point)).collect::<Result<_, _>>()?;
        if snapped.len() > 1 && snapped.first() == snapped.last() {
            snapped.pop();
        }
        if snapped.len() < 3
            || snapped
                .iter()
                .any(|point| snapped.iter().filter(|other| *other == point).count() > 1)
        {
            return Err(SchematicEditError::SamePoint);
        }
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-rule-area|{}|{}|{}",
                snapped[0].x,
                snapped[0].y,
                sheet.rule_areas.len()
            )
            .as_bytes(),
        );
        let mut candidate = self.data.clone();
        candidate.sheets[index].rule_areas.push(RuleArea {
            id,
            points: snapped,
            ..RuleArea::default()
        });
        self.commit_candidate(candidate);
        Ok(id)
    }

    /// Handle one click in the polygon rule-area tool.
    pub fn rule_area_click(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_sheet_point(point, snap_to_grid)?;
        if let Some(last) = self.pending_points.last().copied()
            && last == point
        {
            return Err(SchematicEditError::SamePoint);
        }
        self.pending_points.push(point);
        self.selections.clear();
        self.tool = SchematicTool::RuleArea;
        Ok(if self.pending_points.len() == 1 { WireClick::Started } else { WireClick::Continued })
    }

    /// Commit the pending rule-area polygon as one undoable edit.
    pub fn finish_rule_area(&mut self) -> Result<usize, SchematicEditError> {
        if self.pending_points.is_empty() {
            return Err(SchematicEditError::NotStarted);
        }
        if self.pending_points.len() < 3 {
            self.pending_points.clear();
            return Ok(0);
        }
        let points = self.pending_points.clone();
        self.place_rule_area(&points)?;
        self.tool = SchematicTool::RuleArea;
        Ok(1)
    }

    /// Place a grid-snapped text note on the active sheet as one undoable edit.
    pub fn place_sheet_text(
        &mut self,
        text: &str,
        point: Point,
    ) -> Result<Uuid, SchematicEditError> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > LABEL_NAME_MAX_LEN {
            return Err(SchematicEditError::InvalidLabelName);
        }
        let position = self.snap_wire_point(point)?;
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = sheet_graphic_uuid(sheet, "text", sheet.graphics.len());
        self.commit_sheet_graphic(SheetGraphic::Text {
            id,
            text: text.to_string(),
            position,
            rotation: 0.0,
            font_size: 1.27,
            preserved: Vec::new(),
        })?;
        Ok(id)
    }

    /// Place an embedded PNG image on the active sheet as one undoable edit.
    pub fn place_sheet_image(
        &mut self,
        position: Point,
        data: &str,
        scale: f64,
    ) -> Result<Uuid, SchematicEditError> {
        if data.trim().is_empty() {
            return Err(SchematicEditError::InvalidPoint);
        }
        if !scale.is_finite() || scale <= 0.0 {
            return Err(SchematicEditError::InvalidPoint);
        }
        let position = self.snap_wire_point(position)?;
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = sheet_graphic_uuid(sheet, "image", sheet.graphics.len());
        self.commit_sheet_graphic(SheetGraphic::Image {
            id,
            position,
            scale,
            rotation: 0.0,
            data: data.to_string(),
            preserved: Vec::new(),
        })?;
        Ok(id)
    }

    /// Place an embedded PNG image at the centre of the active page.
    pub fn place_sheet_image_centered(
        &mut self,
        data: &str,
        scale: f64,
    ) -> Result<Uuid, SchematicEditError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(SchematicEditError::InvalidPoint);
        }
        let (page_width, page_height) = self.page_size_mm();
        let (width, height) = sheet_image_size_mm(data, scale).unwrap_or((0.0, 0.0));
        self.place_sheet_image(
            Point::new((page_width - width) / 2.0, (page_height - height) / 2.0),
            data,
            scale,
        )
    }

    /// Change the scale of the selected embedded image as one undoable edit.
    pub fn set_selected_image_scale(&mut self, scale: f64) -> Result<bool, SchematicEditError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(SchematicSelection::SheetGraphic(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let Some(SheetGraphic::Image { scale: stored, .. }) =
            candidate.sheets[index].graphics.iter_mut().find(|graphic| graphic.id() == id)
        else {
            return Err(SchematicEditError::InvalidComponentPlacement);
        };
        if *stored == scale {
            return Ok(false);
        }
        *stored = scale;
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Place a grid-snapped bordered text box as one undoable edit.
    ///
    /// `start` and `end` are opposite corners. The stored position is the
    /// top-left corner and the size is positive.
    pub fn place_sheet_text_box(
        &mut self,
        text: &str,
        start: Point,
        end: Point,
    ) -> Result<Uuid, SchematicEditError> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > LABEL_NAME_MAX_LEN {
            return Err(SchematicEditError::InvalidLabelName);
        }
        let start = self.snap_wire_point(start)?;
        let end = self.snap_wire_point(end)?;
        if start == end {
            return Err(SchematicEditError::SamePoint);
        }
        let position = Point::new(start.x.min(end.x), start.y.min(end.y));
        let size = Point::new((end.x - start.x).abs(), (end.y - start.y).abs());
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = sheet_graphic_uuid(sheet, "text_box", sheet.graphics.len());
        self.commit_sheet_graphic(SheetGraphic::TextBox {
            id,
            text: text.to_string(),
            position,
            size,
            rotation: 0.0,
            font_size: 1.27,
            width: 0.0,
            fill: false,
            preserved: Vec::new(),
        })?;
        Ok(id)
    }

    /// Place a 2 by 2 text table with an undoable edit.
    pub fn place_sheet_table(&mut self, position: Point) -> Result<Uuid, SchematicEditError> {
        self.place_sheet_table_with_cells(
            position,
            &[vec![String::new(), String::new()], vec![String::new(), String::new()]],
        )
    }

    /// Place a text table from row data as one undoable edit.
    ///
    /// Rows must be non-empty and all have the same column count. Every column
    /// is 20.32 mm wide and every row is 5.08 mm high.
    pub fn place_sheet_table_with_cells(
        &mut self,
        position: Point,
        rows: &[Vec<String>],
    ) -> Result<Uuid, SchematicEditError> {
        let columns = rows.first().map(Vec::len).unwrap_or(0);
        if rows.is_empty() || columns == 0 || columns > 64 || rows.len() > 64 {
            return Err(SchematicEditError::InvalidPoint);
        }
        if rows.iter().any(|row| row.len() != columns) {
            return Err(SchematicEditError::InvalidPoint);
        }
        let position = self.snap_wire_point(position)?;
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = sheet_graphic_uuid(sheet, "table", sheet.graphics.len());
        let cells = rows
            .iter()
            .flat_map(|row| {
                row.iter().map(|text| core::sheet::SheetTableCell {
                    text: text.clone(),
                    ..core::sheet::SheetTableCell::default()
                })
            })
            .collect();
        self.commit_sheet_graphic(SheetGraphic::Table {
            id,
            position,
            column_widths: vec![20.32; columns],
            row_heights: vec![5.08; rows.len()],
            cells,
            border_external: true,
            border_header: true,
            separator_rows: true,
            separator_cols: true,
            border_width: 0.0,
            separator_width: 0.0,
            preserved: Vec::new(),
        })?;
        Ok(id)
    }

    /// Replace the selected table's cells from tab-separated rows.
    ///
    /// Rows are separated by newlines and columns by tabs. The shape must match
    /// the current table so no cells are added or removed.
    pub fn set_selected_table_text(&mut self, text: &str) -> Result<bool, SchematicEditError> {
        let Some(SchematicSelection::SheetGraphic(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let Some(SheetGraphic::Table { column_widths, row_heights, .. }) =
            self.data.sheets[index].graphics.iter().find(|graphic| graphic.id() == id)
        else {
            return Err(SchematicEditError::InvalidPoint);
        };
        let columns = column_widths.len();
        let rows = row_heights.len();
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() != rows {
            return Err(SchematicEditError::InvalidPoint);
        }
        let mut values = Vec::with_capacity(rows * columns);
        for line in lines {
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() != columns {
                return Err(SchematicEditError::InvalidPoint);
            }
            values.extend(fields.into_iter().map(str::to_string));
        }
        let mut candidate = self.data.clone();
        let Some(graphic) =
            candidate.sheets[index].graphics.iter_mut().find(|graphic| graphic.id() == id)
        else {
            return Err(SchematicEditError::NoSelection);
        };
        let SheetGraphic::Table { cells, .. } = graphic else {
            return Err(SchematicEditError::InvalidPoint);
        };
        let mut changed = false;
        for (cell, value) in cells.iter_mut().zip(values) {
            if cell.text != value {
                cell.text = value;
                changed = true;
            }
        }
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Change one cell of the selected table as one undoable edit.
    pub fn set_selected_table_cell(
        &mut self,
        row: usize,
        column: usize,
        text: &str,
    ) -> Result<bool, SchematicEditError> {
        let Some(SchematicSelection::SheetGraphic(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let Some(graphic) =
            candidate.sheets[index].graphics.iter_mut().find(|graphic| graphic.id() == id)
        else {
            return Err(SchematicEditError::NoSelection);
        };
        let Some(changed) = graphic.set_table_cell_text(row, column, text) else {
            return Err(SchematicEditError::InvalidPoint);
        };
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Handle one click in the two-click text box tool.
    pub fn text_box_click(
        &mut self,
        text: &str,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_sheet_point(point, snap_to_grid)?;
        if self.pending_points.is_empty() {
            self.pending_points.push(point);
            self.selections.clear();
            self.tool = SchematicTool::TextBox;
            return Ok(WireClick::Started);
        }
        let start = self.pending_points[0];
        if start == point {
            return Err(SchematicEditError::SamePoint);
        }
        self.selections.clear();
        self.place_sheet_text_box(text, start, point)?;
        self.tool = SchematicTool::TextBox;
        Ok(WireClick::Added)
    }

    /// Place a cubic Bezier curve on the active sheet as one undoable edit.
    pub fn place_sheet_bezier(&mut self, points: &[Point]) -> Result<Uuid, SchematicEditError> {
        if points.len() < 4
            || points.iter().any(|point| !point.x.is_finite() || !point.y.is_finite())
        {
            return Err(SchematicEditError::InvalidPoint);
        }
        if points.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(SchematicEditError::SamePoint);
        }
        let points: Vec<Point> =
            points.iter().map(|point| self.snap_wire_point(*point)).collect::<Result<_, _>>()?;
        if points.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(SchematicEditError::SamePoint);
        }
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = sheet_graphic_uuid(sheet, "bezier", sheet.graphics.len());
        self.commit_sheet_graphic(SheetGraphic::Bezier {
            id,
            points,
            width: 0.0,
            fill: false,
            preserved: Vec::new(),
        })?;
        Ok(id)
    }

    /// Handle one click in the four-click cubic Bezier tool.
    pub fn bezier_click(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_sheet_point(point, snap_to_grid)?;
        if let Some(last) = self.pending_points.last().copied()
            && last == point
        {
            return Err(SchematicEditError::SamePoint);
        }
        self.pending_points.push(point);
        self.selections.clear();
        self.tool = SchematicTool::Bezier;
        if self.pending_points.len() < 4 {
            return Ok(if self.pending_points.len() == 1 {
                WireClick::Started
            } else {
                WireClick::Continued
            });
        }
        let points = std::mem::take(&mut self.pending_points);
        self.place_sheet_bezier(&points)?;
        self.tool = SchematicTool::Bezier;
        Ok(WireClick::Added)
    }

    /// Place a polyline or line on the active sheet as one undoable edit.
    pub fn place_sheet_polyline(&mut self, points: &[Point]) -> Result<Uuid, SchematicEditError> {
        if points.len() < 2
            || points.iter().any(|point| !point.x.is_finite() || !point.y.is_finite())
        {
            return Err(SchematicEditError::InvalidPoint);
        }
        if points.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(SchematicEditError::SamePoint);
        }
        let points: Vec<Point> =
            points.iter().map(|point| self.snap_wire_point(*point)).collect::<Result<_, _>>()?;
        if points.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(SchematicEditError::SamePoint);
        }
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = sheet_graphic_uuid(sheet, "polyline", sheet.graphics.len());
        self.commit_sheet_graphic(SheetGraphic::Polyline {
            id,
            points,
            width: 0.0,
            fill: false,
            preserved: Vec::new(),
        })?;
        Ok(id)
    }

    /// Place a rectangle on the active sheet as one undoable edit.
    pub fn place_sheet_rectangle(
        &mut self,
        start: Point,
        end: Point,
    ) -> Result<Uuid, SchematicEditError> {
        let start = self.snap_wire_point(start)?;
        let end = self.snap_wire_point(end)?;
        if start == end {
            return Err(SchematicEditError::SamePoint);
        }
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = sheet_graphic_uuid(sheet, "rectangle", sheet.graphics.len());
        self.commit_sheet_graphic(SheetGraphic::Rectangle {
            id,
            start,
            end,
            width: 0.0,
            fill: false,
            preserved: Vec::new(),
        })?;
        Ok(id)
    }

    /// Place a circle on the active sheet as one undoable edit.
    pub fn place_sheet_circle(
        &mut self,
        center: Point,
        radius: f64,
    ) -> Result<Uuid, SchematicEditError> {
        if !radius.is_finite() || radius <= 0.0 {
            return Err(SchematicEditError::InvalidPoint);
        }
        let center = self.snap_wire_point(center)?;
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = sheet_graphic_uuid(sheet, "circle", sheet.graphics.len());
        self.commit_sheet_graphic(SheetGraphic::Circle {
            id,
            center,
            radius,
            width: 0.0,
            fill: false,
            preserved: Vec::new(),
        })?;
        Ok(id)
    }

    /// Place a circular arc through three points as one undoable edit.
    pub fn place_sheet_arc(
        &mut self,
        start: Point,
        mid: Point,
        end: Point,
    ) -> Result<Uuid, SchematicEditError> {
        if [start, mid, end].iter().any(|point| !point.x.is_finite() || !point.y.is_finite()) {
            return Err(SchematicEditError::InvalidPoint);
        }
        if start == end || (start == mid && mid == end) {
            return Err(SchematicEditError::SamePoint);
        }
        let start = self.snap_wire_point(start)?;
        let mid = self.snap_wire_point(mid)?;
        let end = self.snap_wire_point(end)?;
        if start == end || (start == mid && mid == end) {
            return Err(SchematicEditError::SamePoint);
        }
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let sheet = &self.data.sheets[index];
        let id = sheet_graphic_uuid(sheet, "arc", sheet.graphics.len());
        self.commit_sheet_graphic(SheetGraphic::Arc {
            id,
            start,
            mid,
            end,
            width: 0.0,
            fill: false,
            preserved: Vec::new(),
        })?;
        Ok(id)
    }

    fn commit_sheet_graphic(&mut self, graphic: SheetGraphic) -> Result<(), SchematicEditError> {
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        candidate.sheets[index].graphics.push(graphic);
        self.commit_candidate(candidate);
        Ok(())
    }

    /// Select one embedded image by UUID.
    pub fn select_sheet_graphic(&mut self, id: Uuid) -> bool {
        let exists = self
            .active_sheet()
            .is_some_and(|sheet| sheet.graphics.iter().any(|graphic| graphic.id() == id));
        if exists {
            self.selections = vec![SchematicSelection::SheetGraphic(id)];
        }
        exists
    }

    /// Resolve a sheet-graphic point to the active grid, or leave it raw.
    pub(crate) fn resolve_sheet_point(
        &self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<Point, SchematicEditError> {
        if !point.x.is_finite() || !point.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        let resolved = if snap_to_grid { snap_point(point, self.grid_mm) } else { point };
        if !resolved.x.is_finite() || !resolved.y.is_finite() {
            return Err(SchematicEditError::InvalidPoint);
        }
        Ok(resolved)
    }

    /// Start a new grid-snapped sheet line chain, replacing any pending chain.
    pub fn begin_line(&mut self, point: Point) -> Result<WireClick, SchematicEditError> {
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_sheet_point(point, true)?;
        self.pending_points.clear();
        self.pending_points.push(point);
        self.selections.clear();
        self.tool = SchematicTool::Line;
        Ok(WireClick::Started)
    }

    /// Handle one click in the continuous sheet-line tool.
    pub fn line_click(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.pending_points.is_empty() {
            let point = self.resolve_sheet_point(point, snap_to_grid)?;
            self.pending_points.push(point);
            self.selections.clear();
            self.tool = SchematicTool::Line;
            return Ok(WireClick::Started);
        }
        let point = self.resolve_sheet_point(point, snap_to_grid)?;
        let start = *self.pending_points.last().expect("pending line has a point");
        if start == point {
            return Err(SchematicEditError::SamePoint);
        }
        self.pending_points.push(point);
        self.selections.clear();
        self.tool = SchematicTool::Line;
        Ok(WireClick::Continued)
    }

    /// Commit the pending sheet line as one polyline in one history step.
    ///
    /// Finishing a start-only chain discards that preview and returns zero.
    pub fn finish_line(&mut self) -> Result<usize, SchematicEditError> {
        if self.pending_points.is_empty() {
            return Err(SchematicEditError::NotStarted);
        }
        if self.pending_points.len() == 1 {
            self.pending_points.clear();
            return Ok(0);
        }
        let points = self.pending_points.clone();
        self.place_sheet_polyline(&points)?;
        self.tool = SchematicTool::Line;
        Ok(1)
    }

    /// Handle one click in the two-click rectangle tool.
    pub fn rectangle_click(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_sheet_point(point, snap_to_grid)?;
        if self.pending_points.is_empty() {
            self.pending_points.push(point);
            self.selections.clear();
            self.tool = SchematicTool::Rectangle;
            return Ok(WireClick::Started);
        }
        let start = self.pending_points[0];
        if start == point {
            return Err(SchematicEditError::SamePoint);
        }
        self.selections.clear();
        self.place_sheet_rectangle(start, point)?;
        self.tool = SchematicTool::Rectangle;
        Ok(WireClick::Added)
    }

    /// Handle one click in the two-click circle tool.
    pub fn circle_click(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_sheet_point(point, snap_to_grid)?;
        if self.pending_points.is_empty() {
            self.pending_points.push(point);
            self.selections.clear();
            self.tool = SchematicTool::Circle;
            return Ok(WireClick::Started);
        }
        let center = self.pending_points[0];
        let radius = center.distance_to(&point);
        if !radius.is_finite() || radius <= 0.0 {
            return Err(SchematicEditError::SamePoint);
        }
        self.selections.clear();
        self.place_sheet_circle(center, radius)?;
        self.tool = SchematicTool::Circle;
        Ok(WireClick::Added)
    }

    /// Handle one click in the three-click start/end/midpoint arc tool.
    pub fn arc_click(
        &mut self,
        point: Point,
        snap_to_grid: bool,
    ) -> Result<WireClick, SchematicEditError> {
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let point = self.resolve_sheet_point(point, snap_to_grid)?;
        match self.pending_points.len() {
            0 => {
                self.pending_points.push(point);
                self.selections.clear();
                self.tool = SchematicTool::Arc;
                Ok(WireClick::Started)
            }
            1 => {
                let start = self.pending_points[0];
                if start == point {
                    return Err(SchematicEditError::SamePoint);
                }
                self.pending_points.push(point);
                self.selections.clear();
                self.tool = SchematicTool::Arc;
                Ok(WireClick::Continued)
            }
            _ => {
                let start = self.pending_points[0];
                let end = self.pending_points[1];
                if start == point || end == point {
                    return Err(SchematicEditError::SamePoint);
                }
                self.selections.clear();
                self.place_sheet_arc(start, point, end)?;
                self.tool = SchematicTool::Arc;
                Ok(WireClick::Added)
            }
        }
    }

    /// The selected bus on the active sheet, if still valid.
    pub fn selected_bus(&self) -> Option<&Bus> {
        let SchematicSelection::Bus(id) = self.selection()? else {
            return None;
        };
        self.active_sheet()?.buses.iter().find(|bus| bus.id == id)
    }

    /// The selected bus entry on the active sheet, if still valid.
    pub fn selected_bus_entry(&self) -> Option<&BusEntry> {
        let SchematicSelection::BusEntry(id) = self.selection()? else {
            return None;
        };
        self.active_sheet()?.bus_entries.iter().find(|entry| entry.id == id)
    }

    /// The selected sheet graphic on the active sheet, if still valid.
    pub fn selected_sheet_graphic(&self) -> Option<&SheetGraphic> {
        let SchematicSelection::SheetGraphic(id) = self.selection()? else {
            return None;
        };
        self.active_sheet()?.graphics.iter().find(|graphic| graphic.id() == id)
    }

    /// Rename the selected text note as one undoable edit.
    pub fn set_selected_sheet_graphic_text(
        &mut self,
        text: &str,
    ) -> Result<bool, SchematicEditError> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > LABEL_NAME_MAX_LEN {
            return Err(SchematicEditError::InvalidLabelName);
        }
        let Some(SchematicSelection::SheetGraphic(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let Some(graphic) =
            candidate.sheets[index].graphics.iter_mut().find(|graphic| graphic.id() == id)
        else {
            return Err(SchematicEditError::NoSelection);
        };
        let (SheetGraphic::Text { text: stored, .. } | SheetGraphic::TextBox { text: stored, .. }) =
            graphic
        else {
            return Err(SchematicEditError::InvalidLabelName);
        };
        if stored == text {
            return Ok(false);
        }
        *stored = text.to_string();
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Edit the selected sheet graphic's stroke, fill, rotation and text size.
    ///
    /// `None` leaves a value unchanged. Width and fill apply to shapes; rotation
    /// and font size apply to text notes. Invalid input fails atomically.
    pub fn set_selected_sheet_graphic_style(
        &mut self,
        width: Option<f64>,
        fill: Option<bool>,
        rotation: Option<f64>,
        font_size: Option<f64>,
    ) -> Result<bool, SchematicEditError> {
        if width.is_some_and(|value| !value.is_finite() || value < 0.0)
            || rotation.is_some_and(|value| !value.is_finite())
            || font_size.is_some_and(|value| !value.is_finite() || value <= 0.0)
        {
            return Err(SchematicEditError::InvalidPoint);
        }
        let Some(SchematicSelection::SheetGraphic(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let Some(graphic) =
            candidate.sheets[index].graphics.iter_mut().find(|graphic| graphic.id() == id)
        else {
            return Err(SchematicEditError::NoSelection);
        };
        let mut changed = false;
        match graphic {
            SheetGraphic::Polyline { width: stored, fill: stored_fill, .. }
            | SheetGraphic::Bezier { width: stored, fill: stored_fill, .. }
            | SheetGraphic::Rectangle { width: stored, fill: stored_fill, .. }
            | SheetGraphic::Circle { width: stored, fill: stored_fill, .. }
            | SheetGraphic::Arc { width: stored, fill: stored_fill, .. } => {
                if rotation.is_some() || font_size.is_some() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                if let Some(value) = width
                    && *stored != value
                {
                    *stored = value;
                    changed = true;
                }
                if let Some(value) = fill
                    && *stored_fill != value
                {
                    *stored_fill = value;
                    changed = true;
                }
            }
            SheetGraphic::Text { rotation: stored_rotation, font_size: stored_size, .. } => {
                if width.is_some() || fill.is_some() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                if let Some(value) = rotation {
                    let normalized = value.rem_euclid(360.0);
                    if *stored_rotation != normalized {
                        *stored_rotation = normalized;
                        changed = true;
                    }
                }
                if let Some(value) = font_size
                    && *stored_size != value
                {
                    *stored_size = value;
                    changed = true;
                }
            }
            SheetGraphic::Image { rotation: stored_rotation, .. } => {
                if width.is_some() || fill.is_some() || font_size.is_some() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                if let Some(value) = rotation {
                    let normalized = value.rem_euclid(360.0);
                    if *stored_rotation != normalized {
                        *stored_rotation = normalized;
                        changed = true;
                    }
                }
            }
            SheetGraphic::Table {
                border_width: stored_width,
                separator_width: stored_separator,
                ..
            } => {
                if fill.is_some() || rotation.is_some() || font_size.is_some() {
                    return Err(SchematicEditError::InvalidPoint);
                }
                if let Some(value) = width {
                    if *stored_width != value {
                        *stored_width = value;
                        changed = true;
                    }
                    if *stored_separator != value {
                        *stored_separator = value;
                        changed = true;
                    }
                }
            }
            SheetGraphic::TextBox {
                width: stored_width,
                fill: stored_fill,
                rotation: stored_rotation,
                font_size: stored_size,
                ..
            } => {
                if let Some(value) = width
                    && *stored_width != value
                {
                    *stored_width = value;
                    changed = true;
                }
                if let Some(value) = fill
                    && *stored_fill != value
                {
                    *stored_fill = value;
                    changed = true;
                }
                if let Some(value) = rotation {
                    let normalized = value.rem_euclid(360.0);
                    if *stored_rotation != normalized {
                        *stored_rotation = normalized;
                        changed = true;
                    }
                }
                if let Some(value) = font_size
                    && *stored_size != value
                {
                    *stored_size = value;
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    fn commit_wire_points(&mut self, points: &[Point]) -> Result<usize, SchematicEditError> {
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        for segment in points.windows(2) {
            let [start, end] = segment else { unreachable!("a wire segment has two endpoints") };
            if [start.x, start.y, end.x, end.y].iter().any(|value| !value.is_finite()) {
                return Err(SchematicEditError::InvalidPoint);
            }
            if start.x == end.x && start.y == end.y {
                return Err(SchematicEditError::SamePoint);
            }
            let id = Uuid::new_v5(
                &sheet.id,
                format!(
                    "kaicad-schematic-wire|{}|{}|{}|{}|{}",
                    start.x,
                    start.y,
                    end.x,
                    end.y,
                    sheet.wires.len()
                )
                .as_bytes(),
            );
            sheet.wires.push(Wire { id, points: vec![*start, *end], preserved: Vec::new() });
        }
        normalize_auto_junctions(sheet, &[]);
        let segments = points.len().saturating_sub(1);
        self.commit_candidate(candidate);
        Ok(segments)
    }

    /// Place a grid-snapped junction on the root sheet as one undoable edit.
    ///
    /// The returned UUID is derived from the root-sheet id, the object kind,
    /// the snapped position and the current junction count, so repeating the
    /// same placement produces the same id.
    pub fn place_junction(&mut self, point: Point) -> Result<Uuid, SchematicEditError> {
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let position = self.snap_wire_point(point)?;
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        let id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-junction|{}|{}|{}",
                position.x,
                position.y,
                sheet.junctions.len()
            )
            .as_bytes(),
        );
        break_wires_at_point(sheet, position);
        sheet.junctions.push(Junction { id, position, preserved: Vec::new() });
        self.commit_candidate(candidate);
        self.selections.clear();
        self.tool = SchematicTool::Junction;
        Ok(id)
    }

    /// Place a grid-snapped no-connect marker on the root sheet as one
    /// undoable edit.
    ///
    /// The returned UUID is derived from the root-sheet id, the object kind,
    /// the snapped position and the current no-connect count.
    pub fn place_no_connect(&mut self, point: Point) -> Result<Uuid, SchematicEditError> {
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let position = self.snap_wire_point(point)?;
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        let id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-no-connect|{}|{}|{}",
                position.x,
                position.y,
                sheet.no_connects.len()
            )
            .as_bytes(),
        );
        sheet.no_connects.push(NoConnect { id, position, preserved: Vec::new() });
        normalize_auto_junctions(sheet, &[]);
        self.commit_candidate(candidate);
        self.selections.clear();
        self.tool = SchematicTool::NoConnect;
        Ok(id)
    }

    /// Toggle a no-connect marker at a grid-snapped point.
    ///
    /// This follows KiCad's single-click placement tool: clicking an empty
    /// point adds a marker, while clicking an existing marker removes it. Both
    /// directions are independent undoable edits.
    pub fn toggle_no_connect(
        &mut self,
        point: Point,
    ) -> Result<NoConnectClick, SchematicEditError> {
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let position = self.snap_wire_point(point)?;
        let existing = self.data.sheets[index]
            .no_connects
            .iter()
            .find(|marker| marker.position.x == position.x && marker.position.y == position.y)
            .map(|marker| marker.id);
        if let Some(id) = existing {
            let mut candidate = self.data.clone();
            candidate.sheets[index].no_connects.retain(|marker| marker.id != id);
            normalize_auto_junctions(&mut candidate.sheets[index], &[]);
            self.commit_candidate(candidate);
            self.selections.clear();
            self.tool = SchematicTool::NoConnect;
            Ok(NoConnectClick::Removed(id))
        } else {
            self.place_no_connect(point).map(NoConnectClick::Placed)
        }
    }

    /// Place a grid-snapped local or global net label as one undoable edit.
    ///
    /// The name is trimmed and must contain between 1 and
    /// `LABEL_NAME_MAX_LEN` characters. Hierarchical and power labels have
    /// no placement tool and are rejected before any data changes. The
    /// returned UUID is derived from the root-sheet id, the label kind, the
    /// snapped position, the name and the current label count.
    pub fn place_label(
        &mut self,
        point: Point,
        label_type: LabelType,
        name: &str,
    ) -> Result<Uuid, SchematicEditError> {
        let tool = match label_type {
            LabelType::Local => SchematicTool::LocalLabel,
            LabelType::Global => SchematicTool::GlobalLabel,
            LabelType::Hierarchical => SchematicTool::HierarchicalLabel,
            LabelType::Power => return Err(SchematicEditError::UnsupportedLabelType),
        };
        let name = name.trim();
        if name.is_empty() || name.chars().count() > LABEL_NAME_MAX_LEN {
            return Err(SchematicEditError::InvalidLabelName);
        }
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let position = self.snap_wire_point(point)?;
        let kind = match label_type {
            LabelType::Local => "local",
            LabelType::Global => "global",
            LabelType::Hierarchical => "hierarchical",
            LabelType::Power => unreachable!("validated label type"),
        };
        let mut candidate = self.data.clone();
        let sheet = &mut candidate.sheets[index];
        let id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-label|{kind}|{}|{}|{}|{}",
                position.x,
                position.y,
                name,
                sheet.labels.len()
            )
            .as_bytes(),
        );
        sheet.labels.push(Label {
            id,
            name: name.to_string(),
            label_type,
            position: LabelPosition { x: position.x, y: position.y, rotation: 0.0 },
            preserved: Vec::new(),
        });
        self.commit_candidate(candidate);
        self.selections.clear();
        self.tool = tool;
        Ok(id)
    }

    /// Place a library symbol on the active sheet as one undoable edit.
    ///
    /// The definition is embedded in the schematic cache when missing. A free
    /// reference is allocated from the symbol's Reference prefix; power symbols
    /// get hidden references and a visible value name.
    pub fn place_symbol(
        &mut self,
        source: &core::Symbol,
        library_id: &str,
        position: Point,
        unit: u32,
        body_style: u32,
    ) -> Result<Uuid, SchematicEditError> {
        let library_id = library_id.trim();
        if library_id.is_empty()
            || !position.x.is_finite()
            || !position.y.is_finite()
            || unit == 0
            || body_style == 0
        {
            return Err(SchematicEditError::InvalidSymbol);
        }
        if !source.pins.is_empty()
            && !source.pins.iter().any(|pin| {
                (pin.unit == 0 || pin.unit == unit)
                    && (pin.body_style == 0 || pin.body_style == body_style)
            })
        {
            return Err(SchematicEditError::InvalidSymbol);
        }
        let index = self.active_sheet_index().ok_or(SchematicEditError::NoRootSheet)?;
        let position = snap_point(position, self.grid_mm);
        let mut candidate = self.data.clone();
        let sheet_id = candidate.sheets[index].id;
        let template = source
            .properties
            .iter()
            .find(|property| property.name == "Reference")
            .map(|property| property.value.as_str())
            .unwrap_or(if source.power { "#PWR" } else { "U" });
        let prefix = symbol_reference_prefix(template, source.power);
        let reference = next_free_reference(&prefix, source.power, &candidate.components);
        if !candidate.symbols.iter().any(|symbol| symbol.name == library_id) {
            let mut embedded = source.clone();
            embedded.name = library_id.to_string();
            embedded.library = library_id.split(':').next().unwrap_or(library_id).to_string();
            embedded.id = Uuid::new_v5(
                &Uuid::NAMESPACE_OID,
                format!("kaicad-library-symbol|{library_id}").as_bytes(),
            );
            candidate.symbols.push(embedded);
        }
        let id = Uuid::new_v5(
            &sheet_id,
            format!(
                "kaicad-place-symbol|{library_id}|{}|{}|{unit}|{body_style}|{}",
                position.x,
                position.y,
                candidate.sheets[index].components.len()
            )
            .as_bytes(),
        );
        let extent = symbol_extent(source, unit, body_style);
        let mut properties = source.properties.clone();
        set_or_insert_property(&mut properties, "Reference", &reference);
        if !properties.iter().any(|property| property.name == "Value") {
            properties
                .push(ComponentProperty { name: "Value".to_string(), value: source.name.clone() });
        }
        if !properties.iter().any(|property| property.name == "Footprint") {
            properties
                .push(ComponentProperty { name: "Footprint".to_string(), value: String::new() });
        }
        let mut property_placements = Vec::with_capacity(properties.len());
        let mut extra_index = 0usize;
        for property in &properties {
            let (y, visible) = match property.name.as_str() {
                "Reference" => (position.y + extent + 1.27, !source.power),
                "Value" => (position.y - extent - 1.27, true),
                "Footprint" | "Datasheet" => {
                    extra_index += 1;
                    (position.y - extent - 1.27 - 1.27 * extra_index as f64, false)
                }
                _ => {
                    extra_index += 1;
                    (position.y - extent - 1.27 - 1.27 * extra_index as f64, !source.power)
                }
            };
            property_placements.push(core::component::ComponentPropertyPlacement {
                name: property.name.clone(),
                position: Point::new(position.x, y),
                rotation: 0.0,
                font_size: DEFAULT_PROPERTY_FONT_SIZE,
                visible,
                ..Default::default()
            });
        }
        let component = Component {
            id,
            reference_designator: reference,
            symbol_id: Uuid::new_v5(
                &Uuid::NAMESPACE_OID,
                format!("kicad-schematic-symbol|{library_id}").as_bytes(),
            ),
            footprint_id: Uuid::nil(),
            properties,
            property_placements,
            placement: ComponentPlacement {
                position,
                rotation: 0.0,
                unit,
                body_style,
                mirror: None,
            },
            library_id: library_id.to_string(),
            lib_name: String::new(),
            pins: Vec::new(),
            preserved: Vec::new(),
            instance_references: Vec::new(),
        };
        candidate.components.push(component);
        candidate.sheets[index].components.push(id);
        self.commit_candidate(candidate);
        self.selections = vec![SchematicSelection::Component(id)];
        self.tool =
            if source.power { SchematicTool::PlacePower } else { SchematicTool::PlaceSymbol };
        Ok(id)
    }

    /// Place a power symbol, rejecting non-power library symbols.
    pub fn place_power_symbol(
        &mut self,
        source: &core::Symbol,
        library_id: &str,
        position: Point,
        unit: u32,
        body_style: u32,
    ) -> Result<Uuid, SchematicEditError> {
        if !source.power {
            return Err(SchematicEditError::InvalidSymbol);
        }
        self.place_symbol(source, library_id, position, unit, body_style)
    }

    /// Create a child sheet under the active sheet as one undoable edit.
    ///
    /// A missing file name is derived from the sheet name and made unique in
    /// the document. The file is written when the schematic is saved.
    pub fn create_sheet(
        &mut self,
        name: &str,
        file_name: Option<&str>,
        position: Point,
        size: Point,
    ) -> Result<Uuid, SchematicEditError> {
        let parent_id = self.active_sheet_id().ok_or(SchematicEditError::NoRootSheet)?;
        self.create_sheet_under(parent_id, name, file_name, position, size)
    }

    /// Return the UUID of the root sheet.
    pub fn root_sheet_id(&self) -> Option<Uuid> {
        self.root_sheet_index().map(|index| self.data.sheets[index].id)
    }

    /// Create a new top-level child sheet under the root sheet as one undoable edit.
    pub fn create_top_level_sheet(
        &mut self,
        name: &str,
        file_name: Option<&str>,
        position: Point,
        size: Point,
    ) -> Result<Uuid, SchematicEditError> {
        let root_id = self.root_sheet_id().ok_or(SchematicEditError::NoRootSheet)?;
        self.create_sheet_under(root_id, name, file_name, position, size)
    }

    /// Create a child sheet under an explicit parent sheet as one undoable edit.
    ///
    /// A missing file name is derived from the sheet name and made unique in
    /// the document. Explicit file names must be relative, contain no `..` and
    /// be unique in the document. The file is written when the schematic is
    /// saved.
    pub fn create_sheet_under(
        &mut self,
        parent_id: Uuid,
        name: &str,
        file_name: Option<&str>,
        position: Point,
        size: Point,
    ) -> Result<Uuid, SchematicEditError> {
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > LABEL_NAME_MAX_LEN
            || name.chars().any(char::is_control)
            || !position.x.is_finite()
            || !position.y.is_finite()
            || !size.x.is_finite()
            || !size.y.is_finite()
            || size.x <= 0.0
            || size.y <= 0.0
        {
            return Err(SchematicEditError::InvalidSheet);
        }
        let index = self
            .data
            .sheets
            .iter()
            .position(|sheet| sheet.id == parent_id)
            .ok_or(SchematicEditError::InvalidSheet)?;
        let requested = file_name.map(str::trim).filter(|value| !value.is_empty());
        if requested.is_some_and(|value| !valid_sheet_file_name(value)) {
            return Err(SchematicEditError::InvalidSheet);
        }
        let mut candidate = self.data.clone();
        let base = requested
            .map(str::to_string)
            .unwrap_or_else(|| format!("{}.kicad_sch", sheet_file_slug(name)));
        let mut file = base.clone();
        let mut suffix = 2u32;
        while candidate.sheets.iter().any(|sheet| sheet.file_name == file) {
            let stem = base.trim_end_matches(".kicad_sch");
            file = format!("{stem}_{suffix}.kicad_sch");
            suffix += 1;
        }
        let snapped = snap_point(position, self.grid_mm);
        let position = Point::new(snapped.x, snapped.y);
        let id = Uuid::new_v5(
            &parent_id,
            format!(
                "kaicad-create-sheet|{name}|{file}|{}|{}|{}",
                position.x,
                position.y,
                candidate.sheets.len()
            )
            .as_bytes(),
        );
        let sheet = Sheet {
            id,
            name: name.to_string(),
            parent: Some(parent_id),
            file_name: file,
            position,
            size,
            ..Sheet::default()
        };
        candidate.sheets.push(sheet);
        candidate.sheets[index].children.push(id);
        self.commit_candidate(candidate);
        Ok(id)
    }

    /// Update a child sheet's name, file, position and size as one undoable edit.
    ///
    /// The name and file rules match [`create_sheet_under`](Self::create_sheet_under).
    /// The position snaps to the active grid. Returns `true` when a field
    /// changed. The root sheet cannot be edited here.
    pub fn update_sheet_properties(
        &mut self,
        sheet_id: Uuid,
        name: &str,
        file_name: &str,
        position: Point,
        size: Point,
    ) -> Result<bool, SchematicEditError> {
        let pins = self
            .data
            .sheets
            .iter()
            .find(|sheet| sheet.id == sheet_id)
            .map(|sheet| sheet.pins.clone())
            .ok_or(SchematicEditError::InvalidSheet)?;
        self.update_sheet_with_pins(sheet_id, name, file_name, position, size, &pins)
    }

    /// Update a child sheet and its sheet pins as one undoable edit.
    #[allow(clippy::too_many_arguments)]
    pub fn update_sheet_with_pins(
        &mut self,
        sheet_id: Uuid,
        name: &str,
        file_name: &str,
        position: Point,
        size: Point,
        pins: &[core::sheet::SheetPin],
    ) -> Result<bool, SchematicEditError> {
        let name = name.trim();
        let file_name = file_name.trim();
        if name.is_empty()
            || name.chars().count() > LABEL_NAME_MAX_LEN
            || name.chars().any(char::is_control)
            || !valid_sheet_file_name(file_name)
            || !position.x.is_finite()
            || !position.y.is_finite()
            || !size.x.is_finite()
            || !size.y.is_finite()
            || size.x <= 0.0
            || size.y <= 0.0
        {
            return Err(SchematicEditError::InvalidSheet);
        }
        for pin in pins {
            let trimmed = pin.name.trim();
            if trimmed.is_empty()
                || trimmed.chars().count() > LABEL_NAME_MAX_LEN
                || trimmed.chars().any(char::is_control)
                || !pin.position.x.is_finite()
                || !pin.position.y.is_finite()
                || !pin.rotation.is_finite()
            {
                return Err(SchematicEditError::InvalidSheet);
            }
        }
        let mut candidate = self.data.clone();
        let index = candidate
            .sheets
            .iter()
            .position(|sheet| sheet.id == sheet_id)
            .ok_or(SchematicEditError::InvalidSheet)?;
        let parent = candidate.sheets[index].parent.ok_or(SchematicEditError::InvalidSheet)?;
        if candidate.sheets.iter().any(|sheet| {
            sheet.id != sheet_id && sheet.parent == Some(parent) && sheet.name.trim() == name
        }) || candidate.sheets.iter().any(|sheet| {
            sheet.id != sheet_id && !sheet.file_name.is_empty() && sheet.file_name == file_name
        }) {
            return Err(SchematicEditError::InvalidSheet);
        }
        let snapped = snap_point(position, self.grid_mm);
        let position = Point::new(snapped.x, snapped.y);
        let mut normalized_pins = pins.to_vec();
        for pin in &mut normalized_pins {
            pin.name = pin.name.trim().to_string();
            let snapped_pin = snap_point(pin.position, self.grid_mm);
            pin.position = Point::new(snapped_pin.x, snapped_pin.y);
        }
        let sheet = &mut candidate.sheets[index];
        if sheet.name == name
            && sheet.file_name == file_name
            && sheet.position == position
            && sheet.size == size
            && sheet.pins == normalized_pins
        {
            return Ok(false);
        }
        sheet.name = name.to_string();
        sheet.file_name = file_name.to_string();
        sheet.position = position;
        sheet.size = size;
        sheet.pins = normalized_pins;
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Rename a child sheet as one undoable edit.
    ///
    /// The name must be nonempty, at most `LABEL_NAME_MAX_LEN` characters,
    /// free of control characters and unique among sheets with the same
    /// parent. The root sheet cannot be renamed.
    pub fn rename_sheet(&mut self, sheet_id: Uuid, name: &str) -> Result<bool, SchematicEditError> {
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > LABEL_NAME_MAX_LEN
            || name.chars().any(char::is_control)
        {
            return Err(SchematicEditError::InvalidSheet);
        }
        let mut candidate = self.data.clone();
        let index = candidate
            .sheets
            .iter()
            .position(|sheet| sheet.id == sheet_id)
            .ok_or(SchematicEditError::InvalidSheet)?;
        let parent = candidate.sheets[index].parent.ok_or(SchematicEditError::InvalidSheet)?;
        if candidate.sheets.iter().any(|sheet| {
            sheet.id != sheet_id && sheet.parent == Some(parent) && sheet.name.trim() == name
        }) {
            return Err(SchematicEditError::InvalidSheet);
        }
        if candidate.sheets[index].name == name {
            return Ok(false);
        }
        candidate.sheets[index].name = name.to_string();
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Set or clear an explicit sheet page number as one undoable edit.
    ///
    /// `None` restores automatic numbering. Explicit pages must be greater than
    /// zero.
    pub fn set_sheet_page_number(
        &mut self,
        sheet_id: Uuid,
        page_number: Option<u32>,
    ) -> Result<bool, SchematicEditError> {
        if page_number == Some(0) {
            return Err(SchematicEditError::InvalidSheet);
        }
        let parent_path = self.data.sheet_parent_instance_path(sheet_id);
        let mut candidate = self.data.clone();
        let Some(sheet) = candidate.sheets.iter_mut().find(|sheet| sheet.id == sheet_id) else {
            return Err(SchematicEditError::InvalidSheet);
        };
        let changed = match parent_path.as_deref() {
            Some(path) => sheet.set_page_for_path(path, page_number),
            None => {
                let changed = sheet.page_number != page_number;
                sheet.page_number = page_number;
                changed
            }
        };
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Effective page number for every loaded sheet, including overrides.
    pub fn sheet_pages(&self) -> BTreeMap<Uuid, u32> {
        sheet_page_numbers(&self.data)
    }

    /// Delete a child sheet and all of its descendants as one undoable edit.
    ///
    /// Components owned by removed sheets are removed from the schematic.
    /// Child sheet files on disk are not deleted. Returns the number of removed
    /// sheet entries. The root sheet cannot be deleted.
    pub fn delete_sheet(&mut self, sheet_id: Uuid) -> Result<usize, SchematicEditError> {
        let mut candidate = self.data.clone();
        let index = candidate
            .sheets
            .iter()
            .position(|sheet| sheet.id == sheet_id)
            .ok_or(SchematicEditError::InvalidSheet)?;
        if candidate.sheets[index].parent.is_none() {
            return Err(SchematicEditError::InvalidSheet);
        }
        let mut removed = BTreeSet::new();
        removed.insert(sheet_id);
        let mut queue = vec![sheet_id];
        while let Some(parent) = queue.pop() {
            for sheet in &candidate.sheets {
                if sheet.parent == Some(parent) && removed.insert(sheet.id) {
                    queue.push(sheet.id);
                }
            }
        }
        let removed_sheets: Vec<Sheet> =
            candidate.sheets.iter().filter(|sheet| removed.contains(&sheet.id)).cloned().collect();
        let removed_components: BTreeSet<Uuid> =
            removed_sheets.iter().flat_map(|sheet| sheet.components.iter().copied()).collect();
        let active_removed = removed.contains(&self.active_sheet);
        let fallback = if active_removed {
            let mut parent = self.data.sheets[index].parent;
            while let Some(id) = parent {
                if !removed.contains(&id) && self.data.sheets.iter().any(|sheet| sheet.id == id) {
                    break;
                }
                parent = self
                    .data
                    .sheets
                    .iter()
                    .find(|sheet| sheet.id == id)
                    .and_then(|sheet| sheet.parent);
            }
            parent.or_else(|| {
                self.data.sheets.iter().find(|sheet| sheet.parent.is_none()).map(|sheet| sheet.id)
            })
        } else {
            None
        };
        candidate.sheets.retain(|sheet| !removed.contains(&sheet.id));
        for sheet in &mut candidate.sheets {
            sheet.children.retain(|id| !removed.contains(id));
            sheet.components.retain(|id| !removed_components.contains(id));
        }
        candidate.components.retain(|component| !removed_components.contains(&component.id));
        let count = removed.len();
        self.commit_candidate(candidate);
        self.sheet_history.retain(|id| !removed.contains(id));
        if let Some(fallback) = fallback {
            self.active_sheet = fallback;
            self.selections.clear();
            self.tool = SchematicTool::Select;
        }
        if self.sheet_history.is_empty() {
            self.sheet_history.push(self.active_sheet);
        } else if self.sheet_history.last() != Some(&self.active_sheet) {
            if self.sheet_history.len() >= 64 {
                self.sheet_history.remove(0);
            }
            self.sheet_history.push(self.active_sheet);
        }
        self.sheet_history_index = self.sheet_history.len().saturating_sub(1);
        Ok(count)
    }

    /// Move a child sheet up or down among its siblings as one undoable edit.
    ///
    /// `offset` is the number of sibling positions to move. Moves past the ends
    /// clamp to the first or last sibling. Returns `true` when the order
    /// changed. The root sheet cannot be moved.
    /// Move a child sheet to a sibling position (zero-based) as one undoable edit.
    pub fn move_sheet_to(
        &mut self,
        sheet_id: Uuid,
        target_position: usize,
    ) -> Result<bool, SchematicEditError> {
        let sheet = self
            .data
            .sheets
            .iter()
            .find(|sheet| sheet.id == sheet_id)
            .ok_or(SchematicEditError::InvalidSheet)?;
        let parent = sheet.parent.ok_or(SchematicEditError::InvalidSheet)?;
        let parent_sheet = self
            .data
            .sheets
            .iter()
            .find(|sheet| sheet.id == parent)
            .ok_or(SchematicEditError::InvalidSheet)?;
        let mut order: Vec<Uuid> = parent_sheet
            .children
            .iter()
            .copied()
            .filter(|id| {
                self.data.sheets.iter().any(|sheet| sheet.id == *id && sheet.parent == Some(parent))
            })
            .collect();
        for sheet in &self.data.sheets {
            if sheet.parent == Some(parent) && !order.contains(&sheet.id) {
                order.push(sheet.id);
            }
        }
        let current =
            order.iter().position(|id| *id == sheet_id).ok_or(SchematicEditError::InvalidSheet)?;
        let target = target_position.min(order.len().saturating_sub(1));
        self.move_sheet(sheet_id, target as isize - current as isize)
    }

    pub fn move_sheet(
        &mut self,
        sheet_id: Uuid,
        offset: isize,
    ) -> Result<bool, SchematicEditError> {
        if offset == 0 {
            return Ok(false);
        }
        let mut candidate = self.data.clone();
        let index = candidate
            .sheets
            .iter()
            .position(|sheet| sheet.id == sheet_id)
            .ok_or(SchematicEditError::InvalidSheet)?;
        let parent = candidate.sheets[index].parent.ok_or(SchematicEditError::InvalidSheet)?;
        let parent_index = candidate
            .sheets
            .iter()
            .position(|sheet| sheet.id == parent)
            .ok_or(SchematicEditError::InvalidSheet)?;
        let mut order = Vec::new();
        for id in candidate.sheets[parent_index].children.clone() {
            if !order.contains(&id)
                && candidate
                    .sheets
                    .iter()
                    .any(|sheet| sheet.id == id && sheet.parent == Some(parent))
            {
                order.push(id);
            }
        }
        for sheet in &candidate.sheets {
            if sheet.parent == Some(parent) && !order.contains(&sheet.id) {
                order.push(sheet.id);
            }
        }
        let position =
            order.iter().position(|id| *id == sheet_id).ok_or(SchematicEditError::InvalidSheet)?;
        let target = (position as isize + offset).clamp(0, order.len() as isize - 1) as usize;
        if target == position {
            return Ok(false);
        }
        order.remove(position);
        order.insert(target, sheet_id);
        let slots: Vec<usize> = candidate
            .sheets
            .iter()
            .enumerate()
            .filter(|(_, sheet)| sheet.parent == Some(parent))
            .map(|(index, _)| index)
            .collect();
        if slots.len() != order.len() {
            return Err(SchematicEditError::InvalidSheet);
        }
        let sheets: BTreeMap<Uuid, Sheet> = order
            .iter()
            .filter_map(|id| {
                candidate
                    .sheets
                    .iter()
                    .find(|sheet| sheet.id == *id)
                    .cloned()
                    .map(|sheet| (*id, sheet))
            })
            .collect();
        for (slot, id) in slots.iter().zip(&order) {
            if let Some(sheet) = sheets.get(id) {
                candidate.sheets[*slot] = sheet.clone();
            }
        }
        candidate.sheets[parent_index].children = order;
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Synchronize sheet pins with the hierarchical labels on a child sheet.
    ///
    /// Existing pins with matching names keep their placements. Missing pins
    /// are added along the left border, and stale pins are removed. Returns the
    /// number of resulting pins; a no-op adds no history.
    pub fn sync_sheet_pins(&mut self, sheet_id: Uuid) -> Result<usize, SchematicEditError> {
        self.sync_sheet_pins_inner(Some(sheet_id))
    }

    /// Synchronize every child sheet's pins with its hierarchical labels.
    pub fn sync_all_sheet_pins(&mut self) -> Result<usize, SchematicEditError> {
        self.sync_sheet_pins_inner(None)
    }

    fn sync_sheet_pins_inner(&mut self, only: Option<Uuid>) -> Result<usize, SchematicEditError> {
        let mut candidate = self.data.clone();
        let mut changed = false;
        let mut total = 0usize;
        for index in 0..candidate.sheets.len() {
            if candidate.sheets[index].parent.is_none() {
                continue;
            }
            if only.is_some_and(|id| candidate.sheets[index].id != id) {
                continue;
            }
            if only == Some(candidate.sheets[index].id) {
                // An explicit request for a non-child sheet is handled below.
            }
            let sheet = &candidate.sheets[index];
            let pins = synced_pins_for_sheet(sheet);
            if pins != sheet.pins {
                candidate.sheets[index].pins = pins;
                changed = true;
            }
            total += candidate.sheets[index].pins.len();
        }
        if let Some(id) = only
            && !candidate.sheets.iter().any(|sheet| sheet.id == id && sheet.parent.is_some())
        {
            return Err(SchematicEditError::InvalidSheet);
        }
        if changed {
            self.commit_candidate(candidate);
        }
        Ok(total)
    }

    /// Apply field value and visibility edits from the Symbol Properties dialog
    /// to the selected component atomically.
    ///
    /// `values` and `visibility` contain `(field_name, value_or_visible)` pairs
    /// for fields that already exist on the selected component. All edits share
    /// one undo step. Missing fields fail without changes. Reference edits use
    /// the normal reference validation rules. An explicit visibility edit on a
    /// field without a placement creates one. No-op edits return `false` and
    /// add no history.
    pub fn apply_selected_component_field_dialog(
        &mut self,
        values: &[(String, String)],
        visibility: &[(String, bool)],
    ) -> Result<bool, SchematicEditError> {
        let Some(SchematicSelection::Component(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self
            .data
            .components
            .iter()
            .position(|component| component.id == id)
            .ok_or(SchematicEditError::MissingComponent)?;
        let mut candidate = self.data.clone();
        let mut changed = false;
        for (raw_name, value) in values {
            let name = validate_field_name(raw_name)?;
            let component = &mut candidate.components[index];
            let count =
                component.properties.iter().filter(|property| property.name == name).count();
            if count == 0 || count > 1 {
                return Err(SchematicEditError::MissingComponentField);
            }
            let stored_value = if name == "Reference" {
                let trimmed = value.trim();
                if trimmed.is_empty()
                    || trimmed.chars().count() > REFERENCE_MAX_LEN
                    || trimmed.chars().any(char::is_whitespace)
                {
                    return Err(SchematicEditError::InvalidReference);
                }
                trimmed
            } else {
                value.as_str()
            };
            let property = component
                .properties
                .iter_mut()
                .find(|property| property.name == name)
                .expect("validated unique field");
            if property.value != stored_value {
                property.value = stored_value.to_string();
                changed = true;
            }
            if name == "Reference" && component.reference_designator != stored_value {
                let path = self.component_instance_path(component.id);
                set_component_reference(component, path.as_deref(), stored_value);
                changed = true;
            }
        }
        for (raw_name, visible) in visibility {
            let name = validate_field_name(raw_name)?;
            let component = &mut candidate.components[index];
            if !component.properties.iter().any(|property| property.name == name) {
                return Err(SchematicEditError::MissingComponentField);
            }
            let placement =
                component.property_placements.iter_mut().find(|placement| placement.name == name);
            match placement {
                Some(placement) => {
                    if placement.visible != *visible {
                        placement.visible = *visible;
                        changed = true;
                    }
                }
                None => {
                    let base = component.placement.position;
                    component.property_placements.push(
                        core::component::ComponentPropertyPlacement {
                            name: name.to_string(),
                            position: Point::new(base.x, base.y - COMPONENT_HEIGHT / 2.0 - 1.27),
                            visible: *visible,
                            ..Default::default()
                        },
                    );
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Apply the complete Symbol Properties dialog to the selected component.
    ///
    /// Field rows are authoritative: their order becomes the property order,
    /// and missing optional fields are removed. Mandatory fields cannot be
    /// removed. New fields get a derived placement. Attribute, orientation,
    /// mirror, unit, body style and pin visibility edits commit in the same
    /// undoable step. A no-op adds no history.
    pub(crate) fn apply_selected_component_properties_dialog(
        &mut self,
        edits: &SymbolPropertiesDialogEdits,
    ) -> Result<bool, SchematicEditError> {
        let Some(SchematicSelection::Component(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self
            .data
            .components
            .iter()
            .position(|component| component.id == id)
            .ok_or(SchematicEditError::MissingComponent)?;
        let original = self.data.components[index].clone();
        let mut seen = BTreeSet::new();
        for field in &edits.fields {
            let name = validate_field_name(&field.name)?;
            if !seen.insert(name.to_string()) {
                return Err(SchematicEditError::InvalidFieldName);
            }
        }
        let mut original_names = BTreeSet::new();
        for property in &original.properties {
            if !original_names.insert(property.name.as_str()) {
                return Err(SchematicEditError::MissingComponentField);
            }
        }
        for field in &edits.fields {
            let Some(original_name) = field.original_name.as_deref() else {
                continue;
            };
            if !original.properties.iter().any(|property| property.name == original_name) {
                return Err(SchematicEditError::MissingComponentField);
            }
            if original_name != field.name
                && matches!(
                    original_name,
                    "Reference" | "Value" | "Footprint" | "Datasheet" | "Description"
                )
            {
                return Err(SchematicEditError::CannotRenameCoreField);
            }
        }
        for property in &original.properties {
            if matches!(
                property.name.as_str(),
                "Reference" | "Value" | "Footprint" | "Datasheet" | "Description"
            ) && !seen.contains(&property.name)
            {
                return Err(SchematicEditError::CannotRemoveCoreField);
            }
        }
        if let Some(reference) = edits.fields.iter().find(|field| field.name == "Reference") {
            let trimmed = reference.value.trim();
            if trimmed.is_empty()
                || trimmed.chars().count() > REFERENCE_MAX_LEN
                || trimmed.chars().any(char::is_whitespace)
            {
                return Err(SchematicEditError::InvalidReference);
            }
        }
        if let Some(rotation) = edits.rotation
            && !matches!(rotation, 0.0 | 90.0 | 180.0 | 270.0)
        {
            return Err(SchematicEditError::InvalidComponentPlacement);
        }
        if edits.unit == Some(0) || edits.body_style == Some(0) {
            return Err(SchematicEditError::InvalidSymbol);
        }

        let mut candidate = self.data.clone();
        let mut changed = false;
        let reference_rotation = original
            .property_placements
            .iter()
            .find(|placement| placement.name == "Reference")
            .map_or(0.0, |placement| placement.rotation);
        {
            let component = &mut candidate.components[index];
            let properties: Vec<ComponentProperty> = edits
                .fields
                .iter()
                .map(|field| ComponentProperty {
                    name: field.name.clone(),
                    value: if field.name == "Reference" {
                        field.value.trim().to_string()
                    } else {
                        field.value.clone()
                    },
                })
                .collect();
            let properties_changed = component.properties.len() != properties.len()
                || component.properties.iter().zip(&properties).any(|(current, next)| {
                    current.name != next.name || current.value != next.value
                });
            if properties_changed {
                component.properties = properties;
                changed = true;
            }
            let reference_change = component
                .properties
                .iter()
                .find(|property| property.name == "Reference")
                .map(|property| property.value.clone())
                .filter(|reference| component.reference_designator != *reference);
            if let Some(reference) = reference_change {
                let path = self.component_instance_path(component.id);
                set_component_reference(component, path.as_deref(), &reference);
                changed = true;
            }
            let mut renamed_placements = Vec::with_capacity(component.property_placements.len());
            for placement in &component.property_placements {
                let rename = edits.fields.iter().find(|field| {
                    field.original_name.as_deref() == Some(placement.name.as_str())
                        && field.name != placement.name
                });
                let mut updated = placement.clone();
                if let Some(field) = rename {
                    updated.name = field.name.clone();
                    changed = true;
                }
                renamed_placements.push(updated);
            }
            component.property_placements = renamed_placements;
            let placement_count = component.property_placements.len();
            component.property_placements.retain(|placement| seen.contains(&placement.name));
            if component.property_placements.len() != placement_count {
                changed = true;
            }
            for field in &edits.fields {
                let existing_property =
                    original.properties.iter().any(|property| property.name == field.name);
                if let Some(placement) = component
                    .property_placements
                    .iter_mut()
                    .find(|placement| placement.name == field.name)
                {
                    if placement.visible != field.visible {
                        placement.visible = field.visible;
                        changed = true;
                    }
                    if FieldHorizontalAlign::from_placement(placement) != field.horizontal {
                        field.horizontal.apply(placement);
                        changed = true;
                    }
                    if FieldVerticalAlign::from_placement(placement) != field.vertical {
                        field.vertical.apply(placement);
                        changed = true;
                    }
                    if placement.show_name != field.show_name {
                        placement.show_name = field.show_name;
                        changed = true;
                    }
                    if placement.italic != field.italic {
                        placement.italic = field.italic;
                        changed = true;
                    }
                    if placement.bold != field.bold {
                        placement.bold = field.bold;
                        changed = true;
                    }
                    continue;
                }
                let base = component.placement.position;
                if existing_property {
                    let initial_visible = matches!(field.name.as_str(), "Reference" | "Value");
                    if field.visible == initial_visible
                        && field.horizontal == FieldHorizontalAlign::Center
                        && field.vertical == FieldVerticalAlign::Center
                        && !field.show_name
                        && !field.italic
                        && !field.bold
                    {
                        continue;
                    }
                    let mut placement = ComponentPropertyPlacement {
                        name: field.name.clone(),
                        position: Point::new(
                            base.x,
                            base.y - COMPONENT_HEIGHT / 2.0 - DEFAULT_PROPERTY_FONT_SIZE,
                        ),
                        visible: field.visible,
                        show_name: field.show_name,
                        italic: field.italic,
                        bold: field.bold,
                        ..Default::default()
                    };
                    field.horizontal.apply(&mut placement);
                    field.vertical.apply(&mut placement);
                    component.property_placements.push(placement);
                } else {
                    let mut placement = ComponentPropertyPlacement {
                        name: field.name.clone(),
                        position: Point::new(
                            base.x,
                            base.y + COMPONENT_HEIGHT / 2.0 + DEFAULT_PROPERTY_FONT_SIZE,
                        ),
                        rotation: reference_rotation,
                        visible: field.visible,
                        show_name: field.show_name,
                        italic: field.italic,
                        bold: field.bold,
                        ..Default::default()
                    };
                    field.horizontal.apply(&mut placement);
                    field.vertical.apply(&mut placement);
                    component.property_placements.push(placement);
                }
                changed = true;
            }
            for (attribute, excluded) in &edits.attributes {
                if attribute.excluded(component) == *excluded {
                    continue;
                }
                let source = attribute.node_source(*excluded);
                if let Some(node) =
                    component.preserved.iter_mut().find(|node| node.head == attribute.token())
                {
                    node.source = source;
                } else {
                    component
                        .preserved
                        .push(PreservedNode { head: attribute.token().to_string(), source });
                }
                changed = true;
            }
            if let Some(rotation) = edits.rotation
                && component.placement.rotation != rotation
            {
                component.placement.rotation = rotation;
                changed = true;
            }
            if let Some(mirror) = edits.mirror
                && component.placement.mirror != mirror
            {
                component.placement.mirror = mirror;
                changed = true;
            }
            if let Some(unit) = edits.unit
                && component.placement.unit != unit
            {
                component.placement.unit = unit;
                changed = true;
            }
            if let Some(body_style) = edits.body_style
                && component.placement.body_style != body_style
            {
                component.placement.body_style = body_style;
                changed = true;
            }
        }
        if let Some(symbol) =
            resolve_schematic_symbol(&candidate, &candidate.components[index]).cloned()
        {
            let mut updated = symbol;
            let mut symbol_changed = false;
            if let Some(visible) = edits.pin_numbers_visible
                && updated.pin_numbers_visible != visible
            {
                updated.pin_numbers_visible = visible;
                symbol_changed = true;
            }
            if let Some(visible) = edits.pin_names_visible
                && updated.pin_names_visible != visible
            {
                updated.pin_names_visible = visible;
                symbol_changed = true;
            }
            if let Some(files) = &edits.embedded_files
                && updated.embedded_files != *files
            {
                updated.embedded_files = files.clone();
                symbol_changed = true;
            }
            let mut alternates: Vec<(String, String)> = Vec::new();
            for edit in &edits.pins {
                let Some(pin) = updated.pins.get_mut(edit.pin_index) else {
                    continue;
                };
                let trimmed = edit.name.trim();
                let name = if trimmed.is_empty() { "~" } else { trimmed };
                if pin.name != name {
                    pin.name = name.to_string();
                    symbol_changed = true;
                }
                if pin.electrical_type != edit.electrical_type {
                    pin.electrical_type = edit.electrical_type;
                    symbol_changed = true;
                }
                if pin.graphic != edit.graphic {
                    pin.graphic = edit.graphic.clone();
                    symbol_changed = true;
                }
                alternates.push((pin.number.clone(), edit.alternate.trim().to_string()));
            }
            if symbol_changed {
                kicad_parser::set_embedded_symbol(&mut candidate, &updated);
                changed = true;
            }
            for (number, alternate) in alternates {
                let component = &mut candidate.components[index];
                if let Some(placed) = component.pins.iter_mut().find(|pin| pin.number == number) {
                    if placed.alternate != alternate {
                        placed.alternate = alternate;
                        changed = true;
                    }
                } else if !alternate.is_empty() {
                    component.pins.push(core::component::ComponentPin {
                        number,
                        uuid: None,
                        alternate,
                    });
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(false);
        }
        self.commit_candidate(candidate);
        Ok(true)
    }

    /// Change visibility and/or text style of one field on the selected component.
    pub fn set_selected_component_field_style(
        &mut self,
        name: &str,
        visible: Option<bool>,
        position: Option<Point>,
        rotation: Option<f64>,
        font_size: Option<f64>,
    ) -> Result<bool, SchematicEditError> {
        let name = validate_field_name(name)?;
        let Some(SchematicSelection::Component(id)) = self.selection() else {
            return Err(SchematicEditError::NoSelection);
        };
        let index = self
            .data
            .components
            .iter()
            .position(|component| component.id == id)
            .ok_or(SchematicEditError::MissingComponent)?;
        if !self.data.components[index].properties.iter().any(|property| property.name == name) {
            return Err(SchematicEditError::MissingComponentField);
        }
        if position.is_some_and(|point| !point.x.is_finite() || !point.y.is_finite())
            || rotation.is_some_and(|value| !value.is_finite())
            || font_size.is_some_and(|value| !value.is_finite() || value <= 0.0)
        {
            return Err(SchematicEditError::InvalidPoint);
        }
        let mut candidate = self.data.clone();
        let component = &mut candidate.components[index];
        let occurrence =
            component.property_placements.iter().position(|placement| placement.name == name);
        let placement_index = match occurrence {
            Some(index) => index,
            None => {
                let base = component.placement.position;
                component.property_placements.push(core::component::ComponentPropertyPlacement {
                    name: name.to_string(),
                    position: Point::new(base.x, base.y - COMPONENT_HEIGHT / 2.0 - 1.27),
                    ..Default::default()
                });
                component.property_placements.len() - 1
            }
        };
        let placement = &mut component.property_placements[placement_index];
        let mut changed = false;
        if let Some(visible) = visible
            && placement.visible != visible
        {
            placement.visible = visible;
            changed = true;
        }
        if let Some(position) = position
            && placement.position != position
        {
            placement.position = position;
            changed = true;
        }
        if let Some(rotation) = rotation
            && placement.rotation != rotation
        {
            placement.rotation = rotation;
            changed = true;
        }
        if let Some(font_size) = font_size
            && placement.font_size != font_size
        {
            placement.font_size = font_size;
            changed = true;
        }
        if changed {
            self.commit_candidate(candidate);
        }
        Ok(changed)
    }

    /// Apply Value and/or Footprint field edits from the Symbol Fields Table in one edit.
    ///
    /// `edits` are `(component_id, field_name, value)` triples. Missing fields
    /// are added with a derived placement. Returns the number of changed fields.
    pub fn apply_field_table_edits(
        &mut self,
        edits: &[(Uuid, &str, &str)],
    ) -> Result<usize, SchematicEditError> {
        let mut candidate = self.data.clone();
        let mut changed = 0usize;
        for (id, raw_name, value) in edits {
            let name = validate_field_name(raw_name)?;
            let index = candidate
                .components
                .iter()
                .position(|component| component.id == *id)
                .ok_or(SchematicEditError::MissingComponent)?;
            let component = &mut candidate.components[index];
            let existing = component.properties.iter().find(|property| property.name == name);
            let stored = if name == "Reference" {
                let trimmed = value.trim();
                if trimmed.is_empty()
                    || trimmed.chars().count() > REFERENCE_MAX_LEN
                    || trimmed.chars().any(char::is_whitespace)
                {
                    return Err(SchematicEditError::InvalidReference);
                }
                trimmed.to_string()
            } else {
                value.to_string()
            };
            if existing.is_some_and(|property| property.value == stored) {
                continue;
            }
            if existing.is_none() {
                let position = component.placement.position;
                component.property_placements.push(core::component::ComponentPropertyPlacement {
                    name: name.to_string(),
                    position: Point::new(
                        position.x,
                        position.y - COMPONENT_HEIGHT / 2.0 - 1.27 - changed as f64 * 1.27,
                    ),
                    ..Default::default()
                });
            }
            set_or_insert_property(&mut component.properties, name, &stored);
            if name == "Reference" {
                let path = self.component_instance_path(component.id);
                set_component_reference(component, path.as_deref(), &stored);
            }
            changed += 1;
        }
        if changed > 0 {
            self.commit_candidate(candidate);
        }
        Ok(changed)
    }

    /// Editable field columns for the Symbol Fields Table.
    ///
    /// Value and Footprint come first, followed by every custom component
    /// field name in first-seen document order. Reference is shown as its own
    /// read-only column and is not repeated here.
    pub fn symbol_field_columns(&self) -> Vec<String> {
        let mut columns = vec!["Value".to_string(), "Footprint".to_string()];
        for component in &self.data.components {
            for property in &component.properties {
                if matches!(property.name.as_str(), "Reference" | "Value" | "Footprint") {
                    continue;
                }
                if !columns.iter().any(|column| column == &property.name) {
                    columns.push(property.name.clone());
                }
            }
        }
        columns
    }

    /// Build a CSV table of every component with all of its fields.
    ///
    /// The header starts with Reference, Library, the columns from
    /// [`Self::symbol_field_columns`], and Sheet. Rows follow component
    /// document order. All field values are included, including hidden ones.
    pub fn export_symbol_fields_csv(&self) -> String {
        let columns = self.symbol_field_columns();
        let mut header = vec!["Reference".to_string(), "Library".to_string()];
        header.extend(columns.iter().cloned());
        header.push("Sheet".to_string());
        let mut csv =
            header.iter().map(|cell| csv_field_escape(cell)).collect::<Vec<_>>().join(",");
        csv.push('\n');
        for component in &self.data.components {
            let mut cells =
                vec![component.reference_designator.clone(), component.library_id.clone()];
            for column in &columns {
                cells.push(
                    component
                        .properties
                        .iter()
                        .find(|property| property.name == *column)
                        .map(|property| property.value.clone())
                        .unwrap_or_default(),
                );
            }
            let sheet = self
                .sheet_of_component(component.id)
                .and_then(|id| self.data.sheets.iter().find(|sheet| sheet.id == id))
                .map(|sheet| sheet.name.clone())
                .unwrap_or_default();
            cells.push(sheet);
            csv.push_str(
                &cells.iter().map(|cell| csv_field_escape(cell)).collect::<Vec<_>>().join(","),
            );
            csv.push('\n');
        }
        csv
    }

    /// Replace literal text in component fields and label names.
    ///
    /// Labels on every loaded sheet are included. All replacements are
    /// committed in one undoable edit. Returns the number of fields changed.
    pub fn replace_text(
        &mut self,
        query: &str,
        replacement: &str,
    ) -> Result<usize, SchematicEditError> {
        if query.is_empty() {
            return Ok(0);
        }
        if self.active_sheet_index().is_none() {
            return Err(SchematicEditError::NoRootSheet);
        }
        let mut candidate = self.data.clone();
        let mut changed = 0usize;
        for component in &mut candidate.components {
            for property in &mut component.properties {
                if property.value.contains(query) {
                    let next = property.value.replace(query, replacement);
                    if next != property.value {
                        property.value = next;
                        changed += 1;
                    }
                }
            }
            if component.reference_designator.contains(query) {
                let next = component.reference_designator.replace(query, replacement);
                if !next.trim().is_empty()
                    && next.chars().count() <= REFERENCE_MAX_LEN
                    && !next.chars().any(char::is_whitespace)
                {
                    let path = self.component_instance_path(component.id);
                    set_component_reference(component, path.as_deref(), &next);
                    changed += 1;
                }
            }
        }
        for sheet in &mut candidate.sheets {
            for label in &mut sheet.labels {
                if label.name.contains(query) {
                    let next = label.name.replace(query, replacement);
                    if next.trim().is_empty() || next.chars().count() > LABEL_NAME_MAX_LEN {
                        return Err(SchematicEditError::InvalidLabelName);
                    }
                    label.name = next;
                    changed += 1;
                }
            }
        }
        if changed > 0 {
            self.commit_candidate(candidate);
        }
        Ok(changed)
    }

    /// Copy board footprint references and values back into the schematic.
    ///
    /// Changes commit as one undoable edit when any field differs.
    pub fn back_annotate_from_pcb(
        &mut self,
        design: &pcb::PcbDesign,
    ) -> crate::back_annotation::BackAnnotationReport {
        let mut candidate = self.data.clone();
        let report = crate::back_annotation::apply_back_annotation(&mut candidate, design);
        if !report.is_empty() {
            self.commit_candidate(candidate);
            self.validate_selection();
        }
        report
    }

    /// Import KiCad CMP footprint assignments as one undoable edit.
    pub fn import_footprint_assignments(
        &mut self,
        entries: &[crate::footprint_assignment::CmpEntry],
    ) -> crate::footprint_assignment::CmpImportReport {
        let mut candidate = self.data.clone();
        let report = crate::footprint_assignment::apply_cmp_assignments(&mut candidate, entries);
        if !report.is_empty() {
            self.commit_candidate(candidate);
            self.validate_selection();
        }
        report
    }

    /// Restore the schematic before the most recent edit.
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo_stack.pop() else {
            return false;
        };
        self.pending_points.clear();
        let current = std::mem::replace(&mut self.data, previous);
        self.redo_stack.push(current);
        self.validate_selection();
        self.dirty = true;
        true
    }

    /// Reapply the most recently undone edit.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.pending_points.clear();
        let current = std::mem::replace(&mut self.data, next);
        push_bounded(&mut self.undo_stack, current);
        self.validate_selection();
        self.dirty = true;
        true
    }

    fn drag_anchor_points(&self, root: usize, selections: &[SchematicSelection]) -> Vec<Point> {
        let mut anchors = Vec::new();
        let Some(sheet) = self.data.sheets.get(root) else {
            return anchors;
        };
        for selection in selections {
            match *selection {
                SchematicSelection::Component(id) | SchematicSelection::Pin(id, _) => {
                    let Some(component) =
                        self.data.components.iter().find(|component| component.id == id)
                    else {
                        continue;
                    };
                    let Some(symbol) = resolve_schematic_symbol(&self.data, component) else {
                        continue;
                    };
                    for pin in &symbol.pins {
                        if symbol_pin_applies(pin, component)
                            && let Some(connection) = component.placement.pin_connection(pin)
                        {
                            anchors.push(connection);
                        }
                    }
                }
                SchematicSelection::Wire(id) => {
                    if let Some(wire) = sheet.wires.iter().find(|wire| wire.id == id) {
                        anchors.extend(wire.points.iter().copied());
                    }
                }
                SchematicSelection::Bus(id) => {
                    if let Some(bus) = sheet.buses.iter().find(|bus| bus.id == id) {
                        anchors.extend(bus.points.iter().copied());
                    }
                }
                SchematicSelection::BusEntry(id) => {
                    if let Some(entry) = sheet.bus_entries.iter().find(|entry| entry.id == id) {
                        anchors.push(entry.position);
                        anchors.push(entry.end());
                    }
                }
                SchematicSelection::Junction(id) => {
                    if let Some(junction) = sheet.junctions.iter().find(|item| item.id == id) {
                        anchors.push(junction.position);
                    }
                }
                SchematicSelection::NoConnect(id) => {
                    if let Some(no_connect) = sheet.no_connects.iter().find(|item| item.id == id) {
                        anchors.push(no_connect.position);
                    }
                }
                SchematicSelection::Label(id) => {
                    if let Some(label) = sheet.labels.iter().find(|label| label.id == id) {
                        anchors.push(Point::new(label.position.x, label.position.y));
                    }
                }
                SchematicSelection::DirectiveLabel(id) => {
                    if let Some(label) = sheet.directive_labels.iter().find(|label| label.id == id)
                    {
                        anchors.push(label.position);
                    }
                }
                SchematicSelection::SheetGraphic(_) | SchematicSelection::RuleArea(_) => {}
            }
        }
        anchors
    }

    /// Return the component and field whose placed text covers `point`.
    ///
    /// Hidden fields take part only when `include_hidden` is true. The text
    /// box approximates KiCad's drawn field extent from the stored font size,
    /// rotation and justification.
    pub fn field_at(
        &self,
        point: Point,
        tolerance: f64,
        include_hidden: bool,
    ) -> Option<(Uuid, String)> {
        let active_id = self.active_sheet_id();
        for component in self.data.components.iter().rev() {
            if self.sheet_of_component(component.id) != active_id {
                continue;
            }
            if let Some(name) = field_hit_at_component(component, point, tolerance, include_hidden)
            {
                return Some((component.id, name));
            }
        }
        None
    }

    fn hit_test(&self, point: Point, tolerance: f64) -> Option<SchematicSelection> {
        let active_id = self.active_sheet_id();
        if self.filter.components {
            for component in self.data.components.iter().rev() {
                if self.sheet_of_component(component.id) != active_id {
                    continue;
                }
                let symbol = resolve_schematic_symbol(&self.data, component);
                if component_hit_test(component, symbol, point, tolerance) {
                    if self.select_pins
                        && self.selections.iter().any(|selection| {
                            matches!(selection, SchematicSelection::Component(id) if *id == component.id)
                        })
                        && let Some(symbol) = symbol
                        && let Some(index) = pin_hit_index(component, symbol, point, tolerance)
                    {
                        return Some(SchematicSelection::Pin(component.id, index));
                    }
                    return Some(SchematicSelection::Component(component.id));
                }
                if field_hit_at_component(component, point, tolerance, false).is_some() {
                    return Some(SchematicSelection::Component(component.id));
                }
            }
        }
        let root = self.active_sheet()?;

        if self.filter.wires {
            let mut bus_hit: Option<(f64, Uuid)> = None;
            for bus in &root.buses {
                let distance = sheet_polyline_distance(&bus.points, point);
                if distance <= tolerance
                    && bus_hit.is_none_or(|(best_distance, _)| distance < best_distance)
                {
                    bus_hit = Some((distance, bus.id));
                }
            }
            if let Some((_, id)) = bus_hit {
                return Some(SchematicSelection::Bus(id));
            }
            let mut wire_hit: Option<(f64, Uuid)> = None;
            for wire in &root.wires {
                let distance = sheet_polyline_distance(&wire.points, point);
                if distance <= tolerance
                    && wire_hit.is_none_or(|(best_distance, _)| distance < best_distance)
                {
                    wire_hit = Some((distance, wire.id));
                }
            }
            if let Some((_, id)) = wire_hit {
                return Some(SchematicSelection::Wire(id));
            }
            for entry in &root.bus_entries {
                if point.distance_to_segment(&entry.position, &entry.end()) <= tolerance {
                    return Some(SchematicSelection::BusEntry(entry.id));
                }
            }
        }

        let mut point_hit: Option<(f64, SchematicSelection)> = None;
        if self.filter.junctions {
            for junction in &root.junctions {
                consider_hit(
                    &mut point_hit,
                    tolerance,
                    point.distance_to(&junction.position),
                    SchematicSelection::Junction(junction.id),
                );
            }
        }
        if self.filter.no_connects {
            for no_connect in &root.no_connects {
                consider_hit(
                    &mut point_hit,
                    tolerance,
                    point.distance_to(&no_connect.position),
                    SchematicSelection::NoConnect(no_connect.id),
                );
            }
        }
        if self.filter.labels {
            for label in &root.labels {
                consider_hit(
                    &mut point_hit,
                    tolerance,
                    point.distance_to(&Point::new(label.position.x, label.position.y)),
                    SchematicSelection::Label(label.id),
                );
            }
            if self.show_directive_labels {
                for label in &root.directive_labels {
                    consider_hit(
                        &mut point_hit,
                        tolerance,
                        point.distance_to(&label.position),
                        SchematicSelection::DirectiveLabel(label.id),
                    );
                }
            }
        }
        if self.select_rule_areas {
            for area in &root.rule_areas {
                if !self.show_directive_labels && area.is_directive_label_only() {
                    continue;
                }
                consider_hit(
                    &mut point_hit,
                    tolerance,
                    sheet_polyline_distance(&closed_polygon_points(&area.points), point),
                    SchematicSelection::RuleArea(area.id),
                );
            }
        }
        for graphic in &root.graphics {
            if !self.graphic_filter_allows(graphic) {
                continue;
            }
            consider_hit(
                &mut point_hit,
                tolerance,
                sheet_graphic_distance(graphic, point),
                SchematicSelection::SheetGraphic(graphic.id()),
            );
        }
        point_hit.map(|(_, selection)| selection)
    }

    fn commit_candidate(&mut self, candidate: SchematicData) {
        push_bounded(&mut self.undo_stack, self.data.clone());
        self.redo_stack.clear();
        self.data = candidate;
        self.pending_points.clear();
        self.dirty = true;
    }

    fn validate_selection(&mut self) {
        if !self.data.sheets.iter().any(|sheet| sheet.id == self.active_sheet) {
            self.active_sheet = self
                .root_sheet_index()
                .map(|index| self.data.sheets[index].id)
                .unwrap_or_else(Uuid::nil);
        }
        let mut selections = std::mem::take(&mut self.selections);
        selections.retain(|selection| match *selection {
            SchematicSelection::Component(id) => {
                self.data.components.iter().any(|component| component.id == id)
            }
            SchematicSelection::Pin(component_id, index) => self
                .data
                .components
                .iter()
                .find(|component| component.id == component_id)
                .and_then(|component| {
                    let symbol = resolve_schematic_symbol(&self.data, component)?;
                    symbol.pins.get(index).filter(|pin| symbol_pin_applies(pin, component))
                })
                .is_some(),
            SchematicSelection::Wire(id) => {
                self.active_sheet().is_some_and(|root| root.wires.iter().any(|wire| wire.id == id))
            }
            SchematicSelection::Bus(id) => {
                self.active_sheet().is_some_and(|root| root.buses.iter().any(|bus| bus.id == id))
            }
            SchematicSelection::BusEntry(id) => self
                .active_sheet()
                .is_some_and(|root| root.bus_entries.iter().any(|entry| entry.id == id)),
            SchematicSelection::SheetGraphic(id) => self
                .active_sheet()
                .is_some_and(|root| root.graphics.iter().any(|graphic| graphic.id() == id)),
            SchematicSelection::Junction(id) => self
                .active_sheet()
                .is_some_and(|root| root.junctions.iter().any(|junction| junction.id == id)),
            SchematicSelection::NoConnect(id) => self
                .active_sheet()
                .is_some_and(|root| root.no_connects.iter().any(|no_connect| no_connect.id == id)),
            SchematicSelection::Label(id) => self
                .active_sheet()
                .is_some_and(|root| root.labels.iter().any(|label| label.id == id)),
            SchematicSelection::DirectiveLabel(id) => self
                .active_sheet()
                .is_some_and(|root| root.directive_labels.iter().any(|label| label.id == id)),
            SchematicSelection::RuleArea(id) => self
                .active_sheet()
                .is_some_and(|root| root.rule_areas.iter().any(|area| area.id == id)),
        });
        self.selections = selections;
    }

    fn root_sheet_index(&self) -> Option<usize> {
        self.data
            .sheets
            .iter()
            .position(|sheet| sheet.parent.is_none())
            .or_else(|| (!self.data.sheets.is_empty()).then_some(0))
    }

    pub(crate) fn active_sheet_index(&self) -> Option<usize> {
        self.data
            .sheets
            .iter()
            .position(|sheet| sheet.id == self.active_sheet)
            .or_else(|| self.root_sheet_index())
    }

    /// Sheet ID that owns a placed component.
    pub fn sheet_of_component(&self, id: Uuid) -> Option<Uuid> {
        self.data
            .sheets
            .iter()
            .find(|sheet| sheet.components.contains(&id))
            .map(|sheet| sheet.id)
            .or_else(|| self.root_sheet_index().map(|index| self.data.sheets[index].id))
    }

    /// Hierarchical instance path of the sheet that owns a component.
    pub fn component_instance_path(&self, component_id: Uuid) -> Option<String> {
        let sheet_id = self.sheet_of_component(component_id)?;
        self.data.sheet_instance_path(sheet_id)
    }

    fn reset_state(&mut self) {
        self.view = BoardView::default();
        self.tool = SchematicTool::Select;
        self.selections.clear();
        self.selection_mode = SchematicSelectionMode::Cursor;
        self.line_mode = WireLineMode::Free;
        self.pending_points.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.dirty = false;
        self.active_sheet = self
            .root_sheet_index()
            .map(|index| self.data.sheets[index].id)
            .unwrap_or_else(Uuid::nil);
        self.sheet_history = vec![self.active_sheet];
        self.sheet_history_index = 0;
    }
}

/// Stable object UUID used for grouping a selection entry.
fn selection_member_id(selection: SchematicSelection) -> Uuid {
    match selection {
        SchematicSelection::Component(id) | SchematicSelection::Pin(id, _) => id,
        SchematicSelection::Wire(id)
        | SchematicSelection::Bus(id)
        | SchematicSelection::BusEntry(id)
        | SchematicSelection::SheetGraphic(id)
        | SchematicSelection::DirectiveLabel(id)
        | SchematicSelection::RuleArea(id)
        | SchematicSelection::Junction(id)
        | SchematicSelection::NoConnect(id)
        | SchematicSelection::Label(id) => id,
    }
}

/// Split an annotated reference into its prefix and numeric suffix.
fn split_reference(reference: &str) -> Option<(&str, u32)> {
    let trimmed = reference.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > REFERENCE_MAX_LEN
        || trimmed.chars().any(char::is_whitespace)
    {
        return None;
    }
    let digit_start = trimmed.find(|character: char| character.is_ascii_digit())?;
    if digit_start == 0
        || !trimmed[digit_start..].chars().all(|character| character.is_ascii_digit())
    {
        return None;
    }
    let number = trimmed[digit_start..].parse::<u32>().ok()?;
    Some((&trimmed[..digit_start], number))
}

/// Prefix of a valid annotated reference such as `R1` or `#PWR01`.
fn annotated_reference_prefix(reference: &str) -> Option<&str> {
    let trimmed = reference.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > REFERENCE_MAX_LEN
        || trimmed.chars().any(|character| character.is_whitespace())
    {
        return None;
    }
    let digit_start = trimmed.find(|character: char| character.is_ascii_digit())?;
    if digit_start == 0
        || !trimmed[digit_start..].chars().all(|character| character.is_ascii_digit())
    {
        return None;
    }
    Some(&trimmed[..digit_start])
}

/// Best prefix for an unannotated or duplicate reference.
fn annotation_prefix(reference: &str) -> String {
    let trimmed = reference.trim();
    let end = trimmed
        .find(|character: char| character.is_ascii_digit() || character == '?')
        .unwrap_or(trimmed.len());
    let prefix = trimmed[..end].trim_end_matches('?').trim();
    if prefix.is_empty() || prefix.chars().any(char::is_whitespace) {
        return "U".to_string();
    }
    let mut bounded: String = prefix.chars().take(REFERENCE_MAX_LEN - 1).collect();
    if bounded.is_empty() {
        bounded = "U".to_string();
    }
    bounded
}

/// Set one component reference on the symbol, its Reference fields and its
/// per-sheet-instance table entry.
///
/// Adds a table entry when the table is empty or when the reference changed.
/// Returns `true` when any value changed.
pub(crate) fn set_component_reference(
    component: &mut Component,
    path: Option<&str>,
    reference: &str,
) -> bool {
    let reference_changed = component.reference_designator != reference
        || component
            .properties
            .iter()
            .any(|property| property.name == "Reference" && property.value != reference);
    if reference_changed {
        component.reference_designator = reference.to_string();
        for property in &mut component.properties {
            if property.name == "Reference" {
                property.value = reference.to_string();
            }
        }
    }
    let table_changed = match path {
        Some(path)
            if reference_changed
                || component.instance_references.iter().any(|entry| entry.path == path) =>
        {
            component.set_instance_reference(path, reference)
        }
        _ => false,
    };
    reference_changed || table_changed
}

fn sheet_page_numbers(data: &SchematicData) -> BTreeMap<Uuid, u32> {
    fn visit(
        data: &SchematicData,
        sheet_id: Uuid,
        pages: &mut BTreeMap<Uuid, u32>,
        used: &mut BTreeSet<u32>,
        next: &mut u32,
        visited: &mut BTreeSet<Uuid>,
    ) {
        if !visited.insert(sheet_id) {
            return;
        }
        let Some(sheet) = data.sheets.iter().find(|sheet| sheet.id == sheet_id) else {
            return;
        };
        while used.contains(next) {
            *next = next.saturating_add(1);
        }
        let page = sheet.page_number.filter(|page| *page > 0).unwrap_or(*next);
        pages.insert(sheet_id, page);
        used.insert(page);
        *next = (*next).max(page.saturating_add(1));
        while used.contains(next) {
            *next = next.saturating_add(1);
        }
        let mut children = sheet.children.clone();
        for candidate in &data.sheets {
            if candidate.parent == Some(sheet_id) && !children.contains(&candidate.id) {
                children.push(candidate.id);
            }
        }
        for child in children {
            visit(data, child, pages, used, next, visited);
        }
    }
    let mut pages = BTreeMap::new();
    let mut used: BTreeSet<u32> =
        data.sheets.iter().filter_map(|sheet| sheet.page_number).filter(|page| *page > 0).collect();
    let mut next = 1;
    let mut visited = BTreeSet::new();
    if let Some(root) = data.sheets.iter().find(|sheet| sheet.parent.is_none()) {
        visit(data, root.id, &mut pages, &mut used, &mut next, &mut visited);
    }
    for sheet in &data.sheets {
        visit(data, sheet.id, &mut pages, &mut used, &mut next, &mut visited);
    }
    pages
}

pub(crate) fn component_library_key(component: &Component) -> String {
    if component.library_id.is_empty() {
        component.cache_lib_id().to_string()
    } else {
        component.library_id.clone()
    }
}

fn symbol_definitions_equal(left: &core::Symbol, right: &core::Symbol) -> bool {
    left.name == right.name
        && left.power == right.power
        && left.pin_names_visible == right.pin_names_visible
        && left.pin_numbers_visible == right.pin_numbers_visible
        && (left.pin_name_offset - right.pin_name_offset).abs() <= 1e-9
        && left.properties.len() == right.properties.len()
        && left
            .properties
            .iter()
            .zip(&right.properties)
            .all(|(a, b)| a.name == b.name && a.value == b.value)
        && left.pins.len() == right.pins.len()
        && left.pins.iter().zip(&right.pins).all(|(a, b)| symbol_pins_equal(a, b))
        && left.graphics == right.graphics
}

fn symbol_pins_equal(left: &core::Pin, right: &core::Pin) -> bool {
    left.number == right.number
        && left.name == right.name
        && left.electrical_type == right.electrical_type
        && (left.position.x - right.position.x).abs() <= 1e-9
        && (left.position.y - right.position.y).abs() <= 1e-9
        && (left.position.angle - right.position.angle).abs() <= 1e-9
        && (left.length - right.length).abs() <= 1e-9
        && left.unit == right.unit
        && left.body_style == right.body_style
        && left.graphic == right.graphic
        && left.visible == right.visible
}

fn set_property_value(properties: &mut Vec<ComponentProperty>, name: &str, value: &str) -> bool {
    if let Some(property) = properties.iter_mut().find(|property| property.name == name) {
        if property.value == value {
            return false;
        }
        property.value = value.to_string();
        true
    } else {
        properties.push(ComponentProperty { name: name.to_string(), value: value.to_string() });
        true
    }
}

enum CatalogUpdateOutcome {
    Updated { symbol_updated: bool },
    Unchanged,
    Missing,
}

fn apply_catalog_symbol_update(
    data: &mut SchematicData,
    catalog: &SymbolCatalog,
    index: usize,
    update_value: bool,
    update_footprint: bool,
) -> CatalogUpdateOutcome {
    let key = component_library_key(&data.components[index]);
    let Some(entry) = catalog.find(&key) else {
        return CatalogUpdateOutcome::Missing;
    };
    let embedded = entry.symbol.clone();
    let symbol_updated = data
        .symbols
        .iter()
        .find(|symbol| symbol.name == embedded.name)
        .is_none_or(|current| !symbol_definitions_equal(current, &embedded));
    if symbol_updated {
        kicad_parser::set_embedded_symbol(data, &embedded);
    }
    let mut fields_updated = false;
    let component = &mut data.components[index];
    if symbol_updated {
        component.lib_name.clear();
    }
    if update_value
        && let Some(value) = embedded
            .properties
            .iter()
            .find(|property| property.name == "Value")
            .map(|property| property.value.clone())
    {
        fields_updated |= set_property_value(&mut component.properties, "Value", &value);
    }
    if update_footprint
        && let Some(footprint) = embedded
            .properties
            .iter()
            .find(|property| property.name == "Footprint")
            .map(|property| property.value.clone())
    {
        fields_updated |= set_property_value(&mut component.properties, "Footprint", &footprint);
    }
    if symbol_updated || fields_updated {
        CatalogUpdateOutcome::Updated { symbol_updated }
    } else {
        CatalogUpdateOutcome::Unchanged
    }
}

fn constrain_wire_point(start: Point, point: Point, mode: WireLineMode) -> Point {
    let dx = point.x - start.x;
    let dy = point.y - start.y;
    match mode {
        WireLineMode::Free => point,
        WireLineMode::Orthogonal => {
            if dx.abs() >= dy.abs() {
                Point::new(point.x, start.y)
            } else {
                Point::new(start.x, point.y)
            }
        }
        WireLineMode::Diagonal45 => {
            let ax = dx.abs();
            let ay = dy.abs();
            if ax == 0.0 || ay == 0.0 {
                point
            } else if ay <= ax * 0.41421356237309503 {
                Point::new(point.x, start.y)
            } else if ax <= ay * 0.41421356237309503 {
                Point::new(start.x, point.y)
            } else {
                let length = ax.max(ay);
                Point::new(start.x + length.copysign(dx), start.y + length.copysign(dy))
            }
        }
    }
}

fn synced_pins_for_sheet(sheet: &Sheet) -> Vec<SheetPin> {
    let mut names = Vec::new();
    for label in &sheet.labels {
        if label.label_type == LabelType::Hierarchical && !names.contains(&label.name) {
            names.push(label.name.clone());
        }
    }
    let mut pins = Vec::with_capacity(names.len());
    for (index, name) in names.into_iter().enumerate() {
        if let Some(existing) = sheet.pins.iter().find(|pin| pin.name == name) {
            pins.push(existing.clone());
            continue;
        }
        let min_y = sheet.position.y + 1.27;
        let max_y = (sheet.position.y + sheet.size.y - 1.27).max(min_y);
        let y = (sheet.position.y + sheet.size.y - 2.54 - index as f64 * 2.54).clamp(min_y, max_y);
        pins.push(SheetPin {
            id: Uuid::new_v5(&sheet.id, format!("kaicad-sheet-pin|{name}|{index}").as_bytes()),
            name,
            electrical_type: PinType::Unspecified,
            position: Point::new(sheet.position.x, y),
            rotation: 180.0,
            ..SheetPin::default()
        });
    }
    pins
}

fn validate_field_name(name: &str) -> Result<&str, SchematicEditError> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > FIELD_NAME_MAX_LEN
        || name.chars().any(char::is_control)
    {
        return Err(SchematicEditError::InvalidFieldName);
    }
    Ok(name)
}

fn translated(point: Point, delta: Point) -> Result<Point, SchematicEditError> {
    let translated = Point::new(point.x + delta.x, point.y + delta.y);
    if translated.x.is_finite() && translated.y.is_finite() {
        Ok(translated)
    } else {
        Err(SchematicEditError::InvalidPoint)
    }
}

fn remap_clipboard_uuid(root_id: Uuid, old: Uuid, seed: &str) -> Uuid {
    Uuid::new_v5(&root_id, format!("kaicad-clipboard|{seed}|{old}").as_bytes())
}

/// Replace UUID tokens in preserved S-expression text with fresh IDs.
fn remap_uuid_tokens(source: &str, root_id: Uuid, seed: &str) -> String {
    let bytes = source.as_bytes();
    let mut output = String::with_capacity(source.len());
    let mut index = 0;
    while index < bytes.len() {
        let remaining = bytes.len() - index;
        if remaining >= 36 {
            let candidate = &source[index..index + 36];
            let boundary_before = index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
            let boundary_after = index + 36 == bytes.len()
                || !(bytes[index + 36].is_ascii_alphanumeric() || bytes[index + 36] == b'-');
            if boundary_before
                && boundary_after
                && candidate.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
                && let Ok(old) = Uuid::parse_str(candidate)
            {
                output.push_str(&remap_clipboard_uuid(root_id, old, seed).to_string());
                index += 36;
                continue;
            }
        }
        let character = source[index..].chars().next().expect("valid UTF-8");
        output.push(character);
        index += character.len_utf8();
    }
    output
}

/// Add an automatic junction when wire endpoints meet a wire interior or 3+ ends.
fn sheet_graphic_uuid(sheet: &Sheet, kind: &str, ordinal: usize) -> Uuid {
    Uuid::new_v5(&sheet.id, format!("kaicad-sheet-graphic|{kind}|{ordinal}").as_bytes())
}

fn points_bounds(points: &[Point]) -> Option<[f64; 4]> {
    let first = points.first()?;
    if !first.x.is_finite() || !first.y.is_finite() {
        return None;
    }
    let mut bounds = [first.x, first.y, first.x, first.y];
    for point in &points[1..] {
        if !point.x.is_finite() || !point.y.is_finite() {
            continue;
        }
        bounds[0] = bounds[0].min(point.x);
        bounds[1] = bounds[1].min(point.y);
        bounds[2] = bounds[2].max(point.x);
        bounds[3] = bounds[3].max(point.y);
    }
    Some(bounds)
}

fn connected_bus_lines(sheet: &Sheet, bus_id: Uuid) -> Vec<&Bus> {
    let Some(start) = sheet.buses.iter().position(|bus| bus.id == bus_id) else {
        return Vec::new();
    };
    let mut visited = BTreeSet::new();
    let mut pending = vec![start];
    while let Some(index) = pending.pop() {
        if !visited.insert(index) {
            continue;
        }
        for (other_index, other) in sheet.buses.iter().enumerate() {
            if !visited.contains(&other_index) && buses_touch(&sheet.buses[index], other) {
                pending.push(other_index);
            }
        }
    }
    visited.into_iter().map(|index| &sheet.buses[index]).collect()
}

fn buses_touch(first: &Bus, second: &Bus) -> bool {
    first.points.iter().any(|point| sheet_polyline_distance(&second.points, *point) <= 1e-4)
        || second.points.iter().any(|point| sheet_polyline_distance(&first.points, *point) <= 1e-4)
}

fn translate_wire_attachments(
    sheet: &mut Sheet,
    selected_wire: Uuid,
    anchors: &[Point],
    delta: Point,
) -> Result<(), SchematicEditError> {
    let anchor_at = |point: Point| anchors.iter().any(|anchor| anchor.distance_to(&point) <= 1e-6);
    let auto_junctions: BTreeSet<Uuid> = sheet
        .junctions
        .iter()
        .filter(|junction| is_auto_junction(sheet, junction))
        .map(|junction| junction.id)
        .collect();
    for other in &mut sheet.wires {
        if other.id == selected_wire {
            continue;
        }
        for point in &mut other.points {
            if anchor_at(*point) {
                *point = translated(*point, delta)?;
            }
        }
        if other.points.windows(2).any(|segment| segment[0].distance_to(&segment[1]) <= 1e-6) {
            return Err(SchematicEditError::SamePoint);
        }
    }
    for entry in &mut sheet.bus_entries {
        if anchor_at(entry.position) || anchor_at(entry.end()) {
            entry.position = translated(entry.position, delta)?;
        }
    }
    for junction in &mut sheet.junctions {
        if !auto_junctions.contains(&junction.id) && anchor_at(junction.position) {
            junction.position = translated(junction.position, delta)?;
        }
    }
    for no_connect in &mut sheet.no_connects {
        if anchor_at(no_connect.position) {
            no_connect.position = translated(no_connect.position, delta)?;
        }
    }
    for label in &mut sheet.labels {
        let position = Point::new(label.position.x, label.position.y);
        if anchor_at(position) {
            let next = translated(position, delta)?;
            label.position.x = next.x;
            label.position.y = next.y;
        }
    }
    for label in &mut sheet.directive_labels {
        if anchor_at(label.position) {
            label.position = translated(label.position, delta)?;
        }
    }
    Ok(())
}

pub(crate) fn nearest_segment_projection(
    points: &[Point],
    target: Point,
) -> Option<(usize, Point, f64)> {
    if points.len() < 2 {
        return None;
    }
    let mut best: Option<(f64, usize, Point)> = None;
    for (index, segment) in points.windows(2).enumerate() {
        let [start, end] = segment else { continue };
        if ![start.x, start.y, end.x, end.y].iter().all(|value| value.is_finite()) {
            continue;
        }
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let length_squared = dx * dx + dy * dy;
        let closest = if length_squared == 0.0 {
            *start
        } else {
            let projection =
                ((target.x - start.x) * dx + (target.y - start.y) * dy) / length_squared;
            let t = projection.clamp(0.0, 1.0);
            Point::new(start.x + dx * t, start.y + dy * t)
        };
        let distance = target.distance_to(&closest);
        if best.is_none_or(|(best_distance, _, _)| distance < best_distance) {
            best = Some((distance, index, closest));
        }
    }
    best.map(|(distance, index, point)| (index, point, distance))
}

fn dogleg_elbow(start: Point, end: Point) -> Option<Point> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let ax = dx.abs();
    let ay = dy.abs();
    if ax <= 1e-9 || ay <= 1e-9 || (ax - ay).abs() <= 1e-9 {
        return None;
    }
    let elbow = if ax > ay {
        Point::new(start.x + dx.signum() * ay, end.y)
    } else {
        Point::new(end.x, start.y + dy.signum() * ax)
    };
    Some(elbow)
}

/// Two symmetric 45-degree bends that replace one non-octilinear segment.
///
/// The shorter axis splits in half, so both bends are 45 degrees and the
/// middle segment follows the longer axis. Horizontal, vertical and exact
/// 45-degree segments return `None`.
fn multi_dogleg_bends(start: Point, end: Point) -> Option<(Point, Point)> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let ax = dx.abs();
    let ay = dy.abs();
    if ax <= 1e-9 || ay <= 1e-9 || (ax - ay).abs() <= 1e-9 {
        return None;
    }
    let leg = ax.min(ay) / 2.0;
    let sx = dx.signum();
    let sy = dy.signum();
    let first = Point::new(start.x + sx * leg, start.y + sy * leg);
    let second = Point::new(end.x - sx * leg, end.y - sy * leg);
    Some((first, second))
}

fn nearest_point_on_polyline(points: &[Point], target: Point) -> Option<(f64, Point)> {
    match points {
        [] => None,
        [single] => Some((target.distance_to(single), *single)),
        _ => {
            let mut best: Option<(f64, Point)> = None;
            for segment in points.windows(2) {
                let [start, end] = segment else { continue };
                if ![start.x, start.y, end.x, end.y].iter().all(|value| value.is_finite()) {
                    continue;
                }
                let dx = end.x - start.x;
                let dy = end.y - start.y;
                let length_squared = dx * dx + dy * dy;
                let closest = if length_squared == 0.0 {
                    *start
                } else {
                    let projection =
                        ((target.x - start.x) * dx + (target.y - start.y) * dy) / length_squared;
                    let t = projection.clamp(0.0, 1.0);
                    Point::new(start.x + t * dx, start.y + t * dy)
                };
                let distance = target.distance_to(&closest);
                if best.is_none_or(|(best_distance, _)| distance < best_distance) {
                    best = Some((distance, closest));
                }
            }
            best
        }
    }
}

fn closed_polygon_points(points: &[Point]) -> Vec<Point> {
    let mut closed = points.to_vec();
    if closed.len() > 2 && closed.first() != closed.last() {
        closed.push(closed[0]);
    }
    closed
}

fn sheet_polyline_distance(points: &[Point], point: Point) -> f64 {
    match points {
        [] => f64::INFINITY,
        [single] => point.distance_to(single),
        _ => points
            .windows(2)
            .map(|segment| point.distance_to_segment(&segment[0], &segment[1]))
            .fold(f64::INFINITY, f64::min),
    }
}

fn sheet_graphic_text_box(text: &str, font_size: f64) -> (f64, f64) {
    let height = font_size.max(0.0);
    let width = text.chars().count().max(1) as f64 * height * 0.6;
    (width, height)
}

pub(crate) fn sheet_graphic_bounds(graphic: &SheetGraphic) -> Option<[f64; 4]> {
    match graphic {
        SheetGraphic::Polyline { points, .. } => points_bounds(points),
        SheetGraphic::Bezier { points, .. } => points_bounds(points),
        SheetGraphic::Rectangle { start, end, .. } => {
            if [start.x, start.y, end.x, end.y].iter().any(|value| !value.is_finite()) {
                return None;
            }
            Some([start.x.min(end.x), start.y.min(end.y), start.x.max(end.x), start.y.max(end.y)])
        }
        SheetGraphic::Circle { center, radius, .. } => {
            if !center.x.is_finite() || !center.y.is_finite() || !radius.is_finite() {
                return None;
            }
            Some([center.x - radius, center.y - radius, center.x + radius, center.y + radius])
        }
        SheetGraphic::Arc { start, mid, end, .. } => points_bounds(&[*start, *mid, *end]),
        SheetGraphic::Text { text, position, rotation, font_size, .. } => {
            if !position.x.is_finite()
                || !position.y.is_finite()
                || !rotation.is_finite()
                || !font_size.is_finite()
            {
                return None;
            }
            let (width, height) = sheet_graphic_text_box(text, *font_size);
            let radians = rotation.to_radians();
            let (sin, cos) = radians.sin_cos();
            let corners = [(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)];
            let points: Vec<Point> = corners
                .iter()
                .map(|(x, y)| {
                    Point::new(position.x + x * cos - y * sin, position.y + x * sin + y * cos)
                })
                .collect();
            points_bounds(&points)
        }
        SheetGraphic::TextBox { position, size, rotation, .. } => {
            if !position.x.is_finite()
                || !position.y.is_finite()
                || !size.x.is_finite()
                || !size.y.is_finite()
                || !rotation.is_finite()
            {
                return None;
            }
            let width = size.x.abs();
            let height = size.y.abs();
            let radians = rotation.to_radians();
            let (sin, cos) = radians.sin_cos();
            let corners = [(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)];
            let points: Vec<Point> = corners
                .iter()
                .map(|(x, y)| {
                    Point::new(position.x + x * cos - y * sin, position.y + x * sin + y * cos)
                })
                .collect();
            points_bounds(&points)
        }
        SheetGraphic::Image { position, scale, rotation, data, .. } => {
            if !position.x.is_finite()
                || !position.y.is_finite()
                || !scale.is_finite()
                || !rotation.is_finite()
            {
                return None;
            }
            let (width, height) = sheet_image_size_mm(data, *scale).unwrap_or((0.0, 0.0));
            let radians = rotation.to_radians();
            let (sin, cos) = radians.sin_cos();
            let corners = [(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)];
            let points: Vec<Point> = corners
                .iter()
                .map(|(x, y)| {
                    Point::new(position.x + x * cos - y * sin, position.y + x * sin + y * cos)
                })
                .collect();
            points_bounds(&points)
        }
        SheetGraphic::Table { position, column_widths, row_heights, .. } => {
            if !position.x.is_finite() || !position.y.is_finite() {
                return None;
            }
            let width = column_widths.iter().sum::<f64>();
            let height = row_heights.iter().sum::<f64>();
            Some([position.x, position.y, position.x + width, position.y + height])
        }
    }
}

/// Physical size in millimetres of an embedded PNG image at 300 DPI.
pub(crate) fn sheet_image_size_mm(data: &str, scale: f64) -> Option<(f64, f64)> {
    let bytes = base64_decode(data)?;
    if bytes.len() < 24 || bytes[..8] != [137, 80, 78, 71, 13, 10, 26, 10] {
        return None;
    }
    if &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as f64;
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]) as f64;
    Some((width * 25.4 / 300.0 * scale, height * 25.4 / 300.0 * scale))
}

/// Decode standard base64 text, ignoring ASCII whitespace.
pub(crate) fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(output)
}

/// Encode bytes as standard base64 text with padding.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let combined = (first << 16) | (second << 8) | third;
        output.push(ALPHABET[((combined >> 18) & 63) as usize] as char);
        output.push(ALPHABET[((combined >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            output.push(ALPHABET[((combined >> 6) & 63) as usize] as char);
        } else {
            output.push('=');
        }
        if chunk.len() > 2 {
            output.push(ALPHABET[(combined & 63) as usize] as char);
        } else {
            output.push('=');
        }
    }
    output
}

fn sheet_graphic_text_distance(
    text: &str,
    position: Point,
    rotation: f64,
    font_size: f64,
    point: Point,
) -> f64 {
    let (width, height) = sheet_graphic_text_box(text, font_size);
    let (sin, cos) = rotation.to_radians().sin_cos();
    let dx = point.x - position.x;
    let dy = point.y - position.y;
    let local_x = dx * cos + dy * sin;
    let local_y = -dx * sin + dy * cos;
    let nearest_x = local_x.clamp(0.0, width);
    let nearest_y = local_y.clamp(0.0, height);
    ((local_x - nearest_x).powi(2) + (local_y - nearest_y).powi(2)).sqrt()
}

fn sample_sheet_bezier_points(points: &[Point]) -> Vec<Point> {
    const SEGMENTS: usize = 32;
    let mut sampled = Vec::with_capacity(SEGMENTS + 1);
    for index in 0..=SEGMENTS {
        let t = index as f64 / SEGMENTS as f64;
        let one_minus = 1.0 - t;
        let mut point = Point::new(0.0, 0.0);
        if points.len() == 4 {
            let weights = [
                one_minus * one_minus * one_minus,
                3.0 * one_minus * one_minus * t,
                3.0 * one_minus * t * t,
                t * t * t,
            ];
            for (control, weight) in points.iter().zip(weights) {
                point.x += control.x * weight;
                point.y += control.y * weight;
            }
        } else {
            for control in points {
                point.x += control.x / points.len() as f64;
                point.y += control.y / points.len() as f64;
            }
        }
        sampled.push(point);
    }
    sampled
}

fn sample_sheet_arc_points(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let determinant =
        2.0 * (start.x * (mid.y - end.y) + mid.x * (end.y - start.y) + end.x * (start.y - mid.y));
    if determinant.abs() < 1e-9 {
        return vec![start, mid, end];
    }
    let start_sq = start.x * start.x + start.y * start.y;
    let mid_sq = mid.x * mid.x + mid.y * mid.y;
    let end_sq = end.x * end.x + end.y * end.y;
    let center = Point::new(
        (start_sq * (mid.y - end.y) + mid_sq * (end.y - start.y) + end_sq * (start.y - mid.y))
            / determinant,
        (start_sq * (end.x - mid.x) + mid_sq * (start.x - end.x) + end_sq * (mid.x - start.x))
            / determinant,
    );
    let angle = |point: Point| (point.y - center.y).atan2(point.x - center.x);
    let start_angle = angle(start);
    let mid_angle = angle(mid);
    let end_angle = angle(end);
    let tau = std::f64::consts::TAU;
    let mut sweep = (end_angle - start_angle).rem_euclid(tau);
    if sweep <= 1e-9 {
        sweep = tau;
    }
    if (mid_angle - start_angle).rem_euclid(tau) > sweep {
        sweep -= tau;
    }
    let radius = start.distance_to(&center);
    let segments = 32usize;
    (0..=segments)
        .map(|index| {
            let theta = start_angle + sweep * index as f64 / segments as f64;
            Point::new(center.x + radius * theta.cos(), center.y + radius * theta.sin())
        })
        .collect()
}

fn sheet_graphic_distance(graphic: &SheetGraphic, point: Point) -> f64 {
    match graphic {
        SheetGraphic::Polyline { points, .. } => sheet_polyline_distance(points, point),
        SheetGraphic::Bezier { points, .. } => {
            sheet_polyline_distance(&sample_sheet_bezier_points(points), point)
        }
        SheetGraphic::Rectangle { start, end, fill, .. } => {
            let min_x = start.x.min(end.x);
            let max_x = start.x.max(end.x);
            let min_y = start.y.min(end.y);
            let max_y = start.y.max(end.y);
            if *fill && point.x >= min_x && point.x <= max_x && point.y >= min_y && point.y <= max_y
            {
                return 0.0;
            }
            let corners = [
                Point::new(min_x, min_y),
                Point::new(max_x, min_y),
                Point::new(max_x, max_y),
                Point::new(min_x, max_y),
            ];
            corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .map(|(first, second)| point.distance_to_segment(first, second))
                .fold(f64::INFINITY, f64::min)
        }
        SheetGraphic::Circle { center, radius, fill, .. } => {
            let distance = point.distance_to(center);
            if *fill && distance <= *radius { 0.0 } else { (distance - *radius).abs() }
        }
        SheetGraphic::Arc { start, mid, end, .. } => {
            sheet_polyline_distance(&sample_sheet_arc_points(*start, *mid, *end), point)
        }
        SheetGraphic::Text { text, position, rotation, font_size, .. } => {
            sheet_graphic_text_distance(text, *position, *rotation, *font_size, point)
        }
        SheetGraphic::TextBox { position, size, rotation, .. } => {
            let (sin, cos) = rotation.to_radians().sin_cos();
            let dx = point.x - position.x;
            let dy = point.y - position.y;
            let local_x = dx * cos + dy * sin;
            let local_y = -dx * sin + dy * cos;
            let width = size.x.abs();
            let height = size.y.abs();
            let nearest_x = local_x.clamp(0.0, width);
            let nearest_y = local_y.clamp(0.0, height);
            ((local_x - nearest_x).powi(2) + (local_y - nearest_y).powi(2)).sqrt()
        }
        SheetGraphic::Image { position, scale, rotation, data, .. } => {
            let (width, height) = sheet_image_size_mm(data, *scale).unwrap_or((0.0, 0.0));
            let (sin, cos) = rotation.to_radians().sin_cos();
            let dx = point.x - position.x;
            let dy = point.y - position.y;
            let local_x = dx * cos + dy * sin;
            let local_y = -dx * sin + dy * cos;
            let nearest_x = local_x.clamp(0.0, width);
            let nearest_y = local_y.clamp(0.0, height);
            ((local_x - nearest_x).powi(2) + (local_y - nearest_y).powi(2)).sqrt()
        }
        SheetGraphic::Table { position, column_widths, row_heights, .. } => {
            let width = column_widths.iter().sum::<f64>();
            let height = row_heights.iter().sum::<f64>();
            let nearest_x = point.x.clamp(position.x, position.x + width);
            let nearest_y = point.y.clamp(position.y, position.y + height);
            ((point.x - nearest_x).powi(2) + (point.y - nearest_y).powi(2)).sqrt()
        }
    }
}

fn translate_sheet_graphic(graphic: &mut SheetGraphic, delta: Point) -> bool {
    let translate = |point: &mut Point| match translated(*point, delta) {
        Ok(next) => {
            *point = next;
            true
        }
        Err(_) => false,
    };
    match graphic {
        SheetGraphic::Polyline { points, .. } => points.iter_mut().all(translate),
        SheetGraphic::Bezier { points, .. } => points.iter_mut().all(translate),
        SheetGraphic::Rectangle { start, end, .. } => translate(start) && translate(end),
        SheetGraphic::Circle { center, .. } => translate(center),
        SheetGraphic::Arc { start, mid, end, .. } => {
            translate(start) && translate(mid) && translate(end)
        }
        SheetGraphic::Text { position, .. }
        | SheetGraphic::TextBox { position, .. }
        | SheetGraphic::Image { position, .. }
        | SheetGraphic::Table { position, .. } => translate(position),
    }
}

fn sheet_graphic_preserved_mut(graphic: &mut SheetGraphic) -> &mut Vec<PreservedNode> {
    match graphic {
        SheetGraphic::Polyline { preserved, .. }
        | SheetGraphic::Bezier { preserved, .. }
        | SheetGraphic::Rectangle { preserved, .. }
        | SheetGraphic::Circle { preserved, .. }
        | SheetGraphic::Arc { preserved, .. }
        | SheetGraphic::Text { preserved, .. }
        | SheetGraphic::TextBox { preserved, .. }
        | SheetGraphic::Image { preserved, .. }
        | SheetGraphic::Table { preserved, .. } => preserved,
    }
}

fn set_sheet_graphic_id(graphic: &mut SheetGraphic, new_id: Uuid) {
    match graphic {
        SheetGraphic::Polyline { id, .. }
        | SheetGraphic::Bezier { id, .. }
        | SheetGraphic::Rectangle { id, .. }
        | SheetGraphic::Circle { id, .. }
        | SheetGraphic::Arc { id, .. }
        | SheetGraphic::Text { id, .. }
        | SheetGraphic::TextBox { id, .. }
        | SheetGraphic::Image { id, .. }
        | SheetGraphic::Table { id, .. } => *id = new_id,
    }
}

fn auto_junction_id(sheet_id: Uuid, point: Point) -> Uuid {
    Uuid::new_v5(
        &sheet_id,
        format!("kaicad-schematic-auto-junction|{}|{}", point.x, point.y).as_bytes(),
    )
}

fn is_auto_junction(sheet: &Sheet, junction: &Junction) -> bool {
    if junction.id == auto_junction_id(sheet.id, junction.position) {
        return true;
    }
    let legacy_limit = sheet.junctions.len().saturating_add(64);
    (0..=legacy_limit).any(|ordinal| {
        junction.id
            == Uuid::new_v5(
                &sheet.id,
                format!(
                    "kaicad-schematic-auto-junction|{}|{}|{}",
                    junction.position.x, junction.position.y, ordinal
                )
                .as_bytes(),
            )
    })
}

fn junction_is_needed(sheet: &Sheet, point: Point) -> bool {
    if sheet.no_connects.iter().any(|marker| marker.position == point) {
        return false;
    }
    let mut endpoints = 0usize;
    let mut interior = false;
    for wire in &sheet.wires {
        for segment in wire.points.windows(2) {
            let [start, end] = segment else { unreachable!("a wire segment has two endpoints") };
            if point == *start || point == *end {
                endpoints += 1;
            } else if point.distance_to_segment(start, end) <= 1e-6 {
                interior = true;
            }
        }
    }
    (endpoints >= 1 && interior) || endpoints >= 3
}

fn auto_junction_at(sheet: &mut Sheet, point: Point) {
    if !junction_is_needed(sheet, point)
        || sheet.junctions.iter().any(|junction| junction.position == point)
    {
        return;
    }
    break_wires_at_point(sheet, point);
    sheet.junctions.push(Junction {
        id: auto_junction_id(sheet.id, point),
        position: point,
        preserved: Vec::new(),
    });
}

/// Split every wire whose segment interior passes through `point`.
///
/// This mirrors KiCad's `BreakSegments` when a junction is added: both pieces
/// keep the original stroke and source data, share `point`, and get stable
/// IDs. A point that is already a wire endpoint needs no split.
fn break_wires_at_point(sheet: &mut Sheet, point: Point) {
    let mut index = 0usize;
    while index < sheet.wires.len() {
        let split_segment = {
            let wire = &sheet.wires[index];
            wire.points.windows(2).enumerate().find_map(|(segment, pair)| {
                let [start, end] = pair else { return None };
                if point.distance_to(start) <= 1e-6 || point.distance_to(end) <= 1e-6 {
                    return None;
                }
                (point.distance_to_segment(start, end) <= 1e-6).then_some(segment)
            })
        };
        let Some(segment) = split_segment else {
            index += 1;
            continue;
        };
        let original = sheet.wires[index].clone();
        let mut first_points = original.points[..=segment].to_vec();
        first_points.push(point);
        let mut second_points = vec![point];
        second_points.extend_from_slice(&original.points[segment + 1..]);
        let mut ordinal = sheet.wires.len();
        let mut new_id = Uuid::new_v5(
            &sheet.id,
            format!(
                "kaicad-schematic-wire-break|{}|{}|{}|{}|{}",
                original.id, point.x, point.y, segment, ordinal
            )
            .as_bytes(),
        );
        while sheet.wires.iter().any(|wire| wire.id == new_id) {
            ordinal += 1;
            new_id = Uuid::new_v5(
                &sheet.id,
                format!(
                    "kaicad-schematic-wire-break|{}|{}|{}|{}|{}",
                    original.id, point.x, point.y, segment, ordinal
                )
                .as_bytes(),
            );
        }
        sheet.wires[index].points = first_points;
        sheet.wires.push(Wire { id: new_id, points: second_points, preserved: original.preserved });
        index += 1;
    }
}

fn normalize_auto_junctions(sheet: &mut Sheet, suppressed: &[Point]) {
    let auto_ids: BTreeSet<Uuid> = sheet
        .junctions
        .iter()
        .filter(|junction| is_auto_junction(sheet, junction))
        .map(|junction| junction.id)
        .collect();
    let stale: BTreeSet<Uuid> = sheet
        .junctions
        .iter()
        .filter(|junction| {
            auto_ids.contains(&junction.id) && !junction_is_needed(sheet, junction.position)
        })
        .map(|junction| junction.id)
        .collect();
    sheet.junctions.retain(|junction| !stale.contains(&junction.id));
    let mut candidates = Vec::new();
    for wire in &sheet.wires {
        for point in &wire.points {
            if suppressed.iter().any(|skip| skip.distance_to(point) <= 1e-6)
                || candidates.iter().any(|existing: &Point| existing.distance_to(point) <= 1e-6)
            {
                continue;
            }
            candidates.push(*point);
        }
    }
    for point in candidates {
        auto_junction_at(sheet, point);
    }
}

fn symbol_reference_prefix(template: &str, power: bool) -> String {
    let trimmed = template.trim();
    if power {
        if trimmed.starts_with("#PWR") || trimmed.starts_with("#FLG") {
            return trimmed.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?').to_string();
        }
        return "#PWR".to_string();
    }
    let prefix = annotation_prefix(trimmed);
    if prefix == "U" && trimmed.is_empty() { "U".to_string() } else { prefix }
}

fn next_free_reference(prefix: &str, power: bool, components: &[Component]) -> String {
    let used: BTreeSet<&str> =
        components.iter().map(|component| component.reference_designator.as_str()).collect();
    let mut number = 1u32;
    loop {
        let candidate =
            if power { format!("{prefix}{number:02}") } else { format!("{prefix}{number}") };
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
        number += 1;
    }
}

fn set_or_insert_property(properties: &mut Vec<ComponentProperty>, name: &str, value: &str) {
    if let Some(property) = properties.iter_mut().find(|property| property.name == name) {
        property.value = value.to_string();
    } else {
        properties.push(ComponentProperty { name: name.to_string(), value: value.to_string() });
    }
}

fn symbol_extent(symbol: &core::Symbol, unit: u32, body_style: u32) -> f64 {
    let mut extent = 2.54_f64;
    for pin in &symbol.pins {
        if (pin.unit == 0 || pin.unit == unit)
            && (pin.body_style == 0 || pin.body_style == body_style)
        {
            extent = extent.max(pin.position.x.abs()).max(pin.position.y.abs());
        }
    }
    for graphic in &symbol.graphics {
        let style = graphic.style();
        if (style.unit == 0 || style.unit == unit)
            && (style.body_style == 0 || style.body_style == body_style)
        {
            match graphic {
                core::symbol::SymbolGraphic::Rectangle { start, end, .. } => {
                    extent = extent
                        .max(start.x.abs())
                        .max(start.y.abs())
                        .max(end.x.abs())
                        .max(end.y.abs());
                }
                core::symbol::SymbolGraphic::Circle { center, radius, .. } => {
                    extent = extent
                        .max(center.x.abs() + radius.abs())
                        .max(center.y.abs() + radius.abs());
                }
                core::symbol::SymbolGraphic::Polyline { points, .. } => {
                    for point in points {
                        extent = extent.max(point.x.abs()).max(point.y.abs());
                    }
                }
                _ => {}
            }
        }
    }
    extent + 1.27
}

fn valid_sheet_file_name(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && !value.starts_with('/')
        && !value.starts_with('\\')
        && !value.contains("..")
        && !value.chars().any(char::is_control)
}

fn sheet_file_slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let slug = slug.trim_matches('_').to_string();
    if slug.is_empty() { "sheet".to_string() } else { slug }
}

/// Bounds of a component's rendered geometry, or placeholder bounds.
fn component_bounds(component: &Component, symbol: Option<&core::Symbol>) -> Option<[f64; 4]> {
    if let Some(bounds) = symbol.and_then(|symbol| schematic_symbol_bounds(component, symbol)) {
        return Some(bounds);
    }
    let center = component.placement.position;
    if !center.x.is_finite() || !center.y.is_finite() {
        return None;
    }
    Some([
        center.x - COMPONENT_WIDTH / 2.0,
        center.y - COMPONENT_HEIGHT / 2.0,
        center.x + COMPONENT_WIDTH / 2.0,
        center.y + COMPONENT_HEIGHT / 2.0,
    ])
}

fn clamped_zoom(current: f64, factor: f64) -> Option<f64> {
    if !factor.is_finite() || factor <= 0.0 {
        return None;
    }
    let zoom = (current * factor).clamp(MIN_SCHEMATIC_ZOOM, MAX_SCHEMATIC_ZOOM);
    (zoom != current).then_some(zoom)
}

fn snap_point(point: Point, grid: f64) -> Point {
    Point::new((point.x / grid).round() * grid, (point.y / grid).round() * grid)
}

fn consider_hit(
    best: &mut Option<(f64, SchematicSelection)>,
    tolerance: f64,
    distance: f64,
    selection: SchematicSelection,
) {
    if distance <= tolerance && best.is_none_or(|(best_distance, _)| distance < best_distance) {
        *best = Some((distance, selection));
    }
}

fn push_bounded(stack: &mut Vec<SchematicData>, data: SchematicData) {
    if stack.len() == MAX_SCHEMATIC_HISTORY {
        stack.remove(0);
    }
    stack.push(data);
}

/// Resolve a placed component to its embedded cached symbol definition.
pub(crate) fn resolve_schematic_symbol<'a>(
    data: &'a SchematicData,
    component: &Component,
) -> Option<&'a core::Symbol> {
    let key = component.cache_lib_id();
    data.symbols.iter().find(|symbol| symbol.name == key || symbol.name == component.library_id)
}

/// Whether a symbol graphic belongs to the component's unit and body style.
pub(crate) fn symbol_graphic_applies(
    style: &core::symbol::SymbolGraphicStyle,
    component: &Component,
) -> bool {
    (style.unit == 0 || component.placement.unit == 0 || style.unit == component.placement.unit)
        && (style.body_style == 0
            || component.placement.body_style == 0
            || style.body_style == component.placement.body_style)
}

/// Whether a symbol pin belongs to the component's unit and body style.
pub(crate) fn symbol_pin_applies(pin: &core::Pin, component: &Component) -> bool {
    (pin.unit == 0 || component.placement.unit == 0 || pin.unit == component.placement.unit)
        && (pin.body_style == 0
            || component.placement.body_style == 0
            || pin.body_style == component.placement.body_style)
}

/// Bounds of the rendered symbol geometry and pins in schematic millimetres.
pub(crate) fn schematic_symbol_bounds(
    component: &Component,
    symbol: &core::Symbol,
) -> Option<[f64; 4]> {
    let mut points = Vec::new();
    let mut saw = false;
    let map = |p: Point| component.placement.transform_library_point(p);
    for graphic in &symbol.graphics {
        if !symbol_graphic_applies(graphic.style(), component) {
            continue;
        }
        saw = true;
        match graphic {
            core::symbol::SymbolGraphic::Rectangle { start, end, .. } => {
                for corner in [*start, *end, Point::new(start.x, end.y), Point::new(end.x, start.y)]
                {
                    if let Some(mapped) = map(corner) {
                        points.push(mapped);
                    }
                }
            }
            core::symbol::SymbolGraphic::Circle { center, radius, .. } => {
                for corner in [
                    Point::new(center.x - *radius, center.y - *radius),
                    Point::new(center.x + *radius, center.y + *radius),
                ] {
                    if let Some(mapped) = map(corner) {
                        points.push(mapped);
                    }
                }
            }
            core::symbol::SymbolGraphic::Polyline { points: line, .. } => {
                for p in line {
                    if let Some(mapped) = map(*p) {
                        points.push(mapped);
                    }
                }
            }
            core::symbol::SymbolGraphic::Arc { start, mid, end, .. } => {
                if let (Some(start), Some(mid), Some(end)) = (map(*start), map(*mid), map(*end)) {
                    points.extend(arc_polyline(start, mid, end));
                }
            }
            core::symbol::SymbolGraphic::Text { position, .. } => {
                if let Some(mapped) = map(*position) {
                    points.push(mapped);
                }
            }
        }
    }
    for pin in &symbol.pins {
        if !symbol_pin_applies(pin, component) {
            continue;
        }
        if let Some(connection) = component.placement.pin_connection(pin) {
            saw = true;
            points.push(connection);
        }
        if let Some(root) = component.placement.pin_root(pin) {
            saw = true;
            points.push(root);
        }
    }
    if !saw || points.is_empty() {
        return None;
    }
    let min_x = points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let min_y = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let max_x = points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    let max_y = points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    min_x.is_finite().then_some([min_x, min_y, max_x, max_y])
}

/// Sample the circular arc through `start`, `mid` and `end` in schematic space.
///
/// The points lie on the circle through the three inputs, from `start` to `end`
/// through `mid`. Degenerate or collinear inputs return the three points.
/// Points are spaced by at most 10 degrees, bounded to 2..=72 segments.
pub(crate) fn arc_polyline(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let d =
        2.0 * (start.x * (mid.y - end.y) + mid.x * (end.y - start.y) + end.x * (start.y - mid.y));
    if !d.is_finite() || d.abs() < 1e-9 {
        return vec![start, mid, end];
    }
    let a2 = start.x * start.x + start.y * start.y;
    let b2 = mid.x * mid.x + mid.y * mid.y;
    let c2 = end.x * end.x + end.y * end.y;
    let center = Point::new(
        (a2 * (mid.y - end.y) + b2 * (end.y - start.y) + c2 * (start.y - mid.y)) / d,
        (a2 * (end.x - mid.x) + b2 * (start.x - end.x) + c2 * (mid.x - start.x)) / d,
    );
    let radius = center.distance_to(&start);
    if !radius.is_finite() || radius <= 0.0 {
        return vec![start, mid, end];
    }
    let angle_of = |point: Point| (point.y - center.y).atan2(point.x - center.x);
    let start_angle = angle_of(start);
    let mid_angle = angle_of(mid);
    let end_angle = angle_of(end);
    let tau = std::f64::consts::TAU;
    let forward = (end_angle - start_angle).rem_euclid(tau);
    let mid_offset = (mid_angle - start_angle).rem_euclid(tau);
    let (direction, sweep) =
        if mid_offset <= forward + 1e-9 { (1.0, forward) } else { (-1.0, tau - forward) };
    if sweep <= 1e-9 {
        return vec![start, end];
    }
    let steps = ((sweep / (std::f64::consts::PI / 18.0)).ceil() as usize).clamp(2, 72);
    (0..=steps)
        .map(|index| {
            if index == 0 {
                return start;
            }
            if index == steps {
                return end;
            }
            let angle = start_angle + direction * sweep * (index as f64 / steps as f64);
            Point::new(center.x + radius * angle.cos(), center.y + radius * angle.sin())
        })
        .collect()
}

/// Hit-test one component using its parsed symbol body and pins.
///
/// Components with a resolved symbol use the real geometry; unresolved symbols
/// and symbols with no drawable geometry fall back to the placeholder bounds.
/// Bounds of a placed field's drawn text in schematic millimetres.
fn field_text_bounds(
    component: &Component,
    placement: &ComponentPropertyPlacement,
    text: &str,
) -> [f64; 4] {
    let characters = text.chars().count().max(1) as f64;
    let font = placement.font_size.max(0.1);
    let width = characters * font * 0.8;
    let height = font * 1.4;
    let mut angle = placement.rotation.rem_euclid(180.0);
    if component.placement.swaps_field_orientation() {
        angle = if angle < 45.0 { 90.0 } else { 0.0 };
    }
    let (width, height) = if angle >= 45.0 { (height, width) } else { (width, height) };
    let offset_x = if placement.justify_left {
        width / 2.0
    } else if placement.justify_right {
        -width / 2.0
    } else {
        0.0
    };
    let center_x = placement.position.x + offset_x;
    let center_y = placement.position.y;
    [
        center_x - width / 2.0,
        center_y - height / 2.0,
        center_x + width / 2.0,
        center_y + height / 2.0,
    ]
}

/// Name of the field whose drawn text covers `point`, if any.
fn field_hit_at_component(
    component: &Component,
    point: Point,
    tolerance: f64,
    include_hidden: bool,
) -> Option<String> {
    for placement in component.property_placements.iter().rev() {
        if !placement.visible && !include_hidden {
            continue;
        }
        let value = component
            .properties
            .iter()
            .find(|property| property.name == placement.name)
            .map(|property| property.value.as_str())
            .unwrap_or_else(|| {
                if placement.name == "Reference" {
                    component.reference_designator.as_str()
                } else {
                    ""
                }
            });
        if value.is_empty() && !placement.show_name {
            continue;
        }
        let text = if placement.show_name {
            format!("{}: {value}", placement.name)
        } else {
            value.to_string()
        };
        let [min_x, min_y, max_x, max_y] = field_text_bounds(component, placement, &text);
        if point.x >= min_x - tolerance
            && point.x <= max_x + tolerance
            && point.y >= min_y - tolerance
            && point.y <= max_y + tolerance
        {
            return Some(placement.name.clone());
        }
    }
    None
}

pub(crate) fn component_hit_test(
    component: &Component,
    symbol: Option<&core::Symbol>,
    point: Point,
    tolerance: f64,
) -> bool {
    if let Some(symbol) = symbol {
        if let Some(hit) = symbol_geometry_hit(component, symbol, point, tolerance) {
            return hit;
        }
    }
    placeholder_component_hit(component, point)
}

fn pin_hit_index(
    component: &Component,
    symbol: &core::Symbol,
    point: Point,
    tolerance: f64,
) -> Option<usize> {
    let mut best: Option<(f64, usize)> = None;
    for (index, pin) in symbol.pins.iter().enumerate() {
        if !symbol_pin_applies(pin, component) {
            continue;
        }
        let (Some(root), Some(connection)) =
            (component.placement.pin_root(pin), component.placement.pin_connection(pin))
        else {
            continue;
        };
        let distance = point.distance_to_segment(&root, &connection);
        if distance <= tolerance && best.is_none_or(|(best_distance, _)| distance < best_distance) {
            best = Some((distance, index));
        }
    }
    best.map(|(_, index)| index)
}

fn placeholder_component_hit(component: &Component, point: Point) -> bool {
    let center = component.placement.position;
    center.x.is_finite()
        && center.y.is_finite()
        && (point.x - center.x).abs() <= COMPONENT_WIDTH / 2.0
        && (point.y - center.y).abs() <= COMPONENT_HEIGHT / 2.0
}

/// `None` when the symbol has no applicable drawable geometry.
fn symbol_geometry_hit(
    component: &Component,
    symbol: &core::Symbol,
    point: Point,
    tolerance: f64,
) -> Option<bool> {
    let mut saw_geometry = false;
    for graphic in &symbol.graphics {
        if !symbol_graphic_applies(graphic.style(), component) {
            continue;
        }
        match graphic {
            core::symbol::SymbolGraphic::Rectangle { start, end, .. } => {
                saw_geometry = true;
                let (Some(a), Some(b)) = (
                    component.placement.transform_library_point(*start),
                    component.placement.transform_library_point(*end),
                ) else {
                    continue;
                };
                let min_x = a.x.min(b.x) - tolerance;
                let max_x = a.x.max(b.x) + tolerance;
                let min_y = a.y.min(b.y) - tolerance;
                let max_y = a.y.max(b.y) + tolerance;
                if point.x >= min_x && point.x <= max_x && point.y >= min_y && point.y <= max_y {
                    return Some(true);
                }
            }
            core::symbol::SymbolGraphic::Circle { center, radius, .. } => {
                saw_geometry = true;
                if let Some(center) = component.placement.transform_library_point(*center) {
                    if point.distance_to(&center) <= radius.abs() + tolerance {
                        return Some(true);
                    }
                }
            }
            core::symbol::SymbolGraphic::Polyline { points, style } => {
                let mapped: Vec<Point> = points
                    .iter()
                    .filter_map(|p| component.placement.transform_library_point(*p))
                    .collect();
                if mapped.len() < 2 {
                    continue;
                }
                saw_geometry = true;
                if polyline_distance(point, &mapped) <= tolerance {
                    return Some(true);
                }
                let closed = mapped[0].distance_to(&mapped[mapped.len() - 1]) < 1e-6;
                if (closed || style.fill != core::symbol::SymbolFill::None)
                    && point_in_polygon(point, &mapped)
                {
                    return Some(true);
                }
            }
            core::symbol::SymbolGraphic::Arc { start, mid, end, style } => {
                let (Some(start), Some(mid), Some(end)) = (
                    component.placement.transform_library_point(*start),
                    component.placement.transform_library_point(*mid),
                    component.placement.transform_library_point(*end),
                ) else {
                    continue;
                };
                let mapped = arc_polyline(start, mid, end);
                saw_geometry = true;
                if polyline_distance(point, &mapped) <= tolerance {
                    return Some(true);
                }
                if style.fill != core::symbol::SymbolFill::None && point_in_polygon(point, &mapped)
                {
                    return Some(true);
                }
            }
            core::symbol::SymbolGraphic::Text { .. } => {}
        }
    }
    for pin in &symbol.pins {
        if !symbol_pin_applies(pin, component) || !pin.visible {
            continue;
        }
        let (Some(connection), Some(root)) =
            (component.placement.pin_connection(pin), component.placement.pin_root(pin))
        else {
            continue;
        };
        saw_geometry = true;
        if point.distance_to_segment(&connection, &root) <= tolerance
            || point.distance_to(&connection) <= tolerance
        {
            return Some(true);
        }
    }
    saw_geometry.then_some(false)
}

fn polyline_distance(point: Point, points: &[Point]) -> f64 {
    points
        .windows(2)
        .map(|segment| point.distance_to_segment(&segment[0], &segment[1]))
        .fold(f64::INFINITY, f64::min)
}

fn point_in_polygon(point: Point, polygon: &[Point]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = polygon.len() - 1;
    for index in 0..polygon.len() {
        let a = polygon[index];
        let b = polygon[previous];
        if ((a.y > point.y) != (b.y > point.y))
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
        previous = index;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> SchematicData {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kicad-parser/tests/fixtures/compat.kicad_sch");
        crate::document::load_schematic(path).expect("fixture loads").data
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("kaicad-gui-schematic-{}-{}", std::process::id(), Uuid::new_v4()))
            .join(name)
    }

    #[test]
    fn selected_grid_pitch_controls_object_and_wire_snapping() {
        let mut document = SchematicDocument::empty();
        assert!((document.grid_mm() - WIRE_GRID).abs() < 1e-12);
        assert!(!document.set_grid_mm(0.0));
        assert!(!document.set_grid_mm(f64::NAN));
        assert!((document.grid_mm() - WIRE_GRID).abs() < 1e-12);
        assert!(document.set_grid_mm(0.635));
        assert!(!document.dirty());
        let resolved =
            document.resolve_wire_point(Point::new(0.62, 0.62), true).expect("snap to 25 mil");
        assert!((resolved.x - 0.635).abs() < 1e-9);
        assert!((resolved.y - 0.635).abs() < 1e-9);
        let junction = document.place_junction(Point::new(0.62, 0.62)).expect("junction");
        let placed = document.data().sheets[0]
            .junctions
            .iter()
            .find(|item| item.id == junction)
            .expect("placed junction");
        assert!((placed.position.x - 0.635).abs() < 1e-9);
        assert!((placed.position.y - 0.635).abs() < 1e-9);
        let history = document.undo_len();
        assert!(document.set_grid_mm(2.54));
        assert_eq!(document.undo_len(), history);
        assert!(
            (document.resolve_wire_point(Point::new(2.5, 2.5), true).expect("snap to 100 mil").x
                - 2.54)
                .abs()
                < 1e-9
        );
    }

    #[test]
    fn demo_document_has_content_and_fits() {
        let document = SchematicDocument::demo();
        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires.len(), 4);
        assert_eq!(root.labels.len(), 2);
        assert_eq!(root.junctions.len(), 1);
        assert_eq!(root.no_connects.len(), 1);
        assert_eq!(document.data().components.len(), 1);
        assert_eq!(document.data().sheets.len(), 2);
        assert!(SchematicTransform::for_data(document.data(), 800.0, 500.0).is_some());
    }

    #[test]
    fn empty_document_has_a_root_sheet() {
        let document = SchematicDocument::empty();
        assert_eq!(document.root_sheet().expect("root").name, "Root");
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert!(!document.dirty());
    }

    #[test]
    fn wire_capture_adds_undoes_and_redoes_a_wire() {
        let mut document = SchematicDocument::empty();
        assert_eq!(document.begin_wire(Point::new(10.0, 10.0)).expect("start"), WireClick::Started);
        assert_eq!(document.add_wire(Point::new(20.0, 10.0)).expect("add"), WireClick::Added);

        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires.len(), 1);
        assert_eq!(root.wires[0].points.len(), 2);
        assert!(document.dirty());
        assert!(document.can_undo());

        assert!(document.undo());
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert!(document.can_redo());

        assert!(document.redo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 1);
    }

    #[test]
    fn wire_endpoints_snap_to_the_grid_and_reject_a_same_point() {
        let mut document = SchematicDocument::empty();
        document.begin_wire(Point::new(10.1, 9.9)).expect("start");
        document.add_wire(Point::new(20.1, 9.9)).expect("add");
        let wire = &document.root_sheet().expect("root").wires[0];
        assert!((wire.points[0].x - 10.16).abs() < 1e-9);
        assert!((wire.points[0].y - 10.16).abs() < 1e-9);
        assert!((wire.points[1].x - 20.32).abs() < 1e-9);

        document.begin_wire(Point::new(5.0, 5.0)).expect("start");
        assert_eq!(document.add_wire(Point::new(5.0, 5.0)), Err(SchematicEditError::SamePoint));
    }

    #[test]
    fn continuous_wire_preview_finishes_as_one_undoable_chain() {
        let mut document = SchematicDocument::empty();
        assert_eq!(document.wire_click(Point::new(10.0, 10.0), true), Ok(WireClick::Started));
        assert_eq!(document.wire_click(Point::new(20.0, 10.0), true), Ok(WireClick::Continued));
        assert_eq!(document.wire_click(Point::new(20.0, 20.0), true), Ok(WireClick::Continued));
        assert_eq!(document.pending_points().len(), 3);
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert_eq!(document.undo_len(), 0);
        assert!(!document.dirty());

        assert_eq!(document.finish_wire(), Ok(2));
        assert!(document.pending_points().is_empty());
        let wires = &document.root_sheet().expect("root").wires;
        assert_eq!(wires.len(), 2);
        assert_eq!(wires[0].points[1], wires[1].points[0]);
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());

        assert!(document.undo());
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert!(document.redo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 2);
    }

    #[test]
    fn wire_backspace_and_shift_grid_override_only_affect_pending_geometry() {
        let mut document = SchematicDocument::empty();
        let start = Point::new(1.03, 2.09);
        let middle = Point::new(4.56, 7.89);
        let end = Point::new(8.12, 9.1);
        document.wire_click(start, false).expect("unsnapped start");
        document.wire_click(middle, false).expect("unsnapped middle");
        document.wire_click(end, false).expect("unsnapped end");
        assert_eq!(document.pending_points(), &[start, middle, end]);
        assert!(document.undo_last_wire_point());
        assert_eq!(document.pending_points(), &[start, middle]);
        assert!(!document.dirty());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 0);

        assert_eq!(document.finish_wire(), Ok(1));
        assert_eq!(document.root_sheet().expect("root").wires[0].points, vec![start, middle]);
        document.wire_click(Point::new(1.0, 1.0), true).expect("new start");
        assert!(!document.undo_last_wire_point());
        assert_eq!(document.pending_points().len(), 1);
    }

    #[test]
    fn finishing_or_cancelling_a_start_only_wire_has_no_document_effect() {
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(10.0, 10.0), true).expect("start");
        assert_eq!(document.finish_wire(), Ok(0));
        assert_eq!(document.finish_wire(), Err(SchematicEditError::NotStarted));
        document.begin_wire(Point::new(20.0, 20.0)).expect("another start");
        document.cancel_wire();
        assert!(document.pending_points().is_empty());
        assert!(document.root_sheet().expect("root").wires.is_empty());
        assert_eq!(document.undo_len(), 0);
        assert!(!document.dirty());
    }

    #[test]
    fn captured_wire_saves_and_reloads() {
        let path = temp_path("nested/captured.kicad_sch");
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(10.0, 10.0), true).expect("start");
        document.wire_click(Point::new(20.0, 10.0), true).expect("end");
        assert_eq!(document.finish_wire(), Ok(1));
        document.save_path(&path).expect("save");
        assert!(!document.dirty());

        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&path).expect("reopen");
        assert_eq!(reopened.root_sheet().expect("root").wires.len(), 1);
        assert_eq!(reopened.data().sheets.len(), 1);
        assert_eq!(reopened.path(), Some(path.as_path()));
        let _ = std::fs::remove_dir_all(path.parent().and_then(Path::parent).expect("temp root"));
    }

    #[test]
    fn failed_open_preserves_the_current_schematic() {
        let mut document = SchematicDocument::demo();
        let wires = document.root_sheet().expect("root").wires.len();
        let path = temp_path("not-a-schematic.kicad_pcb");
        assert!(document.open_path(path).is_err());
        assert_eq!(document.root_sheet().expect("root").wires.len(), wires);
        assert_eq!(document.path(), None);
    }

    #[test]
    fn selection_filter_limits_hit_testing_by_object_type() {
        let mut document = SchematicDocument::demo();
        let component_id = document.data().components[0].id;
        assert_eq!(
            document.select_at(Point::new(57.0, 50.0), 3.0),
            Some(SchematicSelection::Component(component_id))
        );
        document
            .set_selection_filter(SelectionFilter { components: false, ..SelectionFilter::all() });
        assert_eq!(document.select_at(Point::new(57.0, 50.0), 3.0), None);

        let label_id = document.root_sheet().expect("root").labels[0].id;
        document.set_selection_filter(SelectionFilter {
            components: false,
            wires: false,
            junctions: false,
            no_connects: false,
            labels: true,
        });
        assert_eq!(
            document.select_at(Point::new(30.0, 50.0), 0.1),
            Some(SchematicSelection::Label(label_id))
        );

        let mut none = SelectionFilter::all();
        none.set_all(false);
        document.set_selection_filter(none);
        assert_eq!(document.select_at(Point::new(30.0, 50.0), 3.0), None);
        assert!(document.select_label(label_id));
        assert_eq!(document.selection(), Some(SchematicSelection::Label(label_id)));
    }

    #[test]
    fn search_lists_symbols_and_labels_and_selects_a_label() {
        let mut document = SchematicDocument::demo();
        assert_eq!(document.search("").len(), 3);
        let gnd = document.search("gnd");
        assert_eq!(gnd.len(), 1);
        assert_eq!(gnd[0].kind, SchematicSearchKind::Label);
        assert!(gnd[0].description.contains("GND"));
        assert!(document.select_label(gnd[0].id));
        assert_eq!(document.selection(), Some(SchematicSelection::Label(gnd[0].id)));
        let value = document.search("10k");
        assert_eq!(value.len(), 1);
        assert_eq!(value[0].kind, SchematicSearchKind::Component);
        assert!(value[0].description.contains("R1"));
        assert!(document.search("no-such-value").is_empty());
    }

    #[test]
    fn search_options_cover_case_words_wildcards_regex_and_cross_sheet() {
        let mut document = SchematicDocument::demo();
        let active = document.active_sheet_id().expect("active sheet");
        let child =
            document.data().sheets.iter().find(|sheet| sheet.id != active).expect("child sheet").id;
        let label_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"kaicad-search-child-label");
        {
            let mut data = document.data().clone();
            let sheet = data.sheets.iter_mut().find(|sheet| sheet.id == child).expect("child");
            sheet.labels.push(Label {
                id: label_id,
                name: "CHILD_SIGNAL".to_string(),
                label_type: LabelType::Local,
                position: LabelPosition::default(),
                preserved: Vec::new(),
            });
            document = SchematicDocument::from_data(data);
        }
        let case = SchematicSearchOptions { match_case: true, ..Default::default() };
        assert!(document.search_with_options("gnd", case).expect("case").is_empty());
        assert_eq!(document.search_with_options("GND", case).expect("case hit").len(), 1);

        let words = SchematicSearchOptions { whole_words: true, ..Default::default() };
        assert_eq!(document.search_with_options("GN", words).expect("partial word").len(), 0);
        assert_eq!(document.search_with_options("GND", words).expect("whole word").len(), 1);

        assert_eq!(
            document
                .search_with_options("CHILD*", SchematicSearchOptions::default())
                .expect("wildcard")
                .len(),
            1
        );
        assert_eq!(
            document
                .search_with_options(
                    "CHILD_SIGNAL",
                    SchematicSearchOptions { use_wildcards: false, ..Default::default() }
                )
                .expect("literal")
                .len(),
            1
        );

        let regex = SchematicSearchOptions { use_regex: true, ..Default::default() };
        assert_eq!(document.search_with_options("^CHILD_.*L$", regex).expect("regex").len(), 1);
        assert_eq!(
            document.search_with_options("(", regex),
            Err(SchematicEditError::InvalidSearchPattern)
        );

        let active_only = SchematicSearchOptions { cross_sheets: false, ..Default::default() };
        assert!(
            document
                .search_with_options("CHILD_SIGNAL", active_only)
                .expect("active only")
                .is_empty()
        );
        assert_eq!(
            document
                .search_with_options("CHILD_SIGNAL", SchematicSearchOptions::default())
                .expect("all sheets")
                .len(),
            1
        );

        assert!(document.select_label(label_id));
        assert_eq!(document.active_sheet_id(), Some(child));
        assert_eq!(document.selection(), Some(SchematicSelection::Label(label_id)));
        assert_eq!(document.replace_text("CHILD_SIGNAL", "NEXT").expect("replace child label"), 1);
        assert_eq!(document.root_sheet().expect("root").name, "Root");
        assert_eq!(
            document.data().sheets.iter().find(|sheet| sheet.id == child).expect("child").labels[0]
                .name,
            "NEXT"
        );
    }

    #[test]
    fn selection_uses_visible_component_geometry_after_zoom_and_pan() {
        let mut document = SchematicDocument::from_data(fixture());
        assert_eq!(document.tool(), SchematicTool::Select);
        let component = document.data().components[0].clone();
        document.zoom_at(2.0, [250.0, 150.0], [800.0, 500.0]);
        document.pan(3.0, -2.0);
        let transform =
            SchematicTransform::for_view(document.data(), 800.0, 500.0, document.view())
                .expect("transform");
        let screen = transform
            .schematic_to_screen(component.placement.position.x, component.placement.position.y);
        let point = transform.screen_to_schematic(screen[0], screen[1]);
        assert_eq!(
            document.select_at(Point::new(point[0], point[1]), 6.0 / transform.scale()),
            Some(SchematicSelection::Component(component.id))
        );
        assert!(document.select_component(component.id));
        assert_eq!(document.selection(), Some(SchematicSelection::Component(component.id)));
        assert_eq!(document.selected_component().map(|item| item.id), Some(component.id));
        assert!(!document.select_component(Uuid::new_v4()));
        assert_eq!(
            document.select_at(Point::new(f64::NAN, 0.0), 0.0),
            Some(SchematicSelection::Component(component.id))
        );
        assert_eq!(
            document.select_at(
                Point::new(component.placement.position.x + 1000.0, component.placement.position.y),
                0.01,
            ),
            None
        );
    }

    #[test]
    fn selected_wire_deletion_and_fields_share_undo_redo_history() {
        let mut document = SchematicDocument::demo();
        let component_id = document.data().components[0].id;
        let wire = document.root_sheet().expect("root").wires[0].clone();
        let wire_id = wire.id;
        let wire_middle = Point::new(
            (wire.points[0].x + wire.points[1].x) / 2.0,
            (wire.points[0].y + wire.points[1].y) / 2.0,
        );
        assert!(document.select_component(component_id));
        assert!(
            document
                .set_selected_component_fields(Some("22k"), Some("Resistor_SMD:R_0805_2012Metric"))
                .expect("valid fields")
        );
        assert!(
            !document
                .set_selected_component_fields(Some("22k"), Some("Resistor_SMD:R_0805_2012Metric"))
                .expect("no-op")
        );
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());

        assert_eq!(document.select_at(wire_middle, 0.01), Some(SchematicSelection::Wire(wire_id)));
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Wire(wire_id)));
        assert_eq!(document.root_sheet().expect("root").wires.len(), 3);
        assert_eq!(document.selection(), None);
        assert_eq!(document.undo_len(), 2);
        assert_eq!(document.delete_selected(), Err(SchematicEditError::NoSelection));

        document.clear_selection();
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 4);
        assert!(document.undo());
        assert_eq!(
            document.data().components[0]
                .properties
                .iter()
                .find(|p| p.name == "Value")
                .map(|p| p.value.as_str()),
            Some("10k")
        );
        assert!(document.redo());
        assert_eq!(
            document.data().components[0]
                .properties
                .iter()
                .find(|p| p.name == "Value")
                .map(|p| p.value.as_str()),
            Some("22k")
        );
        assert!(document.redo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 3);
        for index in 0..MAX_SCHEMATIC_HISTORY + 4 {
            assert!(document.select_component(component_id));
            assert!(
                document
                    .set_selected_component_fields(Some(&index.to_string()), None)
                    .expect("value")
            );
        }
        assert_eq!(document.undo_len(), MAX_SCHEMATIC_HISTORY);
    }

    #[test]
    fn invalid_component_edits_are_atomic_and_components_are_deletable() {
        let mut data = SchematicDocument::demo().data().clone();
        data.components[0]
            .properties
            .push(ComponentProperty { name: "Value".to_string(), value: "duplicate".to_string() });
        data.components[0].properties.retain(|property| property.name != "Footprint");
        let id = data.components[0].id;
        let mut document = SchematicDocument::from_data(data);
        assert!(document.select_component(id));
        assert_eq!(
            document.set_selected_component_fields(Some("22k"), Some("Missing:Footprint")),
            Err(SchematicEditError::MissingComponentField)
        );
        assert!(
            document.data().components[0]
                .properties
                .iter()
                .any(|property| { property.name == "Value" && property.value == "10k" })
        );
        assert!(!document.can_undo());
        assert!(!document.dirty());
        assert_eq!(document.selection(), Some(SchematicSelection::Component(id)));
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Component(id)));
        assert!(document.data().components.is_empty());
        assert_eq!(document.selection(), None);
        assert!(document.undo());
        assert_eq!(document.data().components.len(), 1);
        assert_eq!(document.data().components[0].id, id);
        assert!(document.redo());
        assert!(document.data().components.is_empty());
    }

    #[test]
    fn component_move_rotate_mirror_and_delete_round_trip() {
        let mut document = SchematicDocument::from_data(fixture());
        let id = document.data().components[0].id;
        let original = document.data().components[0].clone();
        assert!(document.select_component(id));

        let delta = Point::new(WIRE_GRID, -WIRE_GRID);
        assert!(document.move_selected(delta).expect("move"));
        let moved = &document.data().components[0];
        assert_eq!(
            moved.placement.position,
            Point::new(
                original.placement.position.x + delta.x,
                original.placement.position.y + delta.y
            )
        );
        for (after, before) in moved.property_placements.iter().zip(&original.property_placements) {
            assert_eq!(
                after.position,
                Point::new(before.position.x + delta.x, before.position.y + delta.y),
                "property placements follow a component move"
            );
        }
        assert!(!document.move_selected(Point::new(0.0, 0.0)).expect("no-op"));
        assert_eq!(
            document.move_selected(Point::new(f64::NAN, 0.0)),
            Err(SchematicEditError::InvalidPoint)
        );

        assert!(document.rotate_selected_component_ccw().expect("rotate ccw"));
        assert_eq!(document.data().components[0].placement.rotation, 90.0);
        assert!(document.rotate_selected_component_cw().expect("rotate cw"));
        assert_eq!(document.data().components[0].placement.rotation, 0.0);
        assert!(document.mirror_selected_component(ComponentMirror::Y).expect("mirror"));
        assert_eq!(document.data().components[0].property_placements[0].position.x, {
            let origin = document.data().components[0].placement.position.x;
            origin - (original.property_placements[0].position.x + delta.x - origin)
        });

        let path = temp_path("transformed.kicad_sch");
        document.save_path(&path).expect("save transformed");
        let source = std::fs::read_to_string(&path).expect("read transformed");
        assert!(source.contains("(mirror "), "mirror field is exported");
        let expected_placement = document.data().components[0].placement;
        let expected_properties = document.data().components[0].property_placements.clone();
        let reloaded = crate::document::load_schematic(&path).expect("reload transformed").data;
        let reloaded_component = &reloaded.components[0];
        assert_eq!(reloaded_component.placement.rotation, expected_placement.rotation);
        assert_eq!(reloaded_component.placement.mirror, expected_placement.mirror);
        assert!(
            (reloaded_component.placement.position.x - expected_placement.position.x).abs() < 1e-6
                && (reloaded_component.placement.position.y - expected_placement.position.y).abs()
                    < 1e-6
        );
        assert_eq!(reloaded_component.property_placements.len(), expected_properties.len());
        for (after, before) in
            reloaded_component.property_placements.iter().zip(&expected_properties)
        {
            assert_eq!(after.name, before.name);
            assert_eq!(after.rotation, before.rotation);
            assert_eq!(after.font_size, before.font_size);
            assert_eq!(after.justify_left, before.justify_left);
            assert!(
                (after.position.x - before.position.x).abs() < 1e-6
                    && (after.position.y - before.position.y).abs() < 1e-6,
                "property position survives save/reopen: {after:?} vs {before:?}"
            );
        }

        assert!(document.select_component(id));
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Component(id)));
        assert!(document.data().components.is_empty());
        let deleted_path = temp_path("deleted.kicad_sch");
        document.save_path(&deleted_path).expect("save deleted");
        let deleted = std::fs::read_to_string(&deleted_path).expect("read deleted");
        assert!(deleted.contains("(lib_symbols"));
        assert!(deleted.contains("(sheet_instances"));
        assert!(!deleted.contains("(lib_id "), "deleted symbol is not written");
        assert!(!deleted.contains("(reference \"R1\")"), "instance record goes with the symbol");
        assert!(document.undo());
        assert_eq!(document.data().components.len(), 1);
        assert!(document.redo());
        assert!(document.data().components.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().expect("temp root"));
        let _ = std::fs::remove_dir_all(deleted_path.parent().expect("temp root"));
    }

    #[test]
    fn reference_editing_updates_property_instances_and_round_trips() {
        let mut document = SchematicDocument::from_data(fixture());
        let id = document.data().components[0].id;
        assert!(document.select_component(id));
        assert!(
            !document.set_selected_component_properties(Some("R1"), None, None).expect("no-op")
        );
        assert_eq!(
            document.set_selected_component_properties(Some("   "), None, None),
            Err(SchematicEditError::InvalidReference)
        );
        assert_eq!(
            document.set_selected_component_properties(Some("R 2"), None, None),
            Err(SchematicEditError::InvalidReference)
        );
        assert_eq!(
            document.set_selected_component_properties(
                Some(&"x".repeat(REFERENCE_MAX_LEN + 1)),
                None,
                None
            ),
            Err(SchematicEditError::InvalidReference)
        );
        assert!(
            document.set_selected_component_properties(Some(" R7 "), None, None).expect("rename")
        );
        let component = &document.data().components[0];
        assert_eq!(component.reference_designator, "R7");
        assert!(
            component
                .properties
                .iter()
                .any(|property| property.name == "Reference" && property.value == "R7")
        );

        let path = temp_path("renamed.kicad_sch");
        document.save_path(&path).expect("save renamed");
        let source = std::fs::read_to_string(&path).expect("read renamed");
        assert!(source.contains("(property \"Reference\" \"R7\""));
        assert!(source.contains("(reference \"R7\")"), "instance reference is updated");
        assert!(!source.contains("(reference \"R1\")"));
        let reloaded = crate::document::load_schematic(&path).expect("reload renamed").data;
        assert_eq!(reloaded.components[0].reference_designator, "R7");
        assert!(document.undo());
        assert_eq!(document.data().components[0].reference_designator, "R1");
        let _ = std::fs::remove_dir_all(path.parent().expect("temp root"));
    }

    #[test]
    fn move_selected_translates_root_sheet_objects() {
        let mut document = SchematicDocument::empty();
        let junction = document.place_junction(Point::new(10.16, 10.16)).expect("junction");
        document.set_tool(SchematicTool::Select);
        assert_eq!(
            document.select_at(Point::new(10.16, 10.16), 0.1),
            Some(SchematicSelection::Junction(junction))
        );
        assert!(document.move_selected(Point::new(1.27, 2.54)).expect("move junction"));
        assert_eq!(
            document.root_sheet().expect("root").junctions[0].position,
            Point::new(11.43, 12.7)
        );
        assert!(document.dirty());

        let label =
            document.place_label(Point::new(20.32, 20.32), LabelType::Local, "NET").expect("label");
        document.set_tool(SchematicTool::Select);
        assert_eq!(
            document.select_at(Point::new(20.32, 20.32), 0.1),
            Some(SchematicSelection::Label(label))
        );
        assert!(document.move_selected(Point::new(-1.27, 0.0)).expect("move label"));
        let moved = &document.root_sheet().expect("root").labels[0];
        assert!((moved.position.x - 19.05).abs() < 1e-9);
        assert!((moved.position.y - 20.32).abs() < 1e-9);
    }

    #[test]
    fn drag_selected_keeps_connected_wire_ends_and_labels_attached() {
        let mut data = fixture();
        let component_id = data.components[0].id;
        let pin = Point::new(50.0, 46.19);
        let far = Point::new(60.0, 46.19);
        let wire_id = Uuid::from_u128(0xABC1);
        data.sheets[0].wires.push(Wire {
            id: wire_id,
            points: vec![pin, far],
            preserved: Vec::new(),
        });
        let label_id = Uuid::from_u128(0xABC2);
        data.sheets[0].labels.push(Label {
            id: label_id,
            name: "PIN".to_string(),
            label_type: LabelType::Local,
            position: LabelPosition { x: pin.x, y: pin.y, rotation: 0.0 },
            preserved: Vec::new(),
        });
        let mut document = SchematicDocument::from_data(data);
        assert!(document.select_component(component_id));
        let delta = Point::new(1.27, -1.27);
        assert!(document.drag_selected(delta).expect("drag component"));
        let root = document.root_sheet().expect("root");
        let wire = root.wires.iter().find(|wire| wire.id == wire_id).expect("wire");
        assert!(wire.points[0].distance_to(&Point::new(51.27, 44.92)) < 1e-6);
        assert!(wire.points[1].distance_to(&far) < 1e-6);
        let label = root.labels.iter().find(|label| label.id == label_id).expect("label");
        assert!((label.position.x - 51.27).abs() < 1e-6);
        assert!((label.position.y - 44.92).abs() < 1e-6);
        assert_eq!(document.undo_len(), 1);
        assert!(document.undo());
        let restored = document.root_sheet().expect("root");
        let wire = restored.wires.iter().find(|wire| wire.id == wire_id).expect("wire");
        assert!(wire.points[0].distance_to(&pin) < 1e-6);

        assert!(document.select_component(component_id));
        assert!(document.move_selected(delta).expect("move without connections"));
        let root = document.root_sheet().expect("root");
        let wire = root.wires.iter().find(|wire| wire.id == wire_id).expect("wire");
        assert!(wire.points[0].distance_to(&pin) < 1e-6);
    }

    #[test]
    fn drag_preview_moves_attached_wires_without_changing_document() {
        let mut data = fixture();
        let component_id = data.components[0].id;
        let pin = Point::new(50.0, 46.19);
        let far = Point::new(60.0, 46.19);
        let wire_id = Uuid::from_u128(0xABC3);
        data.sheets[0].wires.push(Wire {
            id: wire_id,
            points: vec![pin, far],
            preserved: Vec::new(),
        });
        let mut document = SchematicDocument::from_data(data);
        assert!(document.select_component(component_id));
        let undo_before = document.undo_len();
        assert!(document.drag_preview(Point::new(0.0, 0.0)).is_none());
        let preview = document.drag_preview(Point::new(1.27, -1.27)).expect("preview");
        let wire = preview
            .root_sheet()
            .expect("root")
            .wires
            .iter()
            .find(|wire| wire.id == wire_id)
            .expect("wire");
        assert!(wire.points[0].distance_to(&Point::new(51.27, 44.92)) < 1e-6);
        assert!(wire.points[1].distance_to(&far) < 1e-6);
        let component = preview
            .data()
            .components
            .iter()
            .find(|component| component.id == component_id)
            .expect("component");
        assert_eq!(component.placement.position, Point::new(51.27, 48.73));
        assert_eq!(preview.selections(), document.selections());
        let original = document.root_sheet().expect("root");
        let wire = original.wires.iter().find(|wire| wire.id == wire_id).expect("wire");
        assert!(wire.points[0].distance_to(&pin) < 1e-6);
        assert_eq!(document.undo_len(), undo_before);
        assert_eq!(document.data().components[0].placement.position, Point::new(50.0, 50.0));
    }

    #[test]
    fn drag_selected_wire_moves_shared_endpoints_and_updates_wires() {
        let mut document = SchematicDocument::empty();
        let first = document.wire_click(Point::new(10.16, 10.16), true).expect("start");
        assert_eq!(first, WireClick::Started);
        document.wire_click(Point::new(20.32, 10.16), true).expect("end");
        document.finish_wire().expect("finish first");
        document.wire_click(Point::new(20.32, 10.16), true).expect("branch start");
        document.wire_click(Point::new(20.32, 20.32), true).expect("branch end");
        document.finish_wire().expect("finish second");
        let first_wire = document.root_sheet().expect("root").wires[0].id;
        assert_eq!(
            document.select_at(Point::new(15.24, 10.16), 0.01),
            Some(SchematicSelection::Wire(first_wire))
        );
        assert!(document.drag_selected(Point::new(0.0, 5.08)).expect("drag wire"));
        let root = document.root_sheet().expect("root");
        assert!(root.wires[0].points[0].distance_to(&Point::new(10.16, 15.24)) < 1e-6);
        assert!(root.wires[0].points[1].distance_to(&Point::new(20.32, 15.24)) < 1e-6);
        assert!(root.wires[1].points[0].distance_to(&Point::new(20.32, 15.24)) < 1e-6);
        assert!(root.wires[1].points[1].distance_to(&Point::new(20.32, 20.32)) < 1e-6);
        assert_eq!(document.undo_len(), 3);
    }

    #[test]
    fn junctions_are_normalized_after_wire_edits_and_no_connect_changes() {
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(10.16, 10.16), true).expect("wire start");
        document.wire_click(Point::new(20.32, 10.16), true).expect("wire end");
        document.finish_wire().expect("finish first");
        document.wire_click(Point::new(15.24, 10.16), true).expect("branch start");
        document.wire_click(Point::new(15.24, 20.32), true).expect("branch end");
        document.finish_wire().expect("finish branch");
        assert_eq!(document.root_sheet().expect("root").junctions.len(), 1);
        let auto_id = document.root_sheet().expect("root").junctions[0].id;
        let branch_id = document.root_sheet().expect("root").wires[1].id;
        assert_eq!(
            document.select_at(Point::new(15.24, 15.24), 0.01),
            Some(SchematicSelection::Wire(branch_id))
        );
        assert!(document.delete_selected().is_ok());
        assert!(document.root_sheet().expect("root").junctions.is_empty());
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").junctions.len(), 1);
        assert_eq!(document.root_sheet().expect("root").junctions[0].id, auto_id);

        document.place_no_connect(Point::new(15.24, 10.16)).expect("no connect");
        assert!(document.root_sheet().expect("root").junctions.is_empty());
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").junctions.len(), 1);

        document.set_selection_filter(SelectionFilter { wires: false, ..SelectionFilter::all() });
        assert_eq!(
            document.select_at(Point::new(15.24, 10.16), 0.01),
            Some(SchematicSelection::Junction(auto_id))
        );
        assert!(document.delete_selected().is_ok());
        assert!(document.root_sheet().expect("root").junctions.is_empty());
    }

    #[test]
    fn wire_endpoints_edit_atomically_and_update_auto_junctions() {
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(10.16, 10.16), true).expect("start");
        document.wire_click(Point::new(20.32, 10.16), true).expect("end");
        document.finish_wire().expect("finish");
        let wire_id = document.root_sheet().expect("root").wires[0].id;
        assert_eq!(
            document.select_at(Point::new(15.24, 10.16), 0.01),
            Some(SchematicSelection::Wire(wire_id))
        );
        let start = Point::new(10.16, 15.24);
        let end = Point::new(25.4, 15.24);
        assert!(document.set_selected_wire_endpoints(start, end).expect("edit endpoints"));
        let wire = &document.root_sheet().expect("root").wires[0];
        assert_eq!(wire.points, vec![start, end]);
        assert_eq!(document.undo_len(), 2);
        assert!(!document.set_selected_wire_endpoints(start, end).expect("no-op endpoints"));
        assert_eq!(
            document.set_selected_wire_endpoints(end, end),
            Err(SchematicEditError::SamePoint)
        );
        assert_eq!(
            document.set_selected_wire_endpoints(Point::new(f64::NAN, 0.0), end),
            Err(SchematicEditError::InvalidPoint)
        );
        assert!(document.undo());
        let wire = &document.root_sheet().expect("root").wires[0];
        assert_eq!(wire.points, vec![Point::new(10.16, 10.16), Point::new(20.32, 10.16)]);
        document.clear_selection();
        assert_eq!(
            document.set_selected_wire_endpoints(start, end),
            Err(SchematicEditError::NoSelection)
        );
    }

    #[test]
    fn selected_wire_vertex_drag_moves_attached_wires_markers_and_junctions() {
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(10.16, 10.16), true).expect("first start");
        document.wire_click(Point::new(20.32, 10.16), true).expect("first end");
        document.finish_wire().expect("finish first");
        document.wire_click(Point::new(20.32, 10.16), true).expect("branch start");
        document.wire_click(Point::new(20.32, 20.32), true).expect("branch end");
        document.finish_wire().expect("finish branch");
        document.wire_click(Point::new(20.32, 10.16), true).expect("third start");
        document.wire_click(Point::new(30.48, 10.16), true).expect("third end");
        document.finish_wire().expect("finish third");
        let label_id =
            document.place_label(Point::new(20.32, 10.16), LabelType::Local, "OUT").expect("label");
        let wire_id = document.root_sheet().expect("root").wires[0].id;
        let junction = document.root_sheet().expect("root").junctions[0].clone();
        assert_eq!(junction.position, Point::new(20.32, 10.16));
        assert_eq!(
            document.select_at(Point::new(15.24, 10.16), 0.01),
            Some(SchematicSelection::Wire(wire_id))
        );
        let old = Point::new(20.32, 10.16);
        let target = Point::new(22.86, 12.7);
        assert!(document.move_selected_wire_vertex(old, target).expect("move vertex"));
        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires[0].points[0], Point::new(10.16, 10.16));
        assert_eq!(root.wires[0].points[1], target);
        for wire in &root.wires[1..] {
            assert_eq!(wire.points[0], target);
        }
        let label = root.labels.iter().find(|label| label.id == label_id).expect("label");
        assert!((label.position.x - target.x).abs() < 1e-6);
        assert!((label.position.y - target.y).abs() < 1e-6);
        assert_eq!(root.junctions.len(), 1);
        assert_eq!(root.junctions[0].position, target);
        assert_ne!(root.junctions[0].id, junction.id);
        assert_eq!(document.undo_len(), 5);

        let undo_len = document.undo_len();
        assert_eq!(
            document.move_selected_wire_vertex(target, Point::new(10.16, 10.16)),
            Err(SchematicEditError::SamePoint)
        );
        assert_eq!(
            document.move_selected_wire_vertex(Point::new(0.0, 0.0), target),
            Err(SchematicEditError::MissingWire)
        );
        assert_eq!(
            document.move_selected_wire_vertex(Point::new(f64::NAN, 0.0), target),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(document.undo_len(), undo_len);
        assert!(document.undo());
        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires[0].points[1], old);
        let label = root.labels.iter().find(|label| label.id == label_id).expect("label");
        assert!((label.position.x - old.x).abs() < 1e-6);
        assert!((label.position.y - old.y).abs() < 1e-6);
        assert_eq!(root.junctions.len(), 1);
        assert_eq!(root.junctions[0].id, junction.id);
        document.clear_selection();
        assert_eq!(
            document.move_selected_wire_vertex(old, target),
            Err(SchematicEditError::NoSelection)
        );
    }

    #[test]
    fn selected_wire_segment_drag_moves_segment_attachments_and_junctions() {
        let document = SchematicDocument::empty();
        let root_id = document.root_sheet().expect("root").id;
        let a = Point::new(10.16, 10.16);
        let b = Point::new(20.32, 10.16);
        let c = Point::new(30.48, 10.16);
        let d = Point::new(20.32, 20.32);
        let e = Point::new(40.64, 10.16);
        let main_id = Uuid::from_u128(0xAC00);
        let branch_b_id = Uuid::from_u128(0xAC01);
        let branch_c_id = Uuid::from_u128(0xAC02);
        let auto_id = auto_junction_id(root_id, b);
        let manual_id = Uuid::from_u128(0xAC10);
        let label_id = Uuid::from_u128(0xAC20);
        let directive_id = Uuid::from_u128(0xAC21);
        let entry_id = Uuid::from_u128(0xAC22);
        let mut data = document.data().clone();
        let sheet = &mut data.sheets[0];
        sheet.wires.push(Wire { id: main_id, points: vec![a, b, c], preserved: Vec::new() });
        sheet.wires.push(Wire { id: branch_b_id, points: vec![b, d], preserved: Vec::new() });
        sheet.wires.push(Wire { id: branch_c_id, points: vec![c, e], preserved: Vec::new() });
        sheet.junctions.push(Junction { id: auto_id, position: b, preserved: Vec::new() });
        sheet.junctions.push(Junction { id: manual_id, position: c, preserved: Vec::new() });
        sheet.labels.push(Label {
            id: label_id,
            name: "NET".to_string(),
            label_type: LabelType::Local,
            position: LabelPosition { x: b.x, y: b.y, rotation: 0.0 },
            preserved: Vec::new(),
        });
        sheet.directive_labels.push(DirectiveLabel {
            id: directive_id,
            position: c,
            ..DirectiveLabel::default()
        });
        sheet.bus_entries.push(BusEntry {
            id: entry_id,
            position: b,
            size: Point::new(2.54, 2.54),
            preserved: Vec::new(),
        });
        let mut document = SchematicDocument::from_data(data);
        assert_eq!(
            document.select_at(Point::new(25.4, 10.16), 0.01),
            Some(SchematicSelection::Wire(main_id))
        );
        let undo_len = document.undo_len();
        assert_eq!(
            document.move_selected_wire_segment(2, Point::new(1.27, 0.0)),
            Err(SchematicEditError::MissingWire)
        );
        assert_eq!(
            document.move_selected_wire_segment(0, Point::new(f64::NAN, 0.0)),
            Err(SchematicEditError::InvalidPoint)
        );
        assert!(!document.move_selected_wire_segment(1, Point::new(0.0, 0.0)).expect("zero delta"));
        assert_eq!(
            document.move_selected_wire_segment(1, Point::new(-10.16, 0.0)),
            Err(SchematicEditError::SamePoint)
        );
        assert_eq!(document.undo_len(), undo_len);

        let delta = Point::new(0.0, 5.08);
        let new_b = Point::new(b.x, b.y + delta.y);
        let new_c = Point::new(c.x, c.y + delta.y);
        assert!(document.move_selected_wire_segment(1, delta).expect("drag segment"));
        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires[0].points, vec![a, new_b, new_c]);
        assert_eq!(root.wires[1].points, vec![new_b, d]);
        assert_eq!(root.wires[2].points, vec![new_c, e]);
        let label = root.labels.iter().find(|label| label.id == label_id).expect("label");
        assert!((label.position.x - new_b.x).abs() < 1e-6);
        assert!((label.position.y - new_b.y).abs() < 1e-6);
        let directive = root
            .directive_labels
            .iter()
            .find(|label| label.id == directive_id)
            .expect("directive label");
        assert!((directive.position.x - new_c.x).abs() < 1e-6);
        assert!((directive.position.y - new_c.y).abs() < 1e-6);
        let entry = root.bus_entries.iter().find(|entry| entry.id == entry_id).expect("bus entry");
        assert!((entry.position.x - new_b.x).abs() < 1e-6);
        assert!((entry.position.y - new_b.y).abs() < 1e-6);
        assert_eq!(root.junctions.len(), 2);
        let manual = root
            .junctions
            .iter()
            .find(|junction| junction.id == manual_id)
            .expect("manual junction");
        assert!((manual.position.x - new_c.x).abs() < 1e-6);
        assert!((manual.position.y - new_c.y).abs() < 1e-6);
        let auto =
            root.junctions.iter().find(|junction| junction.id != manual_id).expect("auto junction");
        assert_ne!(auto.id, auto_id);
        assert!((auto.position.x - new_b.x).abs() < 1e-6);
        assert!((auto.position.y - new_b.y).abs() < 1e-6);
        assert_eq!(document.undo_len(), undo_len + 1);

        assert!(document.undo());
        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires[0].points, vec![a, b, c]);
        assert_eq!(root.wires[1].points, vec![b, d]);
        assert_eq!(root.wires[2].points, vec![c, e]);
        assert_eq!(root.junctions.len(), 2);
        assert!(root.junctions.iter().any(|junction| junction.id == auto_id));
        assert!(root.junctions.iter().any(|junction| junction.id == manual_id));
        document.clear_selection();
        assert_eq!(
            document.move_selected_wire_segment(0, delta),
            Err(SchematicEditError::NoSelection)
        );
    }

    #[test]
    fn split_selected_wire_creates_two_pieces_and_preserves_style_and_junctions() {
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(10.16, 10.16), true).expect("main start");
        document.wire_click(Point::new(20.32, 10.16), true).expect("main end");
        document.finish_wire().expect("finish main");
        document.wire_click(Point::new(15.24, 10.16), true).expect("branch start");
        document.wire_click(Point::new(15.24, 20.32), true).expect("branch end");
        document.finish_wire().expect("finish branch");
        let mut data = document.data().clone();
        data.sheets[0].wires[0].preserved.push(PreservedNode {
            head: "stroke".to_string(),
            source: "(stroke (width 0.5))".to_string(),
        });
        let mut document = SchematicDocument::from_data(data);
        let wire_id = document.root_sheet().expect("root").wires[0].id;
        assert_eq!(
            document.select_at(Point::new(12.7, 10.16), 0.01),
            Some(SchematicSelection::Wire(wire_id))
        );
        let undo_len = document.undo_len();
        assert!(!document.split_selected_wire(Point::new(40.64, 30.48), 0.5).expect("far point"));
        assert!(!document.split_selected_wire(Point::new(10.16, 10.16), 0.5).expect("endpoint"));
        assert_eq!(document.undo_len(), undo_len);

        let split_point = Point::new(14.0, 10.16);
        assert!(document.split_selected_wire(Point::new(14.0, 10.3), 0.5).expect("split wire"));
        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires.len(), 4);
        assert_eq!(root.wires[0].points, vec![Point::new(10.16, 10.16), split_point]);
        assert_eq!(root.wires[1].points, vec![split_point, Point::new(15.24, 10.16)]);
        assert_eq!(root.wires[0].id, wire_id);
        let second_id = root.wires[1].id;
        assert_eq!(root.wires[0].preserved[0].source, "(stroke (width 0.5))");
        assert_eq!(root.wires[1].preserved[0].source, "(stroke (width 0.5))");
        assert_eq!(root.junctions.len(), 1);
        assert_eq!(root.junctions[0].position, Point::new(15.24, 10.16));
        assert_eq!(document.undo_len(), undo_len + 1);

        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 3);
        assert!(document.split_selected_wire(Point::new(14.0, 10.3), 0.5).expect("repeat split"));
        assert_eq!(document.root_sheet().expect("root").wires[1].id, second_id);
        document.clear_selection();
        assert_eq!(
            document.split_selected_wire(split_point, 0.5),
            Err(SchematicEditError::NoSelection)
        );
    }

    #[test]
    fn dogleg_selected_wire_inserts_a_45_degree_bend() {
        let mut document = SchematicDocument::empty();
        let start = Point::new(10.16, 10.16);
        let end = Point::new(20.32, 15.24);
        document.wire_click(start, true).expect("start");
        document.wire_click(end, true).expect("end");
        document.finish_wire().expect("finish");
        let wire_id = document.root_sheet().expect("root").wires[0].id;
        assert_eq!(
            document.select_at(Point::new(15.24, 12.7), 0.01),
            Some(SchematicSelection::Wire(wire_id))
        );
        let undo_len = document.undo_len();
        assert!(!document.dogleg_selected_wire(Point::new(45.72, 35.56), 0.5).expect("far point"));
        assert_eq!(
            document.dogleg_selected_wire(Point::new(f64::INFINITY, 0.0), 0.5),
            Err(SchematicEditError::InvalidPoint)
        );
        assert!(document.dogleg_selected_wire(Point::new(15.24, 12.7), 0.5).expect("dogleg"));
        let points = &document.root_sheet().expect("root").wires[0].points;
        assert_eq!(points.len(), 3);
        assert_eq!(points[0], start);
        assert_eq!(points[2], end);
        let first_dx = (points[1].x - points[0].x).abs();
        let first_dy = (points[1].y - points[0].y).abs();
        assert!((first_dx - first_dy).abs() < 1e-9, "first leg is 45 degrees");
        assert!((points[2].y - points[1].y).abs() < 1e-9, "second leg is horizontal");
        assert_eq!(document.undo_len(), undo_len + 1);
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires[0].points, vec![start, end]);

        let mut horizontal = SchematicDocument::empty();
        horizontal.wire_click(Point::new(10.16, 10.16), true).expect("horizontal start");
        horizontal.wire_click(Point::new(20.32, 10.16), true).expect("horizontal end");
        horizontal.finish_wire().expect("finish horizontal");
        horizontal.select_at(Point::new(15.24, 10.16), 0.01);
        assert!(
            !horizontal
                .dogleg_selected_wire(Point::new(15.24, 10.16), 0.5)
                .expect("orthogonal no-op")
        );
    }

    #[test]
    fn multi_bend_dogleg_inserts_two_symmetric_45_degree_bends() {
        let mut document = SchematicDocument::empty();
        let start = Point::new(10.16, 10.16);
        let end = Point::new(20.32, 15.24);
        document.wire_click(start, true).expect("start");
        document.wire_click(end, true).expect("end");
        document.finish_wire().expect("finish");
        let wire_id = document.root_sheet().expect("root").wires[0].id;
        assert_eq!(
            document.select_at(Point::new(15.24, 12.7), 0.01),
            Some(SchematicSelection::Wire(wire_id))
        );
        let undo_len = document.undo_len();
        assert!(!document.dogleg_selected_wire_multi(Point::new(45.72, 35.56), 0.5).expect("far"));
        assert!(document.dogleg_selected_wire_multi(Point::new(15.24, 12.7), 0.5).expect("route"));
        let points = &document.root_sheet().expect("root").wires[0].points;
        assert_eq!(points.len(), 4);
        assert_eq!(points[0], start);
        assert_eq!(points[3], end);
        assert_eq!(points[1], Point::new(12.7, 12.7));
        assert_eq!(points[2], Point::new(17.78, 12.7));
        assert_eq!(document.undo_len(), undo_len + 1);
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires[0].points, vec![start, end]);

        let mut horizontal = SchematicDocument::empty();
        horizontal.wire_click(Point::new(10.16, 10.16), true).expect("h start");
        horizontal.wire_click(Point::new(20.32, 10.16), true).expect("h end");
        horizontal.finish_wire().expect("h finish");
        horizontal.select_at(Point::new(15.24, 10.16), 0.01);
        assert!(
            !horizontal
                .dogleg_selected_wire_multi(Point::new(15.24, 10.16), 0.5)
                .expect("orthogonal no-op")
        );
    }

    #[test]
    fn moving_a_t_vertex_reshapes_the_through_wire_interior() {
        let mut document = SchematicDocument::empty();
        document.wire_click(Point::new(0.0, 0.0), false).expect("through start");
        document.wire_click(Point::new(20.0, 0.0), false).expect("through end");
        document.finish_wire().expect("through finish");
        document.wire_click(Point::new(10.0, 0.0), false).expect("stem start");
        document.wire_click(Point::new(10.0, 10.0), false).expect("stem end");
        document.finish_wire().expect("stem finish");
        assert_eq!(
            document.select_at(Point::new(10.0, 5.0), 0.01),
            Some(SchematicSelection::Wire(document.root_sheet().expect("root").wires[1].id))
        );
        let target = Point::new(12.0, 2.0);
        assert!(document.move_selected_wire_vertex(Point::new(10.0, 0.0), target).expect("move"));
        let sheet = document.root_sheet().expect("root");
        let wires_at = sheet
            .wires
            .iter()
            .filter(|wire| {
                wire.points.first().is_some_and(|point| point.distance_to(&target) <= 1e-6)
                    || wire.points.last().is_some_and(|point| point.distance_to(&target) <= 1e-6)
            })
            .count();
        assert_eq!(wires_at, 3, "three wire ends meet at the moved T point");
        assert_eq!(sheet.wires.len(), 3, "the through wire breaks at the T point");
        assert!(
            sheet.junctions.iter().any(|junction| junction.position.distance_to(&target) <= 1e-6),
            "a junction marks the reshaped T point"
        );
        assert!(
            !sheet
                .junctions
                .iter()
                .any(|junction| { junction.position.distance_to(&Point::new(10.0, 0.0)) <= 1e-6 }),
            "the stale junction is removed"
        );
    }

    #[test]
    fn wire_preview_uses_the_committed_grid_point() {
        let mut document = SchematicDocument::empty();
        document.begin_wire(Point::new(10.1, 9.9)).expect("start");
        let preview = document.snap_wire_point(Point::new(20.1, 9.9)).expect("preview");
        document.add_wire(Point::new(20.1, 9.9)).expect("add");
        assert_eq!(document.root_sheet().expect("root").wires[0].points[1], preview);
        document.set_tool(SchematicTool::Select);
        assert_eq!(document.tool(), SchematicTool::Select);
        assert_eq!(document.pending_start(), None);
        assert_eq!(
            document.snap_wire_point(Point::new(f64::INFINITY, 0.0)),
            Err(SchematicEditError::InvalidPoint)
        );
    }

    #[test]
    fn imported_root_edits_undo_delete_and_preserve_unmodelled_nodes() {
        let mut document = SchematicDocument::from_data(fixture());
        let original = document.data().clone();
        let original_wire = original.sheets[0].wires[0].clone();
        let middle = Point::new(
            (original_wire.points[0].x + original_wire.points[1].x) / 2.0,
            (original_wire.points[0].y + original_wire.points[1].y) / 2.0,
        );
        document.begin_wire(Point::new(10.0, 10.0)).expect("start");
        document.add_wire(Point::new(20.0, 10.0)).expect("add");
        assert_eq!(document.root_sheet().expect("root").wires.len(), 3);
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 2);
        assert_eq!(
            document.select_at(middle, 0.01),
            Some(SchematicSelection::Wire(original_wire.id))
        );
        assert!(document.delete_selected().is_ok());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 1);
        assert_eq!(document.data().symbols.len(), original.symbols.len());

        let id = document.data().components[0].id;
        assert!(document.select_component(id));
        assert!(
            document
                .set_selected_component_fields(Some("22k"), Some("Library:NewFootprint"))
                .expect("fields")
        );
        let path = temp_path("edited.kicad_sch");
        document.save_path(&path).expect("save preserves source constructs");
        let source = std::fs::read_to_string(&path).expect("source");
        assert!(source.contains("(lib_symbols"));
        assert!(source.contains("(text \"KaiCad compatibility fixture\""));
        assert!(source.contains("(sheet_instances"));
        assert!(!source.contains("10k"));
        let reopened = SchematicDocument::from_data(
            crate::document::load_schematic(&path).expect("edited fixture reloads").data,
        );
        assert_eq!(reopened.root_sheet().expect("root").wires.len(), 1);
        let component = &reopened.data().components[0];
        assert_eq!(
            component.properties.iter().filter(|p| p.name == "Value" && p.value == "22k").count(),
            1
        );
        assert!(
            component
                .properties
                .iter()
                .any(|p| p.name == "Footprint" && p.value == "Library:NewFootprint")
        );
        assert_eq!(reopened.data().sheets.len(), original.sheets.len());
        for sheet in &original.sheets {
            assert!(reopened.data().sheets.iter().any(|candidate| {
                candidate.id == sheet.id && candidate.children == sheet.children
            }));
        }
        let _ = std::fs::remove_dir_all(path.parent().expect("temp root"));
    }

    #[test]
    fn transform_round_trips_coordinates_at_zoom() {
        let data = fixture();
        let transform = SchematicTransform::for_view(
            &data,
            800.0,
            500.0,
            BoardView { center: Some([40.0, 50.0]), zoom: 2.0, ..BoardView::default() },
        )
        .expect("transform");
        for (x, y) in [(40.0, 50.0), (20.0, 20.0), (60.0, 50.0)] {
            let [screen_x, screen_y] = transform.schematic_to_screen(x, y);
            let [round_x, round_y] = transform.screen_to_schematic(screen_x, screen_y);
            assert!((round_x - x).abs() < 1e-9);
            assert!((round_y - y).abs() < 1e-9);
        }
        assert_eq!(transform.schematic_to_screen(40.0, 50.0), [400.0, 250.0]);
    }

    #[test]
    fn pointer_zoom_keeps_the_schematic_anchor_fixed() {
        let mut document = SchematicDocument::from_data(fixture());
        let size = [800.0, 500.0];
        let pixel = [180.0, 120.0];
        let fitted = SchematicTransform::for_data(document.data(), size[0], size[1]).expect("fit");
        let [anchor_x, anchor_y] = fitted.screen_to_schematic(pixel[0], pixel[1]);
        assert!(document.zoom_at(2.0, pixel, size));

        let zoomed =
            SchematicTransform::for_view(document.data(), size[0], size[1], document.view())
                .expect("zoomed");
        let [x, y] = zoomed.screen_to_schematic(pixel[0], pixel[1]);
        assert!((x - anchor_x).abs() < 1e-9);
        assert!((y - anchor_y).abs() < 1e-9);
    }

    #[test]
    fn zoom_pan_and_reset_are_bounded() {
        let mut document = SchematicDocument::from_data(fixture());
        assert!(document.zoom_by(1e9));
        assert_eq!(document.view().zoom, MAX_SCHEMATIC_ZOOM);
        assert!(document.zoom_by(1e-9));
        assert_eq!(document.view().zoom, MIN_SCHEMATIC_ZOOM);
        assert!(!document.zoom_by(0.0));

        document.reset_view();
        assert_eq!(document.view(), BoardView::default());
        assert!(document.pan(4.0, -2.0));
        assert!(document.view().center.is_some());
        assert!(!document.pan(f64::NAN, 0.0));
    }

    #[test]
    fn junction_placement_snaps_is_deterministic_and_undoable() {
        let mut document = SchematicDocument::empty();
        let id = document.place_junction(Point::new(10.1, 9.9)).expect("junction");
        let root = document.root_sheet().expect("root");
        assert_eq!(root.junctions.len(), 1);
        assert_eq!(root.junctions[0].id, id);
        assert!((root.junctions[0].position.x - 10.16).abs() < 1e-9);
        assert!((root.junctions[0].position.y - 10.16).abs() < 1e-9);
        assert!(root.wires.is_empty());
        assert!(root.no_connects.is_empty());
        assert!(root.labels.is_empty());
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());
        assert_eq!(document.tool(), SchematicTool::Junction);
        assert_eq!(document.selection(), None);

        assert!(document.undo());
        assert!(document.can_redo());
        assert!(document.root_sheet().expect("root").junctions.is_empty());
        let replacement = document.place_junction(Point::new(10.1, 9.9)).expect("junction again");
        assert_eq!(replacement, id);
        assert!(!document.can_redo());
        assert_eq!(document.undo_len(), 1);
    }

    #[test]
    fn no_connect_placement_snaps_is_deterministic_and_undoable() {
        let mut document = SchematicDocument::empty();
        let id = document.place_no_connect(Point::new(20.1, 19.9)).expect("no-connect");
        let root = document.root_sheet().expect("root");
        assert_eq!(root.no_connects.len(), 1);
        assert_eq!(root.no_connects[0].id, id);
        assert!((root.no_connects[0].position.x - 20.32).abs() < 1e-9);
        assert!((root.no_connects[0].position.y - 20.32).abs() < 1e-9);
        assert!(root.wires.is_empty());
        assert!(root.junctions.is_empty());
        assert!(root.labels.is_empty());
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());
        assert_eq!(document.tool(), SchematicTool::NoConnect);
        assert_eq!(document.selection(), None);

        assert!(document.undo());
        assert!(document.can_redo());
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
        let replacement =
            document.place_no_connect(Point::new(20.1, 19.9)).expect("no-connect again");
        assert_eq!(replacement, id);
        assert!(!document.can_redo());
        assert_eq!(document.undo_len(), 1);
    }

    #[test]
    fn no_connect_tool_toggles_an_existing_marker_with_undo_and_redo() {
        let mut document = SchematicDocument::empty();
        let point = Point::new(20.1, 19.9);
        let id = match document.toggle_no_connect(point) {
            Ok(NoConnectClick::Placed(id)) => id,
            other => panic!("expected placement, got {other:?}"),
        };
        assert_eq!(document.root_sheet().expect("root").no_connects.len(), 1);
        assert_eq!(document.undo_len(), 1);

        assert_eq!(document.toggle_no_connect(point), Ok(NoConnectClick::Removed(id)));
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
        assert_eq!(document.undo_len(), 2);
        assert!(document.undo());
        let markers = &document.root_sheet().expect("root").no_connects;
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].id, id);
        assert!(document.redo());
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
    }

    #[test]
    fn label_placement_trims_snaps_and_is_deterministic() {
        let mut document = SchematicDocument::empty();
        let id = document
            .place_label(Point::new(20.1, 9.9), LabelType::Local, "  DATA  ")
            .expect("label");
        let root = document.root_sheet().expect("root");
        assert_eq!(root.labels.len(), 1);
        assert_eq!(root.labels[0].id, id);
        assert_eq!(root.labels[0].name, "DATA");
        assert!(matches!(root.labels[0].label_type, LabelType::Local));
        assert!((root.labels[0].position.x - 20.32).abs() < 1e-9);
        assert!((root.labels[0].position.y - 10.16).abs() < 1e-9);
        assert_eq!(root.labels[0].position.rotation, 0.0);
        assert!(root.wires.is_empty());
        assert!(root.junctions.is_empty());
        assert!(root.no_connects.is_empty());
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());
        assert_eq!(document.tool(), SchematicTool::LocalLabel);
        assert_eq!(document.selection(), None);

        assert!(document.undo());
        assert!(document.can_redo());
        assert!(document.root_sheet().expect("root").labels.is_empty());
        let replacement = document
            .place_label(Point::new(20.1, 9.9), LabelType::Local, "DATA")
            .expect("label again");
        assert_eq!(replacement, id);
        assert!(!document.can_redo());
        assert_eq!(document.undo_len(), 1);

        document.place_label(Point::new(30.0, 30.0), LabelType::Global, "GND").expect("global");
        let root = document.root_sheet().expect("root");
        assert_eq!(root.labels.len(), 2);
        assert!(matches!(root.labels[1].label_type, LabelType::Global));
        assert_eq!(document.tool(), SchematicTool::GlobalLabel);
    }

    #[test]
    fn invalid_placements_are_atomic_and_bound_label_names() {
        let mut document = SchematicDocument::empty();
        for name in ["", "   ", "\t\n"] {
            assert_eq!(
                document.place_label(Point::new(10.0, 10.0), LabelType::Local, name),
                Err(SchematicEditError::InvalidLabelName)
            );
        }
        let too_long = "x".repeat(LABEL_NAME_MAX_LEN + 1);
        assert_eq!(
            document.place_label(Point::new(10.0, 10.0), LabelType::Global, &too_long),
            Err(SchematicEditError::InvalidLabelName)
        );
        assert_eq!(
            document.place_label(Point::new(10.0, 10.0), LabelType::Power, "GND"),
            Err(SchematicEditError::UnsupportedLabelType)
        );
        assert_eq!(
            document.place_label(Point::new(f64::NAN, 0.0), LabelType::Local, "A"),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(
            document.place_junction(Point::new(f64::INFINITY, 0.0)),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(
            document.place_no_connect(Point::new(0.0, f64::NEG_INFINITY)),
            Err(SchematicEditError::InvalidPoint)
        );

        let root = document.root_sheet().expect("root");
        assert!(root.labels.is_empty());
        assert!(root.junctions.is_empty());
        assert!(root.no_connects.is_empty());
        assert!(root.wires.is_empty());
        assert!(!document.can_undo());
        assert!(!document.dirty());
        assert_eq!(document.tool(), SchematicTool::Select);
        assert_eq!(document.selection(), None);

        let maximum = "x".repeat(LABEL_NAME_MAX_LEN);
        document
            .place_label(Point::new(10.16, 10.16), LabelType::Local, &maximum)
            .expect("maximum length");
        assert_eq!(
            document.root_sheet().expect("root").labels[0].name.chars().count(),
            LABEL_NAME_MAX_LEN
        );
        document
            .place_label(Point::new(12.7, 12.7), LabelType::Hierarchical, "BUS")
            .expect("hierarchical label");
        let labels = &document.root_sheet().expect("root").labels;
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[1].label_type, LabelType::Hierarchical);
        assert_eq!(labels[1].name, "BUS");
        assert_eq!(document.tool(), SchematicTool::HierarchicalLabel);
    }

    #[test]
    fn junction_selection_deletion_undo_and_redo() {
        let mut document = SchematicDocument::empty();
        let id = document.place_junction(Point::new(10.16, 10.16)).expect("junction");
        assert_eq!(
            document.select_at(Point::new(10.3, 10.1), 0.5),
            Some(SchematicSelection::Junction(id))
        );

        assert!(document.undo());
        assert_eq!(document.selection(), None);
        assert!(document.redo());
        assert_eq!(document.selection(), None);

        assert_eq!(
            document.select_at(Point::new(10.3, 10.1), 0.5),
            Some(SchematicSelection::Junction(id))
        );
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Junction(id)));
        assert!(document.root_sheet().expect("root").junctions.is_empty());
        assert_eq!(document.selection(), None);
        assert_eq!(document.undo_len(), 2);

        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").junctions.len(), 1);
        assert!(document.redo());
        assert!(document.root_sheet().expect("root").junctions.is_empty());
    }

    #[test]
    fn no_connect_selection_deletion_undo_and_redo() {
        let mut document = SchematicDocument::empty();
        let id = document.place_no_connect(Point::new(15.24, 15.24)).expect("no-connect");
        assert_eq!(
            document.select_at(Point::new(15.4, 15.1), 0.5),
            Some(SchematicSelection::NoConnect(id))
        );
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::NoConnect(id)));
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
        assert_eq!(document.selection(), None);
        assert_eq!(document.undo_len(), 2);

        assert!(document.undo());
        assert_eq!(
            document.root_sheet().expect("root").no_connects[0].id,
            id,
            "undo restores the no-connect"
        );
        assert!(document.redo());
        assert!(document.root_sheet().expect("root").no_connects.is_empty());
    }

    #[test]
    fn label_selection_deletion_undo_and_redo() {
        let mut document = SchematicDocument::empty();
        let id =
            document.place_label(Point::new(25.4, 25.4), LabelType::Global, "SIG").expect("label");
        assert_eq!(
            document.select_at(Point::new(25.5, 25.3), 0.5),
            Some(SchematicSelection::Label(id))
        );
        assert_eq!(document.delete_selected(), Ok(SchematicSelection::Label(id)));
        assert!(document.root_sheet().expect("root").labels.is_empty());
        assert_eq!(document.selection(), None);
        assert_eq!(document.undo_len(), 2);

        assert!(document.undo());
        let root = document.root_sheet().expect("root");
        assert_eq!(root.labels.len(), 1);
        assert_eq!(root.labels[0].id, id);
        assert_eq!(root.labels[0].name, "SIG");
        assert!(document.redo());
        assert!(document.root_sheet().expect("root").labels.is_empty());
    }

    #[test]
    fn label_rotation_is_undoable_and_round_trips() {
        let path = temp_path("label-rotation.kicad_sch");
        let mut document = SchematicDocument::empty();
        let id =
            document.place_label(Point::new(25.4, 25.4), LabelType::Global, "SIG").expect("label");
        assert!(document.select_label(id));
        assert_eq!(
            document.set_selected_label_rotation(f64::NAN),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(document.set_selected_label_rotation(90.0), Ok(true));
        assert_eq!(document.root_sheet().expect("root").labels[0].position.rotation, 90.0);
        assert_eq!(document.set_selected_label_rotation(450.0), Ok(false));
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").labels[0].position.rotation, 0.0);
        assert!(document.redo());
        assert_eq!(document.root_sheet().expect("root").labels[0].position.rotation, 90.0);

        document.save_path(&path).expect("save rotated label");
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&path).expect("reopen rotated label");
        let label = &reopened.root_sheet().expect("root").labels[0];
        assert_eq!(label.name, "SIG");
        assert_eq!(label.position.rotation, 90.0);
        let _ = std::fs::remove_dir_all(path.parent().expect("temp root"));
    }

    #[test]
    fn point_selection_prefers_the_nearest_object_and_wires_win() {
        let mut document = SchematicDocument::empty();
        let junction = document.place_junction(Point::new(10.16, 10.16)).expect("junction");
        let no_connect = document.place_no_connect(Point::new(12.7, 10.16)).expect("no-connect");
        let label =
            document.place_label(Point::new(15.24, 10.16), LabelType::Local, "NET").expect("label");

        assert_eq!(
            document.select_at(Point::new(10.3, 10.16), 0.5),
            Some(SchematicSelection::Junction(junction))
        );
        assert_eq!(
            document.select_at(Point::new(12.8, 10.2), 0.5),
            Some(SchematicSelection::NoConnect(no_connect))
        );
        assert_eq!(
            document.select_at(Point::new(15.3, 10.1), 0.5),
            Some(SchematicSelection::Label(label))
        );
        assert_eq!(document.select_at(Point::new(30.48, 30.48), 0.5), None);

        document.begin_wire(Point::new(8.89, 10.16)).expect("start");
        document.add_wire(Point::new(16.51, 10.16)).expect("wire");
        let wire_id = document.root_sheet().expect("root").wires[0].id;
        assert_eq!(
            document.select_at(Point::new(10.16, 10.16), 0.5),
            Some(SchematicSelection::Wire(wire_id)),
            "wires outrank point objects"
        );
    }

    #[test]
    fn placements_preserve_existing_wires_and_components() {
        let mut document = SchematicDocument::demo();
        let original = document.data().clone();
        let original_component = original.components[0].clone();

        document.place_junction(Point::new(1.27, 1.27)).expect("junction");
        document.place_no_connect(Point::new(2.54, 2.54)).expect("no-connect");
        document
            .place_label(Point::new(3.81, 3.81), LabelType::Local, "LOCAL")
            .expect("local label");
        document
            .place_label(Point::new(5.08, 5.08), LabelType::Global, "GLOBAL")
            .expect("global label");

        assert_eq!(document.undo_len(), 4);
        assert_eq!(document.tool(), SchematicTool::GlobalLabel);
        let root = document.root_sheet().expect("root");
        assert_eq!(root.wires.len(), original.sheets[0].wires.len());
        for (current, before) in root.wires.iter().zip(&original.sheets[0].wires) {
            assert_eq!(current.id, before.id);
            assert_eq!(current.points, before.points);
        }
        assert_eq!(root.junctions.len(), original.sheets[0].junctions.len() + 1);
        assert_eq!(root.no_connects.len(), original.sheets[0].no_connects.len() + 1);
        assert_eq!(root.labels.len(), original.sheets[0].labels.len() + 2);
        assert_eq!(root.labels.last().map(|label| label.name.as_str()), Some("GLOBAL"));

        assert_eq!(document.data().components.len(), original.components.len());
        let component = &document.data().components[0];
        assert_eq!(component.id, original_component.id);
        assert_eq!(component.reference_designator, original_component.reference_designator);
        assert_eq!(component.placement.position, original_component.placement.position);
        assert_eq!(component.properties.len(), original_component.properties.len());
        for (current, before) in component.properties.iter().zip(&original_component.properties) {
            assert_eq!(current.name, before.name);
            assert_eq!(current.value, before.value);
        }
    }

    #[test]
    fn component_hit_testing_uses_parsed_symbol_body_and_pins() {
        let root_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hit-test-root");
        let component_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hit-test-component");
        let symbol = core::Symbol {
            name: "Device:R".to_string(),
            graphics: vec![core::symbol::SymbolGraphic::Rectangle {
                start: Point::new(-1.0, -2.0),
                end: Point::new(1.0, 2.0),
                style: Default::default(),
            }],
            pins: vec![core::Pin {
                number: "1".to_string(),
                position: core::symbol::PinPosition { x: -5.08, y: 0.0, angle: 0.0 },
                length: 2.54,
                ..Default::default()
            }],
            ..Default::default()
        };
        let component = Component {
            id: component_id,
            reference_designator: "R1".to_string(),
            symbol_id: Uuid::nil(),
            library_id: "Device:R".to_string(),
            placement: ComponentPlacement {
                position: Point::new(50.0, 50.0),
                unit: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let unresolved_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, b"hit-test-missing");
        let unresolved = Component {
            id: unresolved_id,
            reference_designator: "U1".to_string(),
            symbol_id: Uuid::nil(),
            library_id: "Missing:Part".to_string(),
            placement: ComponentPlacement {
                position: Point::new(100.0, 50.0),
                unit: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let data = SchematicData {
            sheets: vec![Sheet { id: root_id, name: "Root".to_string(), ..Sheet::default() }],
            symbols: vec![symbol],
            components: vec![component, unresolved],
            ..SchematicData::default()
        };
        let mut document = SchematicDocument::from_data(data);

        assert_eq!(
            document.select_at(Point::new(50.0, 50.0), 0.05),
            Some(SchematicSelection::Component(component_id)),
            "clicking the rendered body selects the component"
        );
        assert_eq!(
            document.select_at(Point::new(44.92, 50.0), 0.05),
            Some(SchematicSelection::Pin(component_id, 0)),
            "clicking a pin of the selected component selects the pin"
        );
        document.set_pin_selection_filter(false);
        assert_eq!(
            document.select_at(Point::new(50.0, 50.0), 0.05),
            Some(SchematicSelection::Component(component_id))
        );
        assert_eq!(
            document.select_at(Point::new(44.92, 50.0), 0.05),
            Some(SchematicSelection::Component(component_id)),
            "with pin selection off, a pin click selects the component"
        );
        document.set_pin_selection_filter(true);
        assert_eq!(
            document.select_at(Point::new(50.0, 50.0), 0.05),
            Some(SchematicSelection::Component(component_id))
        );
        assert_eq!(
            document.select_at(Point::new(44.92, 50.0), 0.05),
            Some(SchematicSelection::Pin(component_id, 0))
        );
        assert_eq!(document.selection_bounds(), Some([44.92, 50.0, 44.92, 50.0]));
        assert_eq!(
            document.delete_selection_set(),
            Ok(Vec::new()),
            "deleting a selected pin does nothing"
        );
        document.set_pin_selection_filter(false);
        assert_eq!(
            document.select_at(Point::new(50.0, 50.0), 0.05),
            Some(SchematicSelection::Component(component_id))
        );
        assert_eq!(
            document.select_at(Point::new(46.0, 50.0), 0.05),
            Some(SchematicSelection::Component(component_id)),
            "clicking the pin line selects the component"
        );
        document.set_pin_selection_filter(true);
        assert_eq!(
            document.select_at(Point::new(47.9, 52.3), 0.05),
            None,
            "the old placeholder area outside the symbol and pins is not selectable"
        );
        assert_eq!(
            document.select_at(Point::new(52.5, 50.0), 0.05),
            None,
            "empty space beside the body is not selectable"
        );
        assert_eq!(
            document.select_at(Point::new(102.3, 52.1), 0.05),
            Some(SchematicSelection::Component(unresolved_id)),
            "unresolved symbols keep the placeholder hit box"
        );
        assert_eq!(document.select_at(Point::new(90.0, 90.0), 0.05), None);
    }

    #[test]
    fn symbol_arc_sampling_follows_the_mid_point_and_stays_on_the_circle() {
        let start = Point::new(1.0, 0.0);
        let mid = Point::new(0.0, 1.0);
        let end = Point::new(-1.0, 0.0);
        let points = arc_polyline(start, mid, end);
        assert!(points.len() >= 18);
        assert_eq!(points[0], start);
        assert_eq!(points[points.len() - 1], end);
        for point in &points {
            assert!((point.distance_to(&Point::new(0.0, 0.0)) - 1.0).abs() < 1e-6);
            assert!(point.y >= -1e-9, "the arc must pass through the upper mid point");
        }
        assert!(points.iter().any(|point| point.distance_to(&mid) < 0.05));

        let reversed = arc_polyline(end, mid, start);
        assert_eq!(reversed[0], end);
        assert_eq!(reversed[reversed.len() - 1], start);
        assert!(reversed.iter().all(|point| point.y >= -1e-9));

        let collinear = arc_polyline(start, Point::new(0.0, 0.0), end);
        assert_eq!(collinear, vec![start, Point::new(0.0, 0.0), end]);
    }

    #[test]
    fn symbol_bounds_include_arcs_and_pins() {
        let component = Component {
            library_id: "Device:A".to_string(),
            placement: ComponentPlacement {
                position: Point::new(10.0, 20.0),
                unit: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let symbol = core::Symbol {
            name: "Device:A".to_string(),
            graphics: vec![core::symbol::SymbolGraphic::Arc {
                start: Point::new(1.0, 0.0),
                mid: Point::new(0.0, 1.0),
                end: Point::new(-1.0, 0.0),
                style: Default::default(),
            }],
            pins: vec![core::Pin {
                position: core::symbol::PinPosition { x: 0.0, y: -5.08, angle: 90.0 },
                length: 2.54,
                ..Default::default()
            }],
            ..Default::default()
        };
        let bounds = schematic_symbol_bounds(&component, &symbol).expect("bounds");
        assert!(bounds[0] <= 9.0 + 1e-9 && bounds[0] >= 8.9, "left arc bound {bounds:?}");
        assert!(bounds[2] >= 11.0 - 1e-9, "right arc bound {bounds:?}");
        assert!(bounds[1] <= 19.0 + 1e-9, "arc top bound {bounds:?}");
        assert!(bounds[3] >= 25.08 - 1e-9, "pin connection extends the bottom bound");
    }

    #[test]
    fn selection_hit_at_checks_only_the_selected_object_geometry() {
        let document = SchematicDocument::demo();
        let component = &document.data().components[0];
        let component_selection = SchematicSelection::Component(component.id);
        assert!(document.selection_hit_at(component_selection, component.placement.position, 0.1));
        assert!(!document.selection_hit_at(component_selection, Point::new(100.0, 150.0), 0.1));
        assert!(!document.selection_hit_at(component_selection, Point::new(f64::NAN, 0.0), 0.1));

        let root = document.root_sheet().expect("root");
        let wire = &root.wires[0];
        let wire_selection = SchematicSelection::Wire(wire.id);
        let midpoint = Point::new(
            (wire.points[0].x + wire.points[1].x) / 2.0,
            (wire.points[0].y + wire.points[1].y) / 2.0,
        );
        assert!(document.selection_hit_at(wire_selection, midpoint, 0.1));
        assert!(!document.selection_hit_at(wire_selection, component.placement.position, 0.1));

        let missing = SchematicSelection::Label(Uuid::nil());
        assert!(!document.selection_hit_at(missing, midpoint, 0.1));
    }

    #[test]
    fn multi_selection_additive_rectangle_move_and_delete() {
        let mut document = SchematicDocument::demo();
        let component_id = document.data().components[0].id;
        let wire_id = document.root_sheet().expect("root").wires[0].id;
        let wire_midpoint = Point::new(35.0, 50.0);

        assert!(document.select_component(component_id));
        assert_eq!(
            document.select_at_additive(wire_midpoint, 0.5),
            Some(SchematicSelection::Wire(wire_id))
        );
        assert_eq!(document.selection_count(), 2);
        assert_eq!(
            document.selections(),
            &[SchematicSelection::Component(component_id), SchematicSelection::Wire(wire_id)]
        );

        let component_position = document.data().components[0].placement.position;
        let wire_start = document.root_sheet().expect("root").wires[0].points[0];
        assert!(document.move_selected(Point::new(WIRE_GRID, -WIRE_GRID)).expect("move pair"));
        assert_eq!(
            document.data().components[0].placement.position,
            Point::new(component_position.x + WIRE_GRID, component_position.y - WIRE_GRID)
        );
        assert_eq!(
            document.root_sheet().expect("root").wires[0].points[0],
            Point::new(wire_start.x + WIRE_GRID, wire_start.y - WIRE_GRID)
        );
        assert_eq!(document.undo_len(), 1);
        assert!(document.undo());
        assert_eq!(document.data().components[0].placement.position, component_position);
        assert_eq!(document.root_sheet().expect("root").wires[0].points[0], wire_start);

        assert_eq!(
            document.select_in_rect(Point::new(-100.0, -100.0), Point::new(300.0, 300.0)),
            9
        );
        assert_eq!(
            document.select_at_additive(Point::new(57.0, 50.0), 3.0),
            Some(SchematicSelection::Component(component_id))
        );
        assert_eq!(document.selection_count(), 8);
        let removed = document.delete_selection_set().expect("delete selection set");
        assert_eq!(removed.len(), 8);
        assert_eq!(document.data().components.len(), 1);
        let root = document.root_sheet().expect("root");
        assert!(root.wires.is_empty());
        assert!(root.labels.is_empty());
        assert!(root.junctions.is_empty());
        assert!(root.no_connects.is_empty());
        assert_eq!(document.selection_count(), 0);
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 4);
        assert_eq!(document.root_sheet().expect("root").labels.len(), 2);

        let mut filtered = SchematicDocument::demo();
        filtered.set_selection_filter(SelectionFilter {
            components: true,
            wires: false,
            junctions: false,
            no_connects: false,
            labels: false,
        });
        assert_eq!(
            filtered.select_in_rect(Point::new(-100.0, -100.0), Point::new(300.0, 300.0)),
            1
        );
        assert_eq!(filtered.select_all(), 1);
        assert_eq!(filtered.select_in_rect(Point::new(f64::NAN, 0.0), Point::new(1.0, 1.0)), 0);
    }

    #[test]
    fn lasso_polygon_selects_enclosed_objects_and_respects_filter_and_invalid_input() {
        let mut document = SchematicDocument::demo();
        let component_id = document.data().components[0].id;
        let square = [
            Point::new(-100.0, -100.0),
            Point::new(300.0, -100.0),
            Point::new(300.0, 300.0),
            Point::new(-100.0, 300.0),
        ];
        assert_eq!(document.select_in_polygon(&square), 9);
        let around_component = [
            Point::new(48.0, 42.0),
            Point::new(65.0, 42.0),
            Point::new(65.0, 58.0),
            Point::new(48.0, 58.0),
        ];
        assert_eq!(document.select_in_polygon(&around_component), 1);
        assert_eq!(document.selection(), Some(SchematicSelection::Component(component_id)));
        // Short or non-finite input leaves the existing selection unchanged.
        assert_eq!(document.select_in_polygon(&square[..2]), 0);
        assert_eq!(document.selection_count(), 1);
        assert_eq!(
            document.select_in_polygon(&[
                Point::new(f64::NAN, 0.0),
                Point::new(1.0, 1.0),
                Point::new(2.0, 2.0),
            ]),
            0
        );
        assert_eq!(document.selection_count(), 1);
        document.set_selection_filter(SelectionFilter {
            components: true,
            wires: false,
            junctions: false,
            no_connects: false,
            labels: false,
        });
        assert_eq!(document.select_in_polygon(&square), 1);
        assert_eq!(document.selection(), Some(SchematicSelection::Component(component_id)));
    }

    #[test]
    fn clipboard_copy_paste_cut_and_duplicate_are_one_edit_and_round_trip() {
        let mut document = SchematicDocument::from_data(fixture());
        let component = document.data().components[0].clone();
        let wire = document.root_sheet().expect("root").wires[0].clone();
        assert!(document.select_component(component.id));
        let wire_midpoint = Point::new(
            (wire.points[0].x + wire.points[1].x) / 2.0,
            (wire.points[0].y + wire.points[1].y) / 2.0,
        );
        assert_eq!(
            document.select_at_additive(wire_midpoint, 0.05),
            Some(SchematicSelection::Wire(wire.id))
        );
        assert_eq!(document.selection_count(), 2);
        assert_eq!(document.copy_selection().expect("copy"), 2);
        assert!(!document.dirty());
        assert_eq!(document.undo_len(), 0);
        assert!(document.has_clipboard());
        assert!(document.clipboard_origin().is_some());

        let offset = Point::new(2.54, -2.54);
        assert_eq!(document.paste_clipboard(offset).expect("paste"), 2);
        assert_eq!(document.selection_count(), 2);
        assert_eq!(document.data().components.len(), 2);
        assert_eq!(document.root_sheet().expect("root").wires.len(), 3);
        let copied_component = document.data().components[1].clone();
        assert_ne!(copied_component.id, component.id);
        assert_eq!(
            copied_component.placement.position,
            Point::new(
                component.placement.position.x + offset.x,
                component.placement.position.y + offset.y
            )
        );
        let copied_wire = document.root_sheet().expect("root").wires[2].clone();
        assert_ne!(copied_wire.id, wire.id);
        assert_eq!(
            copied_wire.points[0],
            Point::new(wire.points[0].x + offset.x, wire.points[0].y + offset.y)
        );
        assert_eq!(document.undo_len(), 1);

        let path = temp_path("clipboard.kicad_sch");
        document.save_path(&path).expect("save pasted");
        let source = std::fs::read_to_string(&path).expect("read pasted");
        assert!(source.contains(&component.id.to_string()));
        assert!(source.contains(&copied_component.id.to_string()));
        assert!(source.contains(&wire.id.to_string()));
        assert!(source.contains(&copied_wire.id.to_string()));
        let reloaded = crate::document::load_schematic(&path).expect("reload pasted").data;
        assert_eq!(reloaded.components.len(), 2);
        assert!(reloaded.components.iter().any(|item| item.id == copied_component.id));
        assert_eq!(reloaded.sheets[0].wires.len(), 3);
        assert!(reloaded.sheets[0].wires.iter().any(|item| item.id == copied_wire.id));

        assert!(document.undo());
        assert_eq!(document.data().components.len(), 1);
        assert_eq!(document.root_sheet().expect("root").wires.len(), 2);
        assert!(document.redo());
        assert_eq!(document.data().components.len(), 2);

        assert!(document.select_component(component.id));
        let undo_before = document.undo_len();
        assert_eq!(document.duplicate_selection(PASTE_OFFSET).expect("duplicate"), 1);
        assert_eq!(document.data().components.len(), 3);
        assert_eq!(document.undo_len(), undo_before + 1);
        assert!(document.undo());
        assert_eq!(document.data().components.len(), 2);

        let wire_midpoint = Point::new(
            (wire.points[0].x + wire.points[1].x) / 2.0,
            (wire.points[0].y + wire.points[1].y) / 2.0,
        );
        assert_eq!(
            document.select_at(wire_midpoint, 0.05),
            Some(SchematicSelection::Wire(wire.id))
        );
        assert_eq!(document.cut_selection().expect("cut"), 1);
        assert_eq!(document.root_sheet().expect("root").wires.len(), 2);
        assert_eq!(document.selection_count(), 0);
        assert!(document.has_clipboard());
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 3);
        assert_eq!(
            document.paste_clipboard(Point::new(f64::NAN, 0.0)),
            Err(SchematicEditError::InvalidPoint)
        );
        let mut empty = SchematicDocument::empty();
        assert_eq!(empty.paste_clipboard(PASTE_OFFSET), Err(SchematicEditError::EmptyClipboard));
        let _ = std::fs::remove_dir_all(path.parent().expect("temp root"));
    }

    #[test]
    fn custom_fields_add_edit_remove_atomically_and_round_trip() {
        let mut document = SchematicDocument::from_data(fixture());
        let component_id = document.data().components[0].id;
        assert!(document.select_component(component_id));
        assert!(document.set_selected_component_field("MPN", "ABC-123").expect("add custom"));
        assert!(!document.set_selected_component_field("MPN", "ABC-123").expect("no-op"));
        assert!(
            document
                .set_selected_component_field("Datasheet", "https://example.test/r")
                .expect("edit existing field")
        );
        assert_eq!(
            document.remove_selected_component_field("Reference"),
            Err(SchematicEditError::CannotRemoveCoreField)
        );
        assert_eq!(
            document.remove_selected_component_field("Missing"),
            Err(SchematicEditError::MissingComponentField)
        );
        assert_eq!(
            document.set_selected_component_field("  ", "x"),
            Err(SchematicEditError::InvalidFieldName)
        );
        let snapshot = document.data().clone();
        let undo_before = document.undo_len();
        assert_eq!(
            document.set_selected_component_field_edits(&[
                ("MPN".to_string(), "NEW".to_string()),
                ("Reference".to_string(), "bad reference".to_string()),
            ]),
            Err(SchematicEditError::InvalidReference)
        );
        let properties = |component: &Component| {
            component
                .properties
                .iter()
                .map(|property| (property.name.clone(), property.value.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(properties(&document.data().components[0]), properties(&snapshot.components[0]));
        assert_eq!(document.undo_len(), undo_before);
        assert!(document.remove_selected_component_field("Datasheet").expect("remove field"));

        let path = temp_path("fields.kicad_sch");
        document.save_path(&path).expect("save fields");
        let source = std::fs::read_to_string(&path).expect("read fields");
        assert!(source.contains("(property \"MPN\" \"ABC-123\""));
        assert_eq!(source.matches("(property \"Datasheet\" ").count(), 1);
        let reloaded = crate::document::load_schematic(&path).expect("reload fields").data;
        let component = &reloaded.components[0];
        assert!(
            component
                .properties
                .iter()
                .any(|property| { property.name == "MPN" && property.value == "ABC-123" })
        );
        assert!(!component.properties.iter().any(|property| property.name == "Datasheet"));
        assert!(component.property_placements.iter().any(|placement| placement.name == "MPN"));
        assert!(document.undo());
        assert!(
            document.data().components[0]
                .properties
                .iter()
                .any(|property| property.name == "Datasheet")
        );
        let _ = std::fs::remove_dir_all(path.parent().expect("temp root"));
    }

    #[test]
    fn symbol_properties_dialog_edit_reorders_adds_removes_and_updates_multipart_fields() {
        let mut document = SchematicDocument::from_data(fixture());
        let component_id = document.data().components[0].id;
        assert!(document.select_component(component_id));
        assert!(document.set_selected_component_field("MPN", "ABC-123").expect("add custom"));
        let undo_before = document.undo_len();
        let fields = vec![
            SymbolPropertiesFieldEdit {
                name: "Reference".to_string(),
                original_name: Some("Reference".to_string()),
                value: "R9".to_string(),
                visible: true,
                show_name: false,
                italic: false,
                bold: false,
                horizontal: FieldHorizontalAlign::Right,
                vertical: FieldVerticalAlign::Top,
            },
            SymbolPropertiesFieldEdit {
                name: "Value".to_string(),
                original_name: Some("Value".to_string()),
                value: "4k7".to_string(),
                visible: true,
                show_name: false,
                italic: false,
                bold: false,
                horizontal: FieldHorizontalAlign::Center,
                vertical: FieldVerticalAlign::Center,
            },
            SymbolPropertiesFieldEdit {
                name: "Footprint".to_string(),
                original_name: Some("Footprint".to_string()),
                value: "Resistor_SMD:R_0402".to_string(),
                visible: false,
                show_name: false,
                italic: false,
                bold: false,
                horizontal: FieldHorizontalAlign::Center,
                vertical: FieldVerticalAlign::Center,
            },
            SymbolPropertiesFieldEdit {
                name: "Datasheet".to_string(),
                original_name: Some("Datasheet".to_string()),
                value: "~".to_string(),
                visible: false,
                show_name: false,
                italic: false,
                bold: false,
                horizontal: FieldHorizontalAlign::Center,
                vertical: FieldVerticalAlign::Center,
            },
            SymbolPropertiesFieldEdit {
                name: "QTY".to_string(),
                original_name: None,
                value: "4".to_string(),
                visible: true,
                show_name: false,
                italic: false,
                bold: false,
                horizontal: FieldHorizontalAlign::Left,
                vertical: FieldVerticalAlign::Bottom,
            },
        ];
        let edits = SymbolPropertiesDialogEdits {
            fields: fields.clone(),
            unit: Some(2),
            body_style: Some(2),
            ..Default::default()
        };
        assert!(document.apply_selected_component_properties_dialog(&edits).expect("apply dialog"));
        assert_eq!(document.undo_len(), undo_before + 1);
        {
            let component = &document.data().components[0];
            let names: Vec<&str> =
                component.properties.iter().map(|property| property.name.as_str()).collect();
            assert_eq!(names, vec!["Reference", "Value", "Footprint", "Datasheet", "QTY"]);
            assert!(!component.property_placements.iter().any(|p| p.name == "MPN"));
            let placement = |name: &str| {
                component
                    .property_placements
                    .iter()
                    .find(|placement| placement.name == name)
                    .expect("field placement")
            };
            let reference = placement("Reference");
            assert!(reference.justify_right && reference.justify_top);
            assert!(!reference.justify_left && !reference.justify_bottom);
            let qty = placement("QTY");
            assert!(qty.visible && qty.justify_left && qty.justify_bottom);
            assert_eq!(component.placement.unit, 2);
            assert_eq!(component.placement.body_style, 2);
        }
        let before_invalid = document.undo_len();
        assert!(!document.apply_selected_component_properties_dialog(&edits).expect("no-op apply"));
        assert_eq!(document.undo_len(), before_invalid);
        let snapshot = document.data().clone();
        let mut invalid_reference = edits.clone();
        invalid_reference.fields[0].value = "bad reference".to_string();
        assert_eq!(
            document.apply_selected_component_properties_dialog(&invalid_reference),
            Err(SchematicEditError::InvalidReference)
        );
        let mut missing_mandatory = edits.clone();
        missing_mandatory.fields.remove(0);
        assert_eq!(
            document.apply_selected_component_properties_dialog(&missing_mandatory),
            Err(SchematicEditError::CannotRemoveCoreField)
        );
        // Rename of a custom field keeps its placement and style flags.
        let mut renamed = edits.clone();
        renamed.fields[4].name = "QUANTITY".to_string();
        renamed.fields[4].original_name = Some("QTY".to_string());
        renamed.fields[4].show_name = true;
        renamed.fields[4].italic = true;
        renamed.fields[4].bold = true;
        renamed.fields[4].value = "7".to_string();
        assert!(document.apply_selected_component_properties_dialog(&renamed).expect("rename"));
        {
            let component = &document.data().components[0];
            assert!(component.properties.iter().any(|property| property.name == "QUANTITY"));
            assert!(!component.properties.iter().any(|property| property.name == "QTY"));
            let placement = component
                .property_placements
                .iter()
                .find(|placement| placement.name == "QUANTITY")
                .expect("renamed placement");
            assert!(placement.show_name && placement.italic && placement.bold);
            assert!(!component.property_placements.iter().any(|p| p.name == "QTY"));
        }
        // Core fields cannot be renamed.
        let before_core_rename = document.undo_len();
        let mut core_rename = edits.clone();
        core_rename.fields[0].name = "Designator".to_string();
        core_rename.fields[0].original_name = Some("Reference".to_string());
        assert_eq!(
            document.apply_selected_component_properties_dialog(&core_rename),
            Err(SchematicEditError::CannotRenameCoreField)
        );
        assert_eq!(document.undo_len(), before_core_rename);
        let mut duplicate = edits.clone();
        duplicate.fields.push(SymbolPropertiesFieldEdit {
            name: "QTY".to_string(),
            original_name: None,
            value: "5".to_string(),
            visible: true,
            show_name: false,
            italic: false,
            bold: false,
            horizontal: FieldHorizontalAlign::Left,
            vertical: FieldVerticalAlign::Bottom,
        });
        assert_eq!(
            document.apply_selected_component_properties_dialog(&duplicate),
            Err(SchematicEditError::InvalidFieldName)
        );
        assert_eq!(document.undo_len(), before_core_rename);
        assert_eq!(document.data().components[0].id, snapshot.components[0].id);
        assert_eq!(document.data().components[0].properties.len(), 5);
        while document.undo_len() > undo_before {
            assert!(document.undo());
        }
        assert_eq!(document.undo_len(), undo_before);
    }

    #[test]
    fn wire_snapping_uses_pin_and_wire_anchors_and_adds_auto_junctions() {
        let mut document = SchematicDocument::from_data(fixture());
        let pin = document.resolve_wire_point(Point::new(50.2, 46.3), true).expect("pin snap");
        assert!((pin.x - 50.0).abs() < 1e-9 && (pin.y - 46.19).abs() < 1e-9);
        assert_eq!(
            document.resolve_wire_point(Point::new(50.2, 46.3), false).expect("raw"),
            Point::new(50.2, 46.3)
        );
        let endpoint =
            document.resolve_wire_point(Point::new(46.0, 50.1), true).expect("wire endpoint snap");
        assert!((endpoint.x - 46.19).abs() < 1e-9 && (endpoint.y - 50.0).abs() < 1e-9);
        document.begin_wire(Point::new(50.2, 46.3)).expect("start near pin");
        document.wire_click(Point::new(46.0, 50.0), true).expect("end near wire endpoint");
        assert_eq!(document.pending_points(), &[Point::new(50.0, 46.19), Point::new(46.19, 50.0)]);

        let mut auto = SchematicDocument::empty();
        auto.wire_click(Point::new(10.16, 10.16), true).expect("wire start");
        auto.wire_click(Point::new(20.32, 10.16), true).expect("wire end");
        auto.finish_wire().expect("finish first wire");
        assert!(auto.root_sheet().expect("root").junctions.is_empty());
        auto.wire_click(Point::new(15.24, 10.16), true).expect("branch start");
        auto.wire_click(Point::new(15.24, 20.32), true).expect("branch end");
        auto.finish_wire().expect("finish branch");
        let root = auto.root_sheet().expect("root");
        assert_eq!(root.junctions.len(), 1);
        assert_eq!(root.junctions[0].position, Point::new(15.24, 10.16));
        // Adding the junction breaks the crossed wire into two pieces, like KiCad.
        assert_eq!(root.wires.len(), 3);
        assert_eq!(root.wires[0].points, vec![Point::new(10.16, 10.16), Point::new(15.24, 10.16)]);
        assert_eq!(root.wires[1].points, vec![Point::new(15.24, 10.16), Point::new(15.24, 20.32)]);
        assert_eq!(root.wires[2].points, vec![Point::new(15.24, 10.16), Point::new(20.32, 10.16)]);
        assert_eq!(auto.undo_len(), 2);
        auto.wire_click(Point::new(15.24, 10.16), true).expect("third start");
        auto.wire_click(Point::new(25.4, 5.08), true).expect("third end");
        auto.finish_wire().expect("finish third");
        assert_eq!(auto.root_sheet().expect("root").junctions.len(), 1);
        assert!(auto.undo());
        assert_eq!(auto.root_sheet().expect("root").wires.len(), 3);
        assert_eq!(auto.root_sheet().expect("root").junctions.len(), 1);
        assert!(auto.undo());
        assert_eq!(auto.root_sheet().expect("root").wires.len(), 1);
        assert!(auto.root_sheet().expect("root").junctions.is_empty());

        let mut suppressed = SchematicDocument::empty();
        suppressed.place_no_connect(Point::new(15.24, 10.16)).expect("no connect");
        suppressed.set_tool(SchematicTool::Wire);
        suppressed.wire_click(Point::new(10.16, 10.16), true).expect("wire start");
        suppressed.wire_click(Point::new(20.32, 10.16), true).expect("wire end");
        suppressed.finish_wire().expect("finish");
        suppressed.wire_click(Point::new(15.24, 10.16), true).expect("branch start");
        suppressed.wire_click(Point::new(15.24, 20.32), true).expect("branch end");
        suppressed.finish_wire().expect("finish branch");
        assert!(suppressed.root_sheet().expect("root").junctions.is_empty());
    }

    #[test]
    fn wire_line_modes_constrain_preview_clicks_and_legacy_add() {
        let mut document = SchematicDocument::empty();
        assert_eq!(document.line_mode(), WireLineMode::Free);
        document.set_line_mode(WireLineMode::Orthogonal);
        assert_eq!(document.line_mode(), WireLineMode::Orthogonal);
        document.wire_click(Point::new(10.16, 10.16), true).expect("start");
        assert_eq!(
            document.resolve_wire_preview(Point::new(20.32, 15.24), true).expect("preview"),
            Point::new(20.32, 10.16)
        );
        document.wire_click(Point::new(20.32, 15.24), true).expect("horizontal click");
        assert_eq!(
            document.pending_points(),
            &[Point::new(10.16, 10.16), Point::new(20.32, 10.16)]
        );
        document.wire_click(Point::new(21.0, 20.0), false).expect("vertical click");
        assert_eq!(document.pending_points()[2], Point::new(20.32, 20.0));
        assert_eq!(document.finish_wire().expect("finish"), 2);
        let wires = &document.root_sheet().expect("root").wires;
        assert_eq!(wires.len(), 2);
        assert_eq!(wires[0].points, vec![Point::new(10.16, 10.16), Point::new(20.32, 10.16)]);
        assert_eq!(wires[1].points, vec![Point::new(20.32, 10.16), Point::new(20.32, 20.0)]);

        let mut diagonal = SchematicDocument::empty();
        diagonal.set_line_mode(WireLineMode::Diagonal45);
        diagonal.wire_click(Point::new(10.16, 10.16), true).expect("start");
        assert_eq!(
            diagonal.resolve_wire_preview(Point::new(20.32, 11.43), false).expect("flat"),
            Point::new(20.32, 10.16)
        );
        assert_eq!(
            diagonal.resolve_wire_preview(Point::new(11.43, 20.32), false).expect("steep"),
            Point::new(10.16, 20.32)
        );
        assert_eq!(
            diagonal.resolve_wire_preview(Point::new(20.32, 17.78), false).expect("diagonal"),
            Point::new(20.32, 20.32)
        );
        assert_eq!(
            diagonal.resolve_wire_preview(Point::new(5.08, 6.35), false).expect("negative"),
            Point::new(5.08, 5.08)
        );
        diagonal.wire_click(Point::new(20.32, 17.78), false).expect("diagonal click");
        assert_eq!(diagonal.pending_points()[1], Point::new(20.32, 20.32));
        assert_eq!(diagonal.finish_wire().expect("finish"), 1);

        let mut free = SchematicDocument::empty();
        assert_eq!(
            free.resolve_wire_preview(Point::new(17.0, 13.0), false).expect("free"),
            Point::new(17.0, 13.0)
        );
        free.wire_click(Point::new(10.0, 10.0), false).expect("free start");
        assert_eq!(
            free.resolve_wire_preview(Point::new(17.0, 13.0), false).expect("free preview"),
            Point::new(17.0, 13.0)
        );
        assert_eq!(free.add_wire(Point::new(17.0, 13.0)).expect("legacy add"), WireClick::Added);
    }

    #[test]
    fn annotation_fills_unannotated_and_duplicate_references_atomically() {
        let mut data = SchematicDocument::demo().data().clone();
        let template = data.components[0].clone();
        let make = |id: u128, reference: &str| {
            let mut component = template.clone();
            component.id = Uuid::from_u128(id);
            component.reference_designator = reference.to_string();
            for property in &mut component.properties {
                if property.name == "Reference" {
                    property.value = reference.to_string();
                }
            }
            component
        };
        data.components = vec![
            make(1, "R1"),
            make(2, "R?"),
            make(3, "R1"),
            make(4, "C?"),
            make(5, "#PWR?"),
            make(6, "R2"),
        ];
        data.sheets[0].components = data.components.iter().map(|component| component.id).collect();
        let mut document = SchematicDocument::from_data(data);

        assert_eq!(document.annotate().expect("annotate"), 4);
        let references: Vec<&str> = document
            .data()
            .components
            .iter()
            .map(|component| component.reference_designator.as_str())
            .collect();
        assert_eq!(references, ["R1", "R3", "R4", "C1", "#PWR1", "R2"]);
        for component in &document.data().components {
            let reference = component
                .properties
                .iter()
                .find(|property| property.name == "Reference")
                .expect("Reference property");
            assert_eq!(reference.value, component.reference_designator);
        }
        assert_eq!(document.undo_len(), 1);
        assert_eq!(document.annotate().expect("second annotate is a no-op"), 0);
        assert_eq!(document.undo_len(), 1);
        assert!(document.undo());
        assert_eq!(document.data().components[1].reference_designator, "R?");
        assert_eq!(document.data().components[2].reference_designator, "R1");
        assert!(document.redo());
        assert_eq!(document.data().components[2].reference_designator, "R4");
    }

    fn annotation_component(
        template: &Component,
        id: u128,
        reference: &str,
        position: Point,
        unit: u32,
    ) -> Component {
        let mut component = template.clone();
        component.id = Uuid::from_u128(id);
        component.reference_designator = reference.to_string();
        component.placement.position = position;
        component.placement.unit = unit;
        for property in &mut component.properties {
            if property.name == "Reference" {
                property.value = reference.to_string();
            }
        }
        component
    }

    #[test]
    fn annotation_options_sort_scope_numbering_and_clear_work_atomically() {
        let mut data = SchematicDocument::demo().data().clone();
        let template = data.components[0].clone();
        data.components = vec![
            annotation_component(&template, 1, "R?", Point::new(60.0, 20.0), 1),
            annotation_component(&template, 2, "R?", Point::new(20.0, 20.0), 1),
            annotation_component(&template, 3, "R?", Point::new(20.0, 50.0), 1),
            annotation_component(&template, 4, "C?", Point::new(10.0, 90.0), 1),
        ];
        data.sheets[0].components = data.components.iter().map(|component| component.id).collect();
        let mut document = SchematicDocument::from_data(data);
        assert_eq!(
            document
                .annotate_with_options(AnnotationOptions {
                    scope: AnnotationScope::EntireSchematic,
                    sort_order: AnnotationSortOrder::XPosition,
                    mode: AnnotationMode::KeepExisting,
                    numbering: AnnotationNumbering::FirstFreeAfterStart,
                    start_number: 0,
                    ..Default::default()
                })
                .expect("annotate"),
            4
        );
        let references: Vec<&str> = document
            .data()
            .components
            .iter()
            .map(|component| component.reference_designator.as_str())
            .collect();
        assert_eq!(references, ["R3", "R1", "R2", "C1"]);
        assert_eq!(document.undo_len(), 1);

        assert_eq!(
            document
                .annotate_with_options(AnnotationOptions {
                    scope: AnnotationScope::EntireSchematic,
                    sort_order: AnnotationSortOrder::YPosition,
                    mode: AnnotationMode::ResetExisting,
                    numbering: AnnotationNumbering::FirstFreeAfterStart,
                    start_number: 9,
                    ..Default::default()
                })
                .expect("reset annotate"),
            4
        );
        let references: Vec<&str> = document
            .data()
            .components
            .iter()
            .map(|component| component.reference_designator.as_str())
            .collect();
        assert_eq!(references, ["R11", "R10", "R12", "C10"]);
        assert_eq!(document.undo_len(), 2);

        let mut keep_data = SchematicDocument::demo().data().clone();
        let keep_template = keep_data.components[0].clone();
        keep_data.components = vec![
            annotation_component(&keep_template, 1, "R?", Point::new(10.0, 10.0), 1),
            annotation_component(&keep_template, 2, "R5", Point::new(20.0, 10.0), 1),
            annotation_component(&keep_template, 3, "R5", Point::new(30.0, 10.0), 1),
        ];
        keep_data.sheets[0].components =
            keep_data.components.iter().map(|component| component.id).collect();
        let mut keep = SchematicDocument::from_data(keep_data);
        assert_eq!(keep.annotate_with_options(AnnotationOptions::default()).expect("keep"), 2);
        let references: Vec<&str> = keep
            .data()
            .components
            .iter()
            .map(|component| component.reference_designator.as_str())
            .collect();
        assert_eq!(references, ["R1", "R5", "R2"]);

        let mut scoped = SchematicDocument::demo();
        let child_id = scoped
            .data()
            .sheets
            .iter()
            .find(|sheet| sheet.parent.is_some())
            .expect("child sheet")
            .id;
        let mut data = scoped.data().clone();
        let template = data.components[0].clone();
        data.components = vec![
            annotation_component(&template, 1, "R10", Point::new(10.0, 10.0), 1),
            annotation_component(&template, 2, "R?", Point::new(20.0, 20.0), 1),
        ];
        for sheet in &mut data.sheets {
            sheet.components.clear();
        }
        data.sheets[0].components.push(Uuid::from_u128(1));
        data.sheets
            .iter_mut()
            .find(|sheet| sheet.id == child_id)
            .expect("child sheet in data")
            .components
            .push(Uuid::from_u128(2));
        scoped = SchematicDocument::from_data(data);
        assert!(scoped.set_active_sheet(child_id));
        assert_eq!(
            scoped
                .annotate_with_options(AnnotationOptions {
                    scope: AnnotationScope::CurrentSheet,
                    sort_order: AnnotationSortOrder::XPosition,
                    mode: AnnotationMode::KeepExisting,
                    numbering: AnnotationNumbering::FirstFreeAfterSheet100,
                    start_number: 0,
                    ..Default::default()
                })
                .expect("sheet annotate"),
            1
        );
        assert_eq!(scoped.data().components[0].reference_designator, "R10");
        assert_eq!(scoped.data().components[1].reference_designator, "R201");

        assert!(scoped.select_component(Uuid::from_u128(2)));
        assert_eq!(
            scoped.clear_annotation(AnnotationScope::SelectedItems).expect("clear selected"),
            1
        );
        assert_eq!(scoped.data().components[0].reference_designator, "R10");
        assert_eq!(scoped.data().components[1].reference_designator, "R?");
        let undo_before = scoped.undo_len();
        assert_eq!(
            scoped.clear_annotation(AnnotationScope::SelectedItems).expect("clear no-op"),
            0
        );
        assert_eq!(scoped.undo_len(), undo_before);
        assert!(scoped.undo());
        assert_eq!(scoped.data().components[1].reference_designator, "R201");
        assert_eq!(
            scoped.clear_annotation(AnnotationScope::EntireSchematic).expect("clear all"),
            2
        );
        assert_eq!(scoped.data().components[0].reference_designator, "R?");
        assert_eq!(scoped.data().components[1].reference_designator, "R?");
    }

    fn test_symbol(power: bool) -> core::Symbol {
        core::Symbol {
            name: if power { "GND" } else { "R" }.to_string(),
            library: "Device".to_string(),
            power,
            properties: vec![
                core::component::ComponentProperty {
                    name: "Reference".to_string(),
                    value: if power { "#PWR" } else { "R" }.to_string(),
                },
                core::component::ComponentProperty {
                    name: "Value".to_string(),
                    value: if power { "GND" } else { "R" }.to_string(),
                },
                core::component::ComponentProperty {
                    name: "Footprint".to_string(),
                    value: String::new(),
                },
            ],
            pins: vec![core::Pin {
                number: "1".to_string(),
                name: if power { "GND" } else { "~" }.to_string(),
                electrical_type: if power { PinType::Power } else { PinType::Passive },
                unit: 1,
                body_style: 1,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn symbol_placement_fields_styles_and_power_symbols() {
        let mut document = SchematicDocument::empty();
        let power = test_symbol(true);
        assert!(matches!(
            document.place_power_symbol(
                &test_symbol(false),
                "Device:GND",
                Point::new(10.0, 10.0),
                1,
                1
            ),
            Err(SchematicEditError::InvalidSymbol)
        ));
        let resistor = test_symbol(false);
        let id = document
            .place_symbol(&resistor, "Device:R", Point::new(50.8, 50.8), 1, 1)
            .expect("place resistor");
        let second = document
            .place_symbol(&resistor, "Device:R", Point::new(76.2, 50.8), 1, 1)
            .expect("second resistor");
        assert_eq!(document.data().components[0].reference_designator, "R1");
        assert_eq!(document.data().components[1].reference_designator, "R2");
        assert_eq!(document.data().symbols.len(), 1);
        assert_eq!(document.data().symbols[0].name, "Device:R");
        assert_eq!(document.active_sheet().expect("sheet").components.len(), 2);
        let component = &document.data().components[0];
        assert_eq!(component.id, id);
        let reference_style = component
            .property_placements
            .iter()
            .find(|placement| placement.name == "Reference")
            .expect("reference placement");
        assert!(reference_style.visible);
        let footprint_style = component
            .property_placements
            .iter()
            .find(|placement| placement.name == "Footprint")
            .expect("footprint placement");
        assert!(!footprint_style.visible);
        assert_eq!(document.selection(), Some(SchematicSelection::Component(second)));
        assert_eq!(document.tool(), SchematicTool::PlaceSymbol);
        assert!(document.select_component(id));
        assert_eq!(document.selection(), Some(SchematicSelection::Component(id)));

        assert!(
            document
                .set_selected_component_field_style(
                    "Reference",
                    Some(false),
                    Some(Point::new(51.0, 55.0)),
                    Some(90.0),
                    Some(2.0),
                )
                .expect("style edit")
        );
        let placement = document.data().components[0]
            .property_placements
            .iter()
            .find(|placement| placement.name == "Reference")
            .expect("placement");
        assert!(!placement.visible);
        assert_eq!(placement.position, Point::new(51.0, 55.0));
        assert_eq!(placement.rotation, 90.0);
        assert_eq!(placement.font_size, 2.0);

        let power_id = document
            .place_power_symbol(&power, "power:GND", Point::new(38.1, 76.2), 1, 1)
            .expect("place power");
        let placed = document
            .data()
            .components
            .iter()
            .find(|component| component.id == power_id)
            .expect("power component");
        assert_eq!(placed.reference_designator, "#PWR01");
        assert_eq!(document.tool(), SchematicTool::PlacePower);
        let reference = placed
            .property_placements
            .iter()
            .find(|placement| placement.name == "Reference")
            .expect("power reference");
        assert!(!reference.visible);
        let value = placed
            .property_placements
            .iter()
            .find(|placement| placement.name == "Value")
            .expect("power value");
        assert!(value.visible);
        assert!(document.undo());
        assert_eq!(document.data().components.len(), 2);
        assert_eq!(document.data().components[1].id, second);
    }

    #[test]
    fn active_sheet_navigation_sheet_creation_pins_and_hierarchy_round_trip() {
        let directory = std::env::temp_dir().join(format!("kaicad-hierarchy-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let root_path = directory.join("root.kicad_sch");
        let mut document = SchematicDocument::empty();
        let root_id = document.root_sheet().expect("root").id;
        let child_id = document
            .create_sheet(
                "Power",
                Some("power.kicad_sch"),
                Point::new(50.0, 50.0),
                Point::new(30.0, 20.0),
            )
            .expect("create child");
        assert_eq!(document.data().sheets.len(), 2);
        assert!(document.set_active_sheet(child_id));
        assert_eq!(document.active_sheet().expect("active").file_name, "power.kicad_sch");
        assert!(document.can_navigate_back());
        document
            .place_label(Point::new(25.4, 25.4), LabelType::Hierarchical, "VIN")
            .expect("hier label");
        document
            .place_label(Point::new(50.8, 25.4), LabelType::Hierarchical, "GND")
            .expect("second hier label");
        assert_eq!(document.sync_all_sheet_pins().expect("sync pins"), 2);
        let sheet = document.active_sheet().expect("child sheet");
        assert_eq!(sheet.pins.len(), 2);
        assert_eq!(sheet.pins[0].name, "VIN");
        assert_eq!(sheet.pins[1].name, "GND");
        assert!(document.navigate_back());
        assert_eq!(document.active_sheet_id(), Some(root_id));
        assert!(document.navigate_forward());
        assert_eq!(document.active_sheet_id(), Some(child_id));
        assert!(document.navigate_up());
        assert_eq!(document.active_sheet_id(), Some(root_id));
        assert_eq!(document.undo_len(), 4);

        document.save_path(&root_path).expect("save hierarchy");
        assert!(directory.join("power.kicad_sch").is_file());
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&root_path).expect("reopen hierarchy");
        assert_eq!(reopened.data().sheets.len(), 2);
        let reopened_child = reopened
            .data()
            .sheets
            .iter()
            .find(|sheet| sheet.id == child_id)
            .expect("reopened child");
        assert_eq!(reopened_child.name, "Power");
        assert_eq!(reopened_child.pins.len(), 2);
        assert_eq!(reopened_child.pins[0].name, "VIN");
        assert_eq!(reopened_child.labels.len(), 2);
        assert!(
            reopened_child.labels.iter().all(|label| label.label_type == LabelType::Hierarchical)
        );
        let reopened_parent =
            reopened.data().sheets.iter().find(|sheet| sheet.id == root_id).expect("reopened root");
        assert_eq!(reopened_parent.file_name, "");
        assert_eq!(reopened_parent.children, vec![child_id]);
        std::fs::remove_dir_all(directory).expect("clean temp dir");
    }

    #[test]
    fn sheet_rename_delete_and_reorder_are_undoable_and_round_trip() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-sheet-manage-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let root_path = directory.join("root.kicad_sch");
        let mut document = SchematicDocument::empty();
        let root_id = document.root_sheet().expect("root").id;
        let power = document
            .create_sheet(
                "Power",
                Some("power.kicad_sch"),
                Point::new(50.0, 50.0),
                Point::new(30.0, 20.0),
            )
            .expect("power sheet");
        let control = document
            .create_sheet(
                "Control",
                Some("control.kicad_sch"),
                Point::new(90.0, 50.0),
                Point::new(30.0, 20.0),
            )
            .expect("control sheet");
        assert!(document.set_active_sheet(power));
        let stage = document
            .create_sheet(
                "Stage",
                Some("stage.kicad_sch"),
                Point::new(60.0, 80.0),
                Point::new(30.0, 20.0),
            )
            .expect("nested sheet");

        assert_eq!(
            document.rename_sheet(root_id, "Renamed Root"),
            Err(SchematicEditError::InvalidSheet)
        );
        assert_eq!(document.rename_sheet(power, "   "), Err(SchematicEditError::InvalidSheet));
        assert_eq!(document.rename_sheet(power, "Control"), Err(SchematicEditError::InvalidSheet));
        assert_eq!(document.rename_sheet(power, "Supply"), Ok(true));
        assert_eq!(document.rename_sheet(power, "Supply"), Ok(false));
        assert_eq!(
            document.data().sheets.iter().find(|sheet| sheet.id == power).expect("supply").name,
            "Supply"
        );
        assert!(document.undo());
        assert_eq!(
            document.data().sheets.iter().find(|sheet| sheet.id == power).expect("power").name,
            "Power"
        );
        assert!(document.redo());

        assert_eq!(document.move_sheet(control, -1), Ok(true));
        assert_eq!(document.root_sheet().expect("root").children, vec![control, power]);
        assert_eq!(document.move_sheet(control, -1), Ok(false));
        assert_eq!(document.move_sheet(power, 1), Ok(false));
        assert_eq!(document.move_sheet(control, 1), Ok(true));
        assert_eq!(document.root_sheet().expect("root").children, vec![power, control]);
        assert_eq!(document.move_sheet(control, -1), Ok(true));
        assert_eq!(document.root_sheet().expect("root").children, vec![control, power]);
        assert_eq!(document.move_sheet(root_id, 1), Err(SchematicEditError::InvalidSheet));
        assert_eq!(document.move_sheet(stage, 1), Ok(false));

        let undo_before = document.undo_len();
        assert!(document.set_active_sheet(stage));
        let deleted = document.delete_sheet(power).expect("delete subtree");
        assert_eq!(deleted, 2);
        assert_eq!(document.data().sheets.len(), 2);
        assert!(document.data().sheets.iter().all(|sheet| sheet.id != power && sheet.id != stage));
        assert_eq!(document.active_sheet_id(), Some(root_id));
        assert_eq!(document.root_sheet().expect("root").children, vec![control]);
        assert_eq!(document.delete_sheet(root_id), Err(SchematicEditError::InvalidSheet));
        assert!(document.undo());
        assert_eq!(document.data().sheets.len(), 4);
        assert_eq!(document.undo_len(), undo_before);
        assert!(document.data().sheets.iter().any(|sheet| sheet.id == stage));

        document.save_path(&root_path).expect("save hierarchy");
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&root_path).expect("reopen hierarchy");
        let reopened_root = reopened.root_sheet().expect("root");
        assert_eq!(reopened_root.children, vec![control, power]);
        let reopened_supply =
            reopened.data().sheets.iter().find(|sheet| sheet.id == power).expect("supply sheet");
        assert_eq!(reopened_supply.name, "Supply");
        assert_eq!(reopened_supply.children, vec![stage]);
        assert!(
            reopened
                .data()
                .sheets
                .iter()
                .any(|sheet| sheet.id == control && sheet.name == "Control")
        );
        std::fs::remove_dir_all(directory).expect("clean temp dir");
    }

    #[test]
    fn sheet_properties_update_validates_undoes_and_round_trips() {
        let directory = std::env::temp_dir().join(format!("kaicad-sheet-props-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let root_path = directory.join("root.kicad_sch");
        let mut document = SchematicDocument::empty();
        let root_id = document.root_sheet().expect("root").id;
        let power = document
            .create_sheet(
                "Power",
                Some("power.kicad_sch"),
                Point::new(50.8, 50.8),
                Point::new(30.0, 20.0),
            )
            .expect("power sheet");
        let other = document
            .create_sheet(
                "Aux",
                Some("aux.kicad_sch"),
                Point::new(101.6, 50.8),
                Point::new(30.0, 20.0),
            )
            .expect("aux sheet");

        assert_eq!(
            document.update_sheet_properties(
                root_id,
                "Root",
                "root.kicad_sch",
                Point::new(0.0, 0.0),
                Point::new(30.0, 20.0)
            ),
            Err(SchematicEditError::InvalidSheet)
        );
        assert_eq!(
            document.update_sheet_properties(
                power,
                "",
                "power.kicad_sch",
                Point::new(50.8, 50.8),
                Point::new(30.0, 20.0)
            ),
            Err(SchematicEditError::InvalidSheet)
        );
        assert_eq!(
            document.update_sheet_properties(
                power,
                "Aux",
                "power.kicad_sch",
                Point::new(50.8, 50.8),
                Point::new(30.0, 20.0)
            ),
            Err(SchematicEditError::InvalidSheet)
        );
        assert_eq!(
            document.update_sheet_properties(
                power,
                "Power",
                "aux.kicad_sch",
                Point::new(50.8, 50.8),
                Point::new(30.0, 20.0)
            ),
            Err(SchematicEditError::InvalidSheet)
        );
        assert_eq!(
            document.update_sheet_properties(
                power,
                "Power",
                "../escape.kicad_sch",
                Point::new(50.8, 50.8),
                Point::new(30.0, 20.0)
            ),
            Err(SchematicEditError::InvalidSheet)
        );
        assert_eq!(
            document.update_sheet_properties(
                power,
                "Power",
                "power.kicad_sch",
                Point::new(50.8, 50.8),
                Point::new(0.0, 20.0)
            ),
            Err(SchematicEditError::InvalidSheet)
        );
        let original =
            document.data().sheets.iter().find(|sheet| sheet.id == power).expect("power").clone();
        assert_eq!(
            document.update_sheet_properties(
                power,
                "Supply",
                "supply.kicad_sch",
                Point::new(63.5, 38.1),
                Point::new(45.0, 30.0)
            ),
            Ok(true)
        );
        let updated =
            document.data().sheets.iter().find(|sheet| sheet.id == power).expect("updated").clone();
        assert_eq!(updated.name, "Supply");
        assert_eq!(updated.file_name, "supply.kicad_sch");
        assert_eq!(updated.position, Point::new(63.5, 38.1));
        assert_eq!(updated.size, Point::new(45.0, 30.0));
        assert_eq!(
            document.update_sheet_properties(
                power,
                "Supply",
                "supply.kicad_sch",
                Point::new(63.5, 38.1),
                Point::new(45.0, 30.0)
            ),
            Ok(false)
        );
        assert!(document.undo());
        let reverted = document
            .data()
            .sheets
            .iter()
            .find(|sheet| sheet.id == power)
            .expect("reverted")
            .clone();
        assert_eq!(reverted.name, original.name);
        assert_eq!(reverted.file_name, original.file_name);
        assert_eq!(reverted.position, original.position);
        assert_eq!(reverted.size, original.size);
        assert!(document.redo());

        assert!(document.set_active_sheet(power));
        let top_level = document
            .create_sheet_under(
                root_id,
                "Top Level",
                None,
                Point::new(50.8, 101.6),
                Point::new(35.0, 20.0),
            )
            .expect("top-level child");
        assert_eq!(document.root_sheet().expect("root").children, vec![power, other, top_level]);
        assert_eq!(
            document.data().sheets.iter().find(|sheet| sheet.id == power).expect("power").children,
            Vec::<Uuid>::new()
        );

        document.save_path(&root_path).expect("save updated hierarchy");
        assert!(directory.join("supply.kicad_sch").is_file());
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&root_path).expect("reopen updated hierarchy");
        let reopened_supply =
            reopened.data().sheets.iter().find(|sheet| sheet.id == power).expect("reopened supply");
        assert_eq!(reopened_supply.name, "Supply");
        assert_eq!(reopened_supply.file_name, "supply.kicad_sch");
        assert_eq!(reopened_supply.position, Point::new(63.5, 38.1));
        assert_eq!(reopened_supply.size, Point::new(45.0, 30.0));
        assert!(reopened.data().sheets.iter().any(|sheet| {
            sheet.id == top_level && sheet.parent == Some(root_id) && sheet.name == "Top Level"
        }));
        std::fs::remove_dir_all(directory).expect("clean temp dir");
    }

    #[test]
    fn sheet_pin_edits_are_validated_undoable_and_round_trip() {
        let directory = std::env::temp_dir().join(format!("kaicad-sheet-pins-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let root_path = directory.join("root.kicad_sch");
        let mut document = SchematicDocument::empty();
        let power = document
            .create_sheet(
                "Power",
                Some("power.kicad_sch"),
                Point::new(50.8, 50.8),
                Point::new(30.0, 20.0),
            )
            .expect("power sheet");
        let pin_id = Uuid::new_v4();
        let pin = core::sheet::SheetPin {
            id: pin_id,
            name: "VIN".to_string(),
            electrical_type: core::symbol::PinType::Input,
            position: Point::new(50.8, 63.5),
            rotation: 180.0,
            font_size: 1.27,
            justify_left: false,
            justify_right: false,
        };
        assert_eq!(
            document.update_sheet_with_pins(
                power,
                "Power",
                "power.kicad_sch",
                Point::new(50.8, 50.8),
                Point::new(30.0, 20.0),
                std::slice::from_ref(&pin),
            ),
            Ok(true)
        );
        let empty_named = core::sheet::SheetPin { name: "  ".to_string(), ..pin.clone() };
        assert_eq!(
            document.update_sheet_with_pins(
                power,
                "Power",
                "power.kicad_sch",
                Point::new(50.8, 50.8),
                Point::new(30.0, 20.0),
                &[empty_named],
            ),
            Err(SchematicEditError::InvalidSheet)
        );
        let mut edited = pin.clone();
        edited.name = "VCC".to_string();
        edited.electrical_type = core::symbol::PinType::Power;
        edited.position = Point::new(50.8, 66.04);
        assert_eq!(
            document.update_sheet_with_pins(
                power,
                "Supply",
                "supply.kicad_sch",
                Point::new(63.5, 38.1),
                Point::new(45.0, 30.0),
                std::slice::from_ref(&edited),
            ),
            Ok(true)
        );
        assert!(document.undo());
        let reverted =
            document.data().sheets.iter().find(|sheet| sheet.id == power).expect("reverted");
        assert_eq!(reverted.pins, vec![pin]);
        assert!(document.redo());
        document.save_path(&root_path).expect("save pins");
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&root_path).expect("reopen pins");
        let reopened_supply =
            reopened.data().sheets.iter().find(|sheet| sheet.id == power).expect("reopened supply");
        assert_eq!(reopened_supply.pins, vec![edited]);
        std::fs::remove_dir_all(directory).expect("clean temp dir");
    }

    #[test]
    fn replace_text_and_field_table_edit_fields_atomically() {
        let mut document = SchematicDocument::demo();
        let component_id = document.data().components[0].id;
        assert_eq!(document.replace_text("10k", "22k").expect("replace value"), 1);
        assert_eq!(
            document.data().components[0]
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .expect("value")
                .value,
            "22k"
        );
        assert_eq!(document.replace_text("", "x").expect("empty query"), 0);
        assert_eq!(
            document
                .apply_field_table_edits(&[(component_id, "Footprint", "Resistor_SMD:R_0402")])
                .expect("field table edit"),
            1
        );
        assert_eq!(
            document.data().components[0]
                .properties
                .iter()
                .find(|property| property.name == "Footprint")
                .expect("footprint")
                .value,
            "Resistor_SMD:R_0402"
        );
        assert!(matches!(
            document.apply_field_table_edits(&[(component_id, "Reference", "bad ref")]),
            Err(SchematicEditError::InvalidReference)
        ));
    }

    #[test]
    fn title_block_and_page_size_update_undo_and_round_trip() {
        let mut document = SchematicDocument::empty();
        assert_eq!(document.page_size_mm(), (297.0, 210.0));
        assert!(document.title_block().title.is_empty());
        let mut block = document.title_block();
        block.paper = "A3".to_string();
        block.title = "Power".to_string();
        block.date = "2026-12-27".to_string();
        block.revision = "B".to_string();
        block.company = "KaiCad".to_string();
        assert!(document.set_title_block(&block).expect("set title block"));
        assert_eq!(document.page_size_mm(), (420.0, 297.0));
        assert_eq!(document.title_block(), block);

        let undo_len = document.undo_len();
        assert!(!document.set_title_block(&block).expect("unchanged"));
        assert_eq!(document.undo_len(), undo_len);
        let mut invalid = block.clone();
        invalid.paper = "NoSuchPaper".to_string();
        assert_eq!(
            document.set_title_block(&invalid),
            Err(SchematicEditError::InvalidPageSettings)
        );
        assert_eq!(document.title_block(), block);

        let written = kicad_parser::write_schematic(document.data()).expect("write schematic");
        assert!(written.contains("(paper \"A3\")"), "{written}");
        let reopened = SchematicDocument::from_data(
            kicad_parser::parse_schematic(&written).expect("reparse").data,
        );
        assert_eq!(reopened.title_block(), block);

        assert!(document.undo());
        assert_eq!(document.page_size_mm(), (297.0, 210.0));
        assert!(document.title_block().title.is_empty());
    }

    #[test]
    fn fields_table_columns_custom_field_edits_and_csv_cover_all_symbols() {
        let mut document = SchematicDocument::demo();
        assert_eq!(document.symbol_field_columns(), vec!["Value", "Footprint"]);
        assert_eq!(
            document
                .apply_field_table_edits(&[(document.data().components[0].id, "MPN", "RC0402-10K")])
                .expect("add custom"),
            1
        );
        assert_eq!(document.symbol_field_columns(), vec!["Value", "Footprint", "MPN"]);
        assert_eq!(
            document
                .apply_field_table_edits(&[(document.data().components[0].id, "MPN", "RC0402-22K")])
                .expect("edit custom"),
            1
        );
        assert_eq!(
            document
                .apply_field_table_edits(&[(document.data().components[0].id, "Value", "22k, 1%")])
                .expect("value with comma"),
            1
        );
        let csv = document.export_symbol_fields_csv();
        assert_eq!(csv.lines().next(), Some("Reference,Library,Value,Footprint,MPN,Sheet"));
        assert!(csv.contains("R1,Device:R,\"22k, 1%\",,RC0402-22K,Root"), "{csv}");
        assert!(document.undo());
        assert!(document.undo());
        assert!(document.undo());
        assert_eq!(document.symbol_field_columns(), vec!["Value", "Footprint"]);
    }

    #[test]
    fn selection_bounds_center_and_zoom_follow_selected_objects() {
        let mut document = SchematicDocument::demo();
        assert!(document.selection_bounds().is_none());
        assert!(!document.zoom_to_selection());
        assert!(!document.center_on_selection());
        let component_id = document.data().components[0].id;
        assert!(document.select_component(component_id));
        let bounds = document.selection_bounds().expect("component bounds");
        assert!(bounds[0] < 57.0 && bounds[2] > 57.0);
        assert!(bounds[1] < 50.0 && bounds[3] > 50.0);
        let expected_center = [(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0];
        assert!(document.zoom_to_selection());
        assert_eq!(document.view().center, Some(expected_center));
        assert!(document.view().zoom > 1.0);
        document.reset_view();
        assert_eq!(document.view().zoom, 1.0);
        assert!(document.center_on_selection());
        assert_eq!(document.view().center, Some(expected_center));
        assert_eq!(document.view().zoom, 1.0);

        assert_eq!(
            document.select_at(Point::new(35.0, 50.0), 0.5),
            Some(SchematicSelection::Wire(document.root_sheet().expect("root").wires[0].id))
        );
        let wire_bounds = document.selection_bounds().expect("wire bounds");
        assert_eq!(wire_bounds, [30.0, 50.0, 40.0, 50.0]);
        assert!(document.zoom_to_selection());
        assert_eq!(document.view().center, Some([35.0, 50.0]));
    }

    #[test]
    fn align_and_distribute_move_selected_objects_in_one_undo_step() {
        let root = Sheet {
            id: Uuid::from_u128(0x100),
            name: "Root".to_string(),
            junctions: vec![
                Junction {
                    id: Uuid::from_u128(0x101),
                    position: Point::new(10.0, 10.0),
                    ..Junction::default()
                },
                Junction {
                    id: Uuid::from_u128(0x102),
                    position: Point::new(20.0, 20.0),
                    ..Junction::default()
                },
                Junction {
                    id: Uuid::from_u128(0x103),
                    position: Point::new(30.0, 50.0),
                    ..Junction::default()
                },
            ],
            ..Sheet::default()
        };
        let mut document = SchematicDocument::from_data(SchematicData {
            sheets: vec![root],
            ..SchematicData::default()
        });
        assert!(document.select_at(Point::new(10.0, 10.0), 0.5).is_some());
        assert_eq!(
            document.align_selected(SchematicAlign::Left),
            Err(SchematicEditError::TooFewSelected { required: 2 })
        );
        assert!(document.select_at_additive(Point::new(20.0, 20.0), 0.5).is_some());
        assert_eq!(
            document.distribute_selected(SchematicDistribute::Horizontal),
            Err(SchematicEditError::TooFewSelected { required: 3 })
        );
        assert!(document.select_at_additive(Point::new(30.0, 50.0), 0.5).is_some());
        assert_eq!(document.selection_count(), 3);

        let undo_before = document.undo_len();
        assert_eq!(document.align_selected(SchematicAlign::Left), Ok(2));
        assert_eq!(document.undo_len(), undo_before + 1);
        let positions: Vec<Point> =
            document.root_sheet().expect("root").junctions.iter().map(|j| j.position).collect();
        assert_eq!(
            positions,
            [Point::new(10.0, 10.0), Point::new(10.0, 20.0), Point::new(10.0, 50.0)]
        );
        assert_eq!(document.align_selected(SchematicAlign::Left), Ok(0));
        assert_eq!(document.undo_len(), undo_before + 1);
        assert!(document.undo());

        assert!(document.select_at(Point::new(10.0, 10.0), 0.5).is_some());
        assert!(document.select_at_additive(Point::new(20.0, 20.0), 0.5).is_some());
        assert!(document.select_at_additive(Point::new(30.0, 50.0), 0.5).is_some());
        assert_eq!(document.distribute_selected(SchematicDistribute::Vertical), Ok(1));
        let positions: Vec<Point> =
            document.root_sheet().expect("root").junctions.iter().map(|j| j.position).collect();
        assert_eq!(
            positions,
            [Point::new(10.0, 10.0), Point::new(20.0, 30.0), Point::new(30.0, 50.0)]
        );
        assert_eq!(document.distribute_selected(SchematicDistribute::Vertical), Ok(0));
        assert!(document.undo());
        let y_after = document.root_sheet().expect("root").junctions[1].position.y;
        assert!((y_after - 20.0).abs() < 1e-12);
    }

    #[test]
    fn symbol_property_dialog_applies_values_and_visibility_atomically() {
        let mut document = SchematicDocument::from_data(fixture());
        let component_id = document.data().components[0].id;
        assert!(document.select_component(component_id));
        let placement_visible = |component: &Component, name: &str| {
            component
                .property_placements
                .iter()
                .find(|placement| placement.name == name)
                .map(|placement| placement.visible)
        };
        let component = &document.data().components[0];
        assert_eq!(placement_visible(component, "Reference"), Some(true));
        assert_eq!(placement_visible(component, "Value"), Some(true));
        assert_eq!(placement_visible(component, "Footprint"), Some(false));

        let undo_before = document.undo_len();
        assert_eq!(
            document.apply_selected_component_field_dialog(
                &[("Reference".to_string(), "bad ref".to_string())],
                &[("Value".to_string(), false)],
            ),
            Err(SchematicEditError::InvalidReference)
        );
        assert_eq!(document.undo_len(), undo_before);
        let component = &document.data().components[0];
        assert_eq!(component.reference_designator, "R1");
        assert_eq!(placement_visible(component, "Value"), Some(true));

        let changed = document
            .apply_selected_component_field_dialog(
                &[
                    ("Reference".to_string(), "R7".to_string()),
                    ("Value".to_string(), "22k".to_string()),
                ],
                &[
                    ("Reference".to_string(), false),
                    ("Footprint".to_string(), true),
                    ("Value".to_string(), true),
                ],
            )
            .expect("apply symbol properties");
        assert!(changed);
        assert_eq!(document.undo_len(), undo_before + 1);
        let component = &document.data().components[0];
        assert_eq!(component.reference_designator, "R7");
        assert!(component.properties.iter().any(|p| p.name == "Reference" && p.value == "R7"));
        assert!(component.properties.iter().any(|p| p.name == "Value" && p.value == "22k"));
        assert_eq!(placement_visible(component, "Reference"), Some(false));
        assert_eq!(placement_visible(component, "Footprint"), Some(true));

        assert!(
            !document
                .apply_selected_component_field_dialog(
                    &[("Value".to_string(), "22k".to_string())],
                    &[
                        ("Reference".to_string(), false),
                        ("Footprint".to_string(), true),
                        ("Value".to_string(), true),
                    ],
                )
                .expect("no-op dialog apply")
        );
        assert_eq!(document.undo_len(), undo_before + 1);
        assert_eq!(
            document.apply_selected_component_field_dialog(&[], &[("Missing".to_string(), true)],),
            Err(SchematicEditError::MissingComponentField)
        );

        assert!(document.undo());
        let component = &document.data().components[0];
        assert_eq!(component.reference_designator, "R1");
        assert_eq!(placement_visible(component, "Reference"), Some(true));
        assert_eq!(placement_visible(component, "Footprint"), Some(false));
        assert!(component.properties.iter().any(|p| p.name == "Value" && p.value == "10k"));
    }

    #[test]
    fn autoplace_selected_fields_moves_fields_in_one_undo_step() {
        let mut document = SchematicDocument::demo();
        let component_id = document.data().components[0].id;
        assert!(document.select_component(component_id));
        assert!(
            document
                .set_selected_component_field_style(
                    "Reference",
                    None,
                    Some(Point::new(0.0, 0.0)),
                    None,
                    None,
                )
                .expect("move field away")
        );
        let undo_before = document.undo_len();
        assert!(document.autoplace_selected_fields().expect("autoplace"));
        let reference = document.data().components[0]
            .property_placements
            .iter()
            .find(|placement| placement.name == "Reference")
            .expect("reference placement");
        assert_ne!(reference.position, Point::new(0.0, 0.0));
        assert_eq!(document.undo_len(), undo_before + 1);
        assert!(document.undo());
        let reverted = document.data().components[0]
            .property_placements
            .iter()
            .find(|placement| placement.name == "Reference")
            .expect("reference placement");
        assert_eq!(reverted.position, Point::new(0.0, 0.0));
    }

    #[test]
    fn component_attributes_and_increment_annotations_edit_undoably() {
        let mut document = SchematicDocument::demo();
        let component_id = document.data().components[0].id;
        assert_eq!(document.selected_component_attribute(ComponentAttribute::DoNotPopulate), None);
        assert!(document.select_component(component_id));
        assert_eq!(
            document.selected_component_attribute(ComponentAttribute::DoNotPopulate),
            Some(false)
        );
        assert_eq!(
            document
                .set_selected_components_attribute(
                    ComponentAttribute::ExcludeFromBillOfMaterials,
                    true
                )
                .expect("set attribute"),
            1
        );
        assert_eq!(
            document.selected_component_attribute(ComponentAttribute::ExcludeFromBillOfMaterials),
            Some(true)
        );
        let source = &document.data().components[0].preserved[0].source;
        assert_eq!(source, "(in_bom no)");
        assert!(document.undo());
        assert_eq!(
            document.selected_component_attribute(ComponentAttribute::ExcludeFromBillOfMaterials),
            Some(false)
        );

        assert_eq!(document.increment_annotations("R1", 2, true).expect("increment"), 1);
        assert_eq!(document.data().components[0].reference_designator, "R3");
        assert_eq!(
            document.data().components[0]
                .properties
                .iter()
                .find(|property| property.name == "Reference")
                .expect("Reference property")
                .value,
            "R3"
        );
        assert!(document.increment_annotations("invalid", 1, true).is_err());
    }

    #[test]
    fn bus_tool_and_sheet_graphics_are_undoable_and_round_trip() {
        let mut document = SchematicDocument::empty();
        assert_eq!(document.begin_bus(Point::new(0.0, 0.0)), Ok(WireClick::Started));
        assert_eq!(document.bus_click(Point::new(10.0, 0.0), true), Ok(WireClick::Continued));
        assert_eq!(document.bus_click(Point::new(10.0, 10.0), true), Ok(WireClick::Continued));
        assert_eq!(document.finish_bus().expect("finish bus"), 2);
        assert_eq!(document.root_sheet().expect("root").buses.len(), 2);
        assert_eq!(document.root_sheet().expect("root").buses[0].points[0], Point::new(0.0, 0.0));
        assert_eq!(document.root_sheet().expect("root").buses[0].points[1], Point::new(10.16, 0.0));
        let undo_before = document.undo_len();

        document.place_bus_entry(Point::new(0.0, 0.0), Point::new(2.54, -2.54)).expect("bus entry");
        document.place_sheet_text("Hello", Point::new(5.08, 5.08)).expect("text");
        document
            .place_sheet_polyline(&[
                Point::new(0.0, 0.0),
                Point::new(5.08, 0.0),
                Point::new(5.08, 5.08),
            ])
            .expect("polyline");
        document
            .place_sheet_rectangle(Point::new(0.0, 0.0), Point::new(10.16, 5.08))
            .expect("rectangle");
        document.place_sheet_circle(Point::new(15.24, 15.24), 2.54).expect("circle");
        document
            .place_sheet_arc(Point::new(0.0, 0.0), Point::new(2.54, 2.54), Point::new(5.08, 0.0))
            .expect("arc");
        assert_eq!(document.root_sheet().expect("root").bus_entries.len(), 1);
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 5);
        assert_eq!(document.undo_len(), undo_before + 6);
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 4);
        assert!(document.redo());
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 5);

        assert!(document.place_sheet_text("  ", Point::new(0.0, 0.0)).is_err());
        assert!(document.place_sheet_circle(Point::new(0.0, 0.0), 0.0).is_err());
        assert!(
            document.place_sheet_rectangle(Point::new(0.0, 0.0), Point::new(0.0, 0.0)).is_err()
        );
        assert!(document.place_sheet_polyline(&[Point::new(0.0, 0.0)]).is_err());
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 5);

        let directory = std::env::temp_dir().join(format!("kaicad-graphics-{}", Uuid::new_v4()));
        let path = directory.join("graphics.kicad_sch");
        document.save_path(&path).expect("save graphical schematic");
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&path).expect("reopen schematic");
        let root = reopened.root_sheet().expect("root").clone();
        assert_eq!(root.buses.len(), 2);
        assert_eq!(root.bus_entries.len(), 1);
        assert_eq!(root.graphics.len(), 5);
        assert!(matches!(
            &root.graphics[0],
            core::sheet::SheetGraphic::Text { text, .. } if text == "Hello"
        ));
        assert!(reopened.pending_points().is_empty());
    }

    #[test]
    fn shape_tools_select_edit_clipboard_and_text_work() {
        let mut document = SchematicDocument::empty();
        assert_eq!(document.line_click(Point::new(0.0, 0.0), true), Ok(WireClick::Started));
        assert_eq!(document.line_click(Point::new(10.0, 0.0), true), Ok(WireClick::Continued));
        assert_eq!(document.line_click(Point::new(10.0, 5.0), true), Ok(WireClick::Continued));
        assert_eq!(document.finish_line().expect("finish line"), 1);
        assert_eq!(document.tool(), SchematicTool::Line);
        let root = document.root_sheet().expect("root").clone();
        assert!(matches!(
            &root.graphics[0],
            core::sheet::SheetGraphic::Polyline { points, .. }
                if points == &vec![
                    Point::new(0.0, 0.0),
                    Point::new(10.16, 0.0),
                    Point::new(10.16, 5.08),
                ]
        ));
        let before = document.undo_len();
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 0);
        assert!(document.redo());
        assert_eq!(document.undo_len(), before);

        assert_eq!(document.rectangle_click(Point::new(20.32, 0.0), true), Ok(WireClick::Started));
        assert_eq!(document.rectangle_click(Point::new(30.48, 10.16), true), Ok(WireClick::Added));
        assert_eq!(document.tool(), SchematicTool::Rectangle);
        assert_eq!(document.circle_click(Point::new(40.64, 5.08), true), Ok(WireClick::Started));
        assert_eq!(document.circle_click(Point::new(43.18, 5.08), true), Ok(WireClick::Added));
        assert_eq!(document.tool(), SchematicTool::Circle);
        assert_eq!(document.arc_click(Point::new(0.0, 20.32), true), Ok(WireClick::Started));
        assert_eq!(document.arc_click(Point::new(10.16, 20.32), true), Ok(WireClick::Continued));
        assert_eq!(document.arc_click(Point::new(5.08, 22.86), true), Ok(WireClick::Added));
        assert_eq!(document.tool(), SchematicTool::Arc);
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 4);
        assert!(matches!(
            document.root_sheet().expect("root").graphics[1],
            core::sheet::SheetGraphic::Rectangle { .. }
        ));
        assert!(matches!(
            document.root_sheet().expect("root").graphics[2],
            core::sheet::SheetGraphic::Circle { .. }
        ));
        assert!(matches!(
            document.root_sheet().expect("root").graphics[3],
            core::sheet::SheetGraphic::Arc { .. }
        ));

        document.set_tool(SchematicTool::Select);
        let selected = document.select_at(Point::new(25.4, 0.0), 0.2);
        assert!(matches!(selected, Some(SchematicSelection::SheetGraphic(_))));
        assert!(matches!(
            document.selected_sheet_graphic(),
            Some(core::sheet::SheetGraphic::Rectangle { .. })
        ));
        assert_eq!(
            document.set_selected_sheet_graphic_style(Some(0.5), Some(true), None, None),
            Ok(true)
        );
        assert!(matches!(
            document.selected_sheet_graphic(),
            Some(core::sheet::SheetGraphic::Rectangle { width, fill, .. })
                if *width == 0.5 && *fill
        ));
        assert!(document.set_selected_sheet_graphic_style(Some(-1.0), None, None, None).is_err());
        assert!(document.set_selected_sheet_graphic_style(None, None, Some(90.0), None).is_err());
        assert_eq!(document.move_selected(Point::new(5.08, 0.0)), Ok(true));
        assert!(matches!(
            document.selected_sheet_graphic(),
            Some(core::sheet::SheetGraphic::Rectangle { start, .. })
                if start.x == 25.4
        ));
        assert_eq!(document.copy_selection().expect("copy rectangle"), 1);
        assert_eq!(document.paste_clipboard(Point::new(0.0, 10.16)).expect("paste rectangle"), 1);
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 5);
        assert!(matches!(
            document.selected_sheet_graphic(),
            Some(core::sheet::SheetGraphic::Rectangle { start, .. })
                if start.y == 10.16
        ));
        assert_eq!(document.delete_selection_set().expect("delete pasted rectangle").len(), 1);
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 4);

        let text_id = document.place_sheet_text("Note", Point::new(60.96, 20.32)).expect("text");
        document.set_tool(SchematicTool::Select);
        assert_eq!(
            document.select_at(Point::new(61.5, 20.6), 0.2),
            Some(SchematicSelection::SheetGraphic(text_id))
        );
        assert_eq!(document.set_selected_sheet_graphic_text("Renamed"), Ok(true));
        assert_eq!(
            document.set_selected_sheet_graphic_text("   "),
            Err(SchematicEditError::InvalidLabelName)
        );
        assert_eq!(
            document.set_selected_sheet_graphic_style(None, None, Some(90.0), Some(2.0)),
            Ok(true)
        );
        assert!(matches!(
            document.selected_sheet_graphic(),
            Some(core::sheet::SheetGraphic::Text { text, rotation, font_size, .. })
                if text == "Renamed" && *rotation == 90.0 && *font_size == 2.0
        ));
        assert!(document.set_selected_sheet_graphic_style(Some(1.0), None, None, None).is_err());
        assert!(document.set_selected_sheet_graphic_text("Other").is_ok());
        assert_eq!(
            document.set_selected_sheet_graphic_style(None, None, Some(0.0), Some(1.0)),
            Ok(true)
        );
        document.set_graphic_selection_filter(false, false);
        assert_eq!(document.select_at(Point::new(61.5, 20.6), 0.2), None);
        document.set_graphic_selection_filter(true, true);
        assert_eq!(
            document.select_at(Point::new(61.5, 20.6), 0.2),
            Some(SchematicSelection::SheetGraphic(text_id))
        );
        assert!(document.select_all() >= 5);
    }

    #[test]
    fn image_placement_round_trips_and_edits() {
        const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";
        let pixel_mm = 25.4 / 300.0;
        let mut document = SchematicDocument::empty();
        assert!(document.place_sheet_image(Point::new(10.0, 10.0), "", 1.0).is_err());
        assert!(document.place_sheet_image(Point::new(10.0, 10.0), PNG, 0.0).is_err());
        let id = document.place_sheet_image_centered(PNG, 1.0).expect("place image");
        let root = document.root_sheet().expect("root").clone();
        assert_eq!(root.graphics.len(), 1);
        assert!(matches!(
            &root.graphics[0],
            SheetGraphic::Image { scale, rotation, data, .. }
                if *scale == 1.0 && *rotation == 0.0 && data == PNG
        ));
        assert!(document.select_sheet_graphic(id));
        let bounds = document.selection_bounds().expect("image bounds");
        assert!((bounds[2] - bounds[0] - pixel_mm).abs() < 1e-6);
        assert!((bounds[3] - bounds[1] - pixel_mm).abs() < 1e-6);
        assert_eq!(document.set_selected_image_scale(2.0), Ok(true));
        let bounds = document.selection_bounds().expect("scaled image bounds");
        assert!((bounds[2] - bounds[0] - pixel_mm * 2.0).abs() < 1e-6);
        assert_eq!(
            document.set_selected_sheet_graphic_style(None, None, Some(90.0), None),
            Ok(true)
        );
        assert_eq!(document.move_selected(Point::new(1.27, 0.0)), Ok(true));
        let path = temp_path("image.kicad_sch");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create directory");
        document.save_path(&path).expect("save image schematic");
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&path).expect("reopen image schematic");
        let reopened_root = reopened.root_sheet().expect("reopened root");
        assert!(reopened_root.graphics.iter().any(|graphic| matches!(
            graphic,
            SheetGraphic::Image { id: stored, scale, rotation, data, .. }
                if *stored == id && *scale == 2.0 && *rotation == 90.0 && data == PNG
        )));
    }

    #[test]
    fn text_box_tool_round_trips_and_edits() {
        let mut document = SchematicDocument::empty();
        assert_eq!(
            document.text_box_click("Box", Point::new(10.16, 5.08), true),
            Ok(WireClick::Started)
        );
        assert_eq!(
            document.text_box_click("Box", Point::new(20.32, 15.24), true),
            Ok(WireClick::Added)
        );
        assert_eq!(document.tool(), SchematicTool::TextBox);
        let root = document.root_sheet().expect("root").clone();
        assert_eq!(root.graphics.len(), 1);
        let id = root.graphics[0].id();
        assert!(matches!(
            &root.graphics[0],
            SheetGraphic::TextBox { text, position, size, .. }
                if text == "Box"
                    && *position == Point::new(10.16, 5.08)
                    && *size == Point::new(10.16, 10.16)
        ));
        assert!(
            document.place_sheet_text_box("", Point::new(0.0, 0.0), Point::new(1.0, 1.0)).is_err()
        );
        assert!(
            document
                .place_sheet_text_box("Box", Point::new(1.0, 1.0), Point::new(1.0, 1.0))
                .is_err()
        );
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 1);

        document.set_tool(SchematicTool::Select);
        assert_eq!(
            document.select_at(Point::new(12.0, 7.0), 0.2),
            Some(SchematicSelection::SheetGraphic(id))
        );
        let bounds = document.selection_bounds().expect("text box bounds");
        assert!((bounds[0] - 10.16).abs() < 1e-9);
        assert!((bounds[2] - 20.32).abs() < 1e-9);
        assert_eq!(document.set_selected_sheet_graphic_text("New"), Ok(true));
        assert_eq!(
            document.set_selected_sheet_graphic_style(Some(0.4), Some(true), Some(90.0), Some(2.0)),
            Ok(true)
        );
        assert_eq!(document.move_selected(Point::new(2.54, 0.0)), Ok(true));
        let path = temp_path("text-box.kicad_sch");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create directory");
        document.save_path(&path).expect("save text box schematic");
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&path).expect("reopen text box schematic");
        let graphic = &reopened.root_sheet().expect("root").graphics[0];
        assert!(matches!(
            graphic,
            SheetGraphic::TextBox { text, position, size, rotation, width, fill, .. }
                if text == "New"
                    && (position.x - 12.7).abs() < 1e-9
                    && (size.y - 10.16).abs() < 1e-9
                    && *rotation == 90.0
                    && *width == 0.4
                    && *fill
        ));
    }

    #[test]
    fn bezier_tool_round_trips_and_edits() {
        let mut document = SchematicDocument::empty();
        assert_eq!(document.bezier_click(Point::new(0.0, 0.0), true), Ok(WireClick::Started));
        assert_eq!(document.bezier_click(Point::new(10.16, 0.0), true), Ok(WireClick::Continued));
        assert_eq!(document.bezier_click(Point::new(10.16, 10.16), true), Ok(WireClick::Continued));
        assert_eq!(document.bezier_click(Point::new(20.32, 10.16), true), Ok(WireClick::Added));
        assert_eq!(document.tool(), SchematicTool::Bezier);
        assert!(document.pending_points().is_empty());
        let root = document.root_sheet().expect("root").clone();
        assert_eq!(root.graphics.len(), 1);
        assert!(matches!(
            &root.graphics[0],
            SheetGraphic::Bezier { points, .. } if points.len() == 4
        ));
        assert!(document.place_sheet_bezier(&[Point::new(0.0, 0.0)]).is_err());
        document.set_tool(SchematicTool::Select);
        let selected = document.select_at(Point::new(10.16, 5.08), 0.3);
        assert!(matches!(selected, Some(SchematicSelection::SheetGraphic(_))));
        assert_eq!(
            document.set_selected_sheet_graphic_style(Some(0.5), Some(true), None, None),
            Ok(true)
        );
        assert!(document.set_selected_sheet_graphic_style(None, None, Some(90.0), None).is_err());
        assert_eq!(document.move_selected(Point::new(2.54, 0.0)), Ok(true));
        let path = temp_path("bezier.kicad_sch");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create directory");
        document.save_path(&path).expect("save bezier schematic");
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&path).expect("reopen bezier schematic");
        let graphic = &reopened.root_sheet().expect("root").graphics[0];
        assert!(matches!(
            graphic,
            SheetGraphic::Bezier { points, width, fill, .. }
                if points.len() == 4
                    && (points[0].x - 2.54).abs() < 1e-9
                    && *width == 0.5
                    && *fill
        ));
    }

    #[test]
    fn bus_and_bus_entry_selection_clipboard_move_filters_and_delete() {
        let mut document = SchematicDocument::empty();
        document.begin_bus(Point::new(0.0, 0.0)).expect("begin bus");
        document.bus_click(Point::new(10.16, 0.0), true).expect("bus point");
        document.finish_bus().expect("finish bus");
        document.place_bus_entry(Point::new(0.0, 0.0), Point::new(2.54, 2.54)).expect("bus entry");
        document.set_tool(SchematicTool::Select);
        let bus_id = document.root_sheet().expect("root").buses[0].id;
        assert_eq!(
            document.select_at(Point::new(8.0, 0.0), 0.2),
            Some(SchematicSelection::Bus(bus_id))
        );
        assert_eq!(document.selected_bus().map(|bus| bus.id), Some(bus_id));
        assert_eq!(document.move_selected(Point::new(0.0, 2.54)), Ok(true));
        assert_eq!(document.selected_bus().expect("bus").points[0].y, 2.54);
        assert_eq!(document.copy_selection().expect("copy bus"), 1);
        assert_eq!(document.paste_clipboard(Point::new(0.0, 5.08)).expect("paste bus"), 1);
        assert_eq!(document.root_sheet().expect("root").buses.len(), 2);
        assert_eq!(document.delete_selection_set().expect("delete pasted bus").len(), 1);
        assert_eq!(document.root_sheet().expect("root").buses.len(), 1);

        let entry_id = document.root_sheet().expect("root").bus_entries[0].id;
        assert_eq!(
            document.select_at(Point::new(1.27, 1.27), 0.2),
            Some(SchematicSelection::BusEntry(entry_id))
        );
        assert_eq!(document.selected_bus_entry().map(|entry| entry.id), Some(entry_id));
        assert_eq!(document.move_selected(Point::new(2.54, 0.0)), Ok(true));
        assert_eq!(document.selected_bus_entry().expect("entry").position.x, 2.54);
        assert_eq!(document.copy_selection().expect("copy entry"), 1);
        assert_eq!(document.paste_clipboard(Point::new(0.0, 2.54)).expect("paste entry"), 1);
        assert_eq!(document.root_sheet().expect("root").bus_entries.len(), 2);
        assert_eq!(document.delete_selection_set().expect("delete pasted entry").len(), 1);
        assert_eq!(document.root_sheet().expect("root").bus_entries.len(), 1);

        document.set_selection_filter(SelectionFilter { wires: false, ..SelectionFilter::all() });
        assert_eq!(document.select_at(Point::new(8.0, 2.54), 0.2), None);
        assert_eq!(document.select_at(Point::new(3.81, 1.27), 0.2), None);
        document.set_selection_filter(SelectionFilter::all());
        assert!(document.select_all() >= 2);
    }

    #[test]
    fn bus_alias_editor_api_validates_normalizes_preserves_and_undoes() {
        let mut document = SchematicDocument::empty();
        let preserved =
            PreservedNode { head: "color".to_string(), source: "(color 1 2 3)".to_string() };
        let alias = BusAlias {
            name: " USB ".to_string(),
            members: vec![" DP ".to_string(), "DM".to_string()],
            preserved: vec![preserved.clone()],
        };
        assert_eq!(document.set_active_bus_aliases(&[alias]), Ok(true));
        assert_eq!(document.undo_len(), 1);
        assert!(document.dirty());
        let current = document.active_bus_aliases().to_vec();
        assert_eq!(current[0].name, "USB");
        assert_eq!(current[0].members, vec!["DP", "DM"]);
        assert_eq!(current[0].preserved, vec![preserved.clone()]);
        assert_eq!(document.set_active_bus_aliases(&current), Ok(false));
        assert_eq!(document.undo_len(), 1);

        for invalid in [
            vec![BusAlias::new("", ["DP"])],
            vec![BusAlias::new("BAD NAME", ["DP"])],
            vec![BusAlias::new("BAD{NAME", ["DP"])],
            vec![BusAlias::new("USB", ["DP"]), BusAlias::new("USB", ["DM"])],
            vec![BusAlias::new("A", [" "])],
        ] {
            assert_eq!(
                document.set_active_bus_aliases(&invalid),
                Err(SchematicEditError::InvalidLabelName)
            );
        }
        assert_eq!(document.undo_len(), 1);
        assert_eq!(document.active_bus_aliases()[0].name, "USB");
        assert_eq!(document.active_bus_aliases()[0].preserved, vec![preserved]);
        assert!(document.undo());
        assert!(document.active_bus_aliases().is_empty());
    }

    #[test]
    fn unfold_bus_member_creates_entry_wire_label_and_continues_wire() {
        let mut document = SchematicDocument::empty();
        document.begin_bus(Point::new(0.0, 0.0)).expect("begin bus");
        document.bus_click(Point::new(20.32, 0.0), true).expect("bus point");
        document.finish_bus().expect("finish bus");
        document
            .place_label(Point::new(0.0, 0.0), LabelType::Local, "DATA[0..1]")
            .expect("bus label");
        let bus_id = document.root_sheet().expect("root").buses[0].id;
        assert_eq!(
            document.bus_members_for_bus(bus_id),
            Some(vec!["DATA0".to_string(), "DATA1".to_string()])
        );
        let history_before = document.undo_len();
        let target = Point::new(10.16, 5.08);
        let label_id = document.unfold_bus_member(bus_id, target, "DATA1").expect("unfold");
        assert_eq!(document.undo_len(), history_before + 1);
        assert_eq!(document.tool(), SchematicTool::Wire);
        assert_eq!(document.pending_start(), Some(target));
        assert_eq!(document.selection(), Some(SchematicSelection::Label(label_id)));
        {
            let sheet = document.root_sheet().expect("root");
            assert_eq!(sheet.bus_entries.len(), 1);
            let entry = &sheet.bus_entries[0];
            assert_eq!(entry.position, Point::new(10.16, 0.0));
            assert_eq!(entry.end(), Point::new(12.7, 2.54));
            assert_eq!(sheet.wires.len(), 1);
            assert_eq!(
                sheet.wires[0].points,
                vec![Point::new(12.7, 2.54), Point::new(10.16, 2.54), target]
            );
            let label = &sheet.labels[1];
            assert_eq!(label.id, label_id);
            assert_eq!(label.name, "DATA1");
            assert_eq!(label.label_type, LabelType::Local);
            assert_eq!(Point::new(label.position.x, label.position.y), target);
        }
        document.wire_click(Point::new(10.16, 10.16), true).expect("continue wire");
        document.finish_wire().expect("finish continued wire");
        assert_eq!(document.root_sheet().expect("root").wires.len(), 2);
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").wires.len(), 1);
        assert!(document.undo());
        {
            let sheet = document.root_sheet().expect("root");
            assert_eq!(sheet.bus_entries.len(), 0);
            assert_eq!(sheet.wires.len(), 0);
            assert_eq!(sheet.labels.len(), 1);
        }
        assert_eq!(
            document.unfold_bus_member(bus_id, Point::new(f64::NAN, 0.0), "DATA1"),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(
            document.unfold_bus_member(Uuid::new_v4(), target, "DATA1"),
            Err(SchematicEditError::MissingWire)
        );
        assert_eq!(
            document.unfold_bus_member(bus_id, target, "DATA2"),
            Err(SchematicEditError::MissingWire)
        );
        assert_eq!(
            document.unfold_bus_member(bus_id, target, ""),
            Err(SchematicEditError::InvalidLabelName)
        );
    }

    #[test]
    fn unfold_bus_member_uses_alias_members_and_keeps_erc_clean() {
        let mut document = SchematicDocument::empty();
        assert_eq!(
            document.set_active_bus_aliases(&[BusAlias::new("USB", ["DP", "DM"])]),
            Ok(true)
        );
        document.begin_bus(Point::new(0.0, 0.0)).expect("begin bus");
        document.bus_click(Point::new(20.32, 0.0), true).expect("bus point");
        document.finish_bus().expect("finish bus");
        document.place_label(Point::new(0.0, 0.0), LabelType::Local, "{USB}").expect("bus label");
        let bus_id = document.root_sheet().expect("root").buses[0].id;
        assert_eq!(
            document.bus_members_for_bus(bus_id),
            Some(vec!["DP".to_string(), "DM".to_string()])
        );
        document.unfold_bus_member(bus_id, Point::new(12.7, 5.08), "DM").expect("unfold");
        let erc = schematic::run_connectivity_erc(document.data());
        let rules: Vec<&str> =
            erc.violations.iter().map(|violation| violation.rule_id.as_str()).collect();
        assert!(!rules.contains(&"net_not_bus_member"), "{rules:?}");
        assert!(!rules.contains(&"bus_definition_conflict"), "{rules:?}");
        assert!(
            document
                .root_sheet()
                .expect("root")
                .labels
                .iter()
                .any(|label| { label.name == "DM" && label.label_type == LabelType::Local })
        );
    }

    #[test]
    fn directive_label_placement_editing_clipboard_and_visibility() {
        let mut document = SchematicDocument::empty();
        let id = document.place_directive_label(Point::new(5.0, 5.0)).expect("directive");
        assert_eq!(document.undo_len(), 1);
        assert!(document.select_directive_label(id));
        assert_eq!(document.selection(), Some(SchematicSelection::DirectiveLabel(id)));
        let label = document.selected_directive_label().expect("selected directive");
        assert_eq!(label.position, Point::new(5.08, 5.08));
        assert_eq!(label.net_class(), "");
        assert_eq!(label.component_class(), "");
        assert!(!document.set_selected_directive_classes(None, None).expect("no-op"));
        assert!(
            document
                .set_selected_directive_classes(Some(" HV "), Some(" CLASS_1 "))
                .expect("classes")
        );
        assert_eq!(document.selected_directive_label().expect("label").net_class(), "HV");
        assert_eq!(
            document.selected_directive_label().expect("label").component_class(),
            "CLASS_1"
        );
        let long = "X".repeat(LABEL_NAME_MAX_LEN + 1);
        assert_eq!(
            document.set_selected_directive_classes(Some(&long), None),
            Err(SchematicEditError::InvalidLabelName)
        );
        assert_eq!(
            document.set_selected_directive_classes(Some("bad\nclass"), None),
            Err(SchematicEditError::InvalidLabelName)
        );
        assert_eq!(document.undo_len(), 2);

        assert_eq!(document.copy_selection(), Ok(1));
        assert_eq!(document.paste_clipboard(Point::new(2.54, 0.0)), Ok(1));
        let Some(SchematicSelection::DirectiveLabel(pasted)) = document.selection() else {
            panic!("pasted directive is selected");
        };
        assert_ne!(pasted, id);
        assert_eq!(document.root_sheet().expect("root").directive_labels.len(), 2);
        let pasted_label = document.selected_directive_label().expect("pasted label");
        assert_eq!(pasted_label.position, Point::new(7.62, 5.08));
        assert_eq!(pasted_label.net_class(), "HV");
        assert_eq!(pasted_label.component_class(), "CLASS_1");

        assert!(document.select_directive_label(id));
        assert!(document.delete_selected().is_ok());
        assert_eq!(document.root_sheet().expect("root").directive_labels.len(), 1);
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").directive_labels.len(), 2);

        document.set_show_directive_labels(false);
        assert!(document.selections().is_empty());
        assert_eq!(document.select_at(Point::new(5.08, 5.08), 0.5), None);
        document.set_show_directive_labels(true);
        assert_eq!(
            document.select_at(Point::new(5.08, 5.08), 0.5),
            Some(SchematicSelection::DirectiveLabel(id))
        );
        let bounds = document.selection_bounds().expect("bounds");
        assert!(bounds[0] <= 5.08 && bounds[2] >= 5.08);
    }

    #[test]
    fn rule_area_placement_attributes_polygon_flow_and_clipboard() {
        let mut document = SchematicDocument::empty();
        let id = document
            .place_rule_area(&[
                Point::new(0.0, 0.0),
                Point::new(10.0, 0.0),
                Point::new(10.0, 10.0),
                Point::new(0.0, 0.0),
            ])
            .expect("rule area");
        let area = document.active_sheet().expect("sheet").rule_areas[0].clone();
        assert_eq!(area.id, id);
        assert_eq!(area.points.len(), 3);
        assert_eq!(area.stroke_type, "dash");
        assert!(area.in_bom && area.on_board);
        assert!(document.select_rule_area(id));
        assert_eq!(document.selected_rule_area().map(|area| area.id), Some(id));
        assert!(
            document
                .set_selected_rule_area_attributes(
                    Some(true),
                    Some(false),
                    None,
                    Some(true),
                    Some(0.3)
                )
                .expect("attributes")
        );
        let area = document.selected_rule_area().expect("selected area");
        assert!(area.exclude_from_sim);
        assert!(!area.in_bom);
        assert!(area.on_board);
        assert!(area.dnp);
        assert_eq!(area.width, 0.3);
        assert!(
            !document
                .set_selected_rule_area_attributes(
                    Some(true),
                    Some(false),
                    None,
                    Some(true),
                    Some(0.3)
                )
                .expect("no-op")
        );
        assert_eq!(
            document.set_selected_rule_area_attributes(None, None, None, None, Some(-1.0)),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(
            document.place_rule_area(&[Point::new(0.0, 0.0), Point::new(5.0, 0.0)]),
            Err(SchematicEditError::SamePoint)
        );
        assert_eq!(
            document.place_rule_area(&[
                Point::new(0.0, 0.0),
                Point::new(f64::NAN, 1.0),
                Point::new(2.0, 2.0),
            ]),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(document.copy_selection(), Ok(1));
        assert_eq!(document.paste_clipboard(Point::new(5.08, 0.0)), Ok(1));
        let Some(SchematicSelection::RuleArea(pasted)) = document.selection() else {
            panic!("pasted rule area is selected");
        };
        assert_ne!(pasted, id);
        assert_eq!(document.active_sheet().expect("sheet").rule_areas.len(), 2);
        let pasted_area = document.selected_rule_area().expect("pasted area");
        assert_eq!(pasted_area.points[0], Point::new(5.08, 0.0));
        assert_eq!(pasted_area.width, 0.3);
        assert!(pasted_area.dnp);
        assert_eq!(
            document.select_at(Point::new(15.24, 5.08), 0.1),
            Some(SchematicSelection::RuleArea(pasted))
        );

        assert!(document.select_rule_area(id));
        assert!(document.delete_selected().is_ok());
        assert_eq!(document.active_sheet().expect("sheet").rule_areas.len(), 1);

        document.set_tool(SchematicTool::RuleArea);
        assert_eq!(document.rule_area_click(Point::new(20.0, 20.0), true), Ok(WireClick::Started));
        assert_eq!(
            document.rule_area_click(Point::new(25.0, 20.0), true),
            Ok(WireClick::Continued)
        );
        assert_eq!(
            document.rule_area_click(Point::new(25.0, 25.0), true),
            Ok(WireClick::Continued)
        );
        assert_eq!(document.finish_rule_area(), Ok(1));
        assert_eq!(document.active_sheet().expect("sheet").rule_areas.len(), 2);
        assert!(document.undo());
        assert_eq!(document.active_sheet().expect("sheet").rule_areas.len(), 1);
        assert_eq!(document.select_at(Point::new(22.86, 20.32), 0.1), None);
    }

    #[test]
    fn table_tool_round_trips_edits_and_validates_shape() {
        let mut document = SchematicDocument::empty();
        let id = document.place_sheet_table(Point::new(10.16, 20.32)).expect("table");
        assert!(document.select_sheet_graphic(id));
        let graphic = document.selected_sheet_graphic().cloned().expect("selected table");
        let core::sheet::SheetGraphic::Table {
            position, column_widths, row_heights, cells, ..
        } = &graphic
        else {
            panic!("expected table");
        };
        assert_eq!(*position, Point::new(10.16, 20.32));
        assert_eq!(column_widths.len(), 2);
        assert_eq!(row_heights.len(), 2);
        assert_eq!(cells.len(), 4);

        assert_eq!(document.set_selected_table_cell(0, 0, "Part"), Ok(true));
        assert_eq!(document.set_selected_table_cell(0, 0, "Part"), Ok(false));
        assert_eq!(
            document.set_selected_table_cell(9, 9, "nope"),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(document.set_selected_table_text("Part\tValue\nR1\t10k"), Ok(true));
        assert_eq!(document.set_selected_table_text("Part\tValue\nR1\t10k"), Ok(false));
        assert_eq!(
            document.set_selected_table_text("one row only"),
            Err(SchematicEditError::InvalidPoint)
        );
        assert_eq!(
            document.set_selected_table_text("a\tb\nc"),
            Err(SchematicEditError::InvalidPoint)
        );
        let graphic = document.selected_sheet_graphic().expect("table");
        assert_eq!(graphic.table_cell(0, 1).map(|cell| cell.text.as_str()), Some("Value"));
        assert_eq!(graphic.table_cell(1, 1).map(|cell| cell.text.as_str()), Some("10k"));
        assert_eq!(graphic.table_size(), Some(Point::new(40.64, 10.16)));

        assert!(document.undo());
        let graphic = document.selected_sheet_graphic().expect("table after undo");
        assert_eq!(graphic.table_cell(1, 1).map(|cell| cell.text.as_str()), Some(""));
        assert!(document.redo());
        let graphic = document.selected_sheet_graphic().expect("table after redo");
        assert_eq!(graphic.table_cell(1, 1).map(|cell| cell.text.as_str()), Some("10k"));
    }

    #[test]
    fn sheet_page_number_overrides_numbering_and_undoes() {
        let mut document = SchematicDocument::empty();
        let root = document.root_sheet().expect("root").id;
        let first = document
            .create_sheet("First", None, Point::new(60.0, 60.0), Point::new(30.0, 20.0))
            .expect("first child");
        let second = document
            .create_sheet_under(
                root,
                "Second",
                None,
                Point::new(100.0, 60.0),
                Point::new(30.0, 20.0),
            )
            .expect("second child");
        let pages = document.sheet_pages();
        assert_eq!(pages.get(&root), Some(&1));
        assert_eq!(pages.get(&first), Some(&2));
        assert_eq!(pages.get(&second), Some(&3));

        assert_eq!(document.set_sheet_page_number(first, Some(7)), Ok(true));
        assert_eq!(document.set_sheet_page_number(first, Some(7)), Ok(false));
        assert_eq!(
            document.set_sheet_page_number(first, Some(0)),
            Err(SchematicEditError::InvalidSheet)
        );
        let pages = document.sheet_pages();
        assert_eq!(pages.get(&root), Some(&1));
        assert_eq!(pages.get(&first), Some(&7));
        assert_eq!(pages.get(&second), Some(&8));
        assert!(document.undo());
        assert_eq!(document.sheet_pages().get(&first), Some(&2));
        assert!(document.redo());
        assert_eq!(document.sheet_pages().get(&first), Some(&7));
        assert_eq!(document.set_sheet_page_number(first, None), Ok(true));
        let pages = document.sheet_pages();
        assert_eq!(pages.get(&first), Some(&2));
        assert_eq!(pages.get(&second), Some(&3));
        assert_eq!(
            document.set_sheet_page_number(Uuid::nil(), Some(4)),
            Err(SchematicEditError::InvalidSheet)
        );
    }

    #[test]
    fn sheet_navigation_steps_without_wrapping() {
        let mut document = SchematicDocument::empty();
        let child = document
            .create_sheet("Child", None, Point::new(60.0, 60.0), Point::new(30.0, 20.0))
            .expect("child sheet");
        let root = document.root_sheet().expect("root").id;
        assert!(!document.navigate_previous_sheet());
        assert!(document.navigate_next_sheet());
        assert_eq!(document.active_sheet_id(), Some(child));
        assert!(!document.navigate_next_sheet());
        assert!(document.navigate_previous_sheet());
        assert_eq!(document.active_sheet_id(), Some(root));
    }

    #[test]
    fn groups_expand_click_selection_and_ungroup() {
        let mut document = SchematicDocument::empty();
        let first = document.place_sheet_table(Point::new(10.16, 20.32)).expect("first table");
        let second = document.place_sheet_table(Point::new(60.96, 20.32)).expect("second table");
        document.selections =
            vec![SchematicSelection::SheetGraphic(first), SchematicSelection::SheetGraphic(second)];
        let group = document.group_selected().expect("group");
        assert_eq!(document.root_sheet().expect("root").groups.len(), 1);
        assert_eq!(document.root_sheet().expect("root").groups[0].id, group);
        assert_eq!(document.undo_len(), 3);
        let hit = document.select_at(Point::new(12.0, 22.0), 0.5).expect("hit");
        assert_eq!(hit, SchematicSelection::SheetGraphic(first));
        assert_eq!(document.selections.len(), 2);
        assert_eq!(document.ungroup_selected().expect("ungroup"), 1);
        assert!(document.root_sheet().expect("root").groups.is_empty());
        document.selections.clear();
        let hit = document.select_at(Point::new(12.0, 22.0), 0.5).expect("hit");
        assert_eq!(hit, SchematicSelection::SheetGraphic(first));
        assert_eq!(document.selections.len(), 1);
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").groups.len(), 1);
    }

    #[test]
    fn object_array_makes_fresh_copies_in_one_undo_step() {
        let mut document = SchematicDocument::empty();
        let table = document.place_sheet_table(Point::new(10.16, 20.32)).expect("table");
        assert!(document.select_sheet_graphic(table));
        assert_eq!(document.create_array(2, 2, 50.0, 25.0).expect("array"), 4);
        let root = document.root_sheet().expect("root");
        assert_eq!(root.graphics.len(), 4);
        let ids: BTreeSet<Uuid> = root.graphics.iter().map(|graphic| graphic.id()).collect();
        assert_eq!(ids.len(), 4);
        assert!(ids.contains(&table));
        assert_eq!(document.create_array(0, 2, 10.0, 10.0), Err(SchematicEditError::InvalidPoint));
        let undo_before = document.undo_len();
        assert!(document.undo());
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 1);
        assert_eq!(document.undo_len(), undo_before - 1);
        assert!(document.redo());
        assert_eq!(document.root_sheet().expect("root").graphics.len(), 4);
    }

    #[test]
    fn regroup_units_keeps_shared_reference() {
        let mut data = SchematicDocument::demo().data().clone();
        let template = data.components[0].clone();
        data.components = vec![
            annotation_component(&template, 1, "U5", Point::new(20.0, 20.0), 1),
            annotation_component(&template, 2, "U5", Point::new(40.0, 20.0), 2),
        ];
        data.sheets[0].components = data.components.iter().map(|component| component.id).collect();
        let mut document = SchematicDocument::from_data(data);
        assert_eq!(
            document
                .annotate_with_options(AnnotationOptions {
                    mode: AnnotationMode::ResetExisting,
                    regroup_units: true,
                    ..Default::default()
                })
                .expect("regroup annotate"),
            2
        );
        let references: Vec<&str> = document
            .data()
            .components
            .iter()
            .map(|component| component.reference_designator.as_str())
            .collect();
        assert_eq!(references, ["U1", "U1"]);
    }

    #[test]
    fn top_level_sheet_is_created_under_root() {
        let mut document = SchematicDocument::empty();
        let child = document
            .create_sheet("Child", None, Point::new(10.0, 10.0), Point::new(30.0, 20.0))
            .expect("child");
        assert!(document.set_active_sheet(child));
        let top = document
            .create_top_level_sheet(
                "Power",
                Some("power.kicad_sch"),
                Point::new(60.0, 10.0),
                Point::new(30.0, 20.0),
            )
            .expect("top-level sheet");
        let sheet = document.root_sheet().expect("root");
        assert!(sheet.children.contains(&child));
        assert!(sheet.children.contains(&top));
        let created = document.data().sheets.iter().find(|sheet| sheet.id == top).expect("sheet");
        assert_eq!(created.parent, Some(sheet.id));
        assert_eq!(created.file_name, "power.kicad_sch");
    }

    #[test]
    fn reused_sheet_annotation_round_trips_per_instance_references() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-reused-annotation-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let root = directory.join("root.kicad_sch");
        std::fs::write(
            &root,
            r#"(kicad_sch (version 20260306) (generator eeschema)
  (uuid "10000000-0000-0000-0000-000000000020")
  (lib_symbols (symbol "Device:R" (property "Reference" "R")))
  (sheet (at 50 50) (size 25 25)
    (property "Sheetname" "First" (at 50 50 0))
    (property "Sheetfile" "channel.kicad_sch" (at 50 75 0))
    (instances (project "demo" (path "/10000000-0000-0000-0000-000000000020" (page "2"))))
    (uuid "20000000-0000-0000-0000-000000000021"))
  (sheet (at 100 50) (size 25 25)
    (property "Sheetname" "Second" (at 100 50 0))
    (property "Sheetfile" "channel.kicad_sch" (at 100 75 0))
    (instances (project "demo" (path "/10000000-0000-0000-0000-000000000020" (page "3"))))
    (uuid "20000000-0000-0000-0000-000000000022"))
  (sheet_instances (path "/" (page "1")))
)"#,
        )
        .expect("write root");
        std::fs::write(
            directory.join("channel.kicad_sch"),
            r#"(kicad_sch (version 20260306) (generator eeschema)
  (uuid "30000000-0000-0000-0000-000000000023")
  (lib_symbols (symbol "Device:R" (property "Reference" "R")))
  (symbol (lib_id "Device:R") (at 5 5 0) (unit 1)
    (property "Reference" "R?" (at 5 5 0) (effects (font (size 1.27 1.27))))
    (property "Value" "1k" (at 5 5 0))
    (uuid "30000000-0000-0000-0000-000000000024"))
)"#,
        )
        .expect("write channel");
        let mut document = SchematicDocument::empty();
        document.open_path(&root).expect("open hierarchy");
        assert_eq!(document.data().components.len(), 2);
        let options = AnnotationOptions {
            mode: AnnotationMode::ResetExisting,
            numbering: AnnotationNumbering::FirstFreeAfterStart,
            ..AnnotationOptions::default()
        };
        assert_eq!(document.annotate_with_options(options).expect("annotate"), 2);
        let references: Vec<&str> = document
            .data()
            .components
            .iter()
            .map(|component| component.reference_designator.as_str())
            .collect();
        assert_eq!(references, ["R1", "R2"]);
        for component in &document.data().components {
            let path = document.component_instance_path(component.id).expect("instance path");
            assert_eq!(
                component.instance_reference(&path),
                Some(component.reference_designator.as_str())
            );
        }
        document.save_path(&root).expect("save hierarchy");
        let written =
            std::fs::read_to_string(directory.join("channel.kicad_sch")).expect("read child");
        assert!(
            written.contains(
                "(path \"/10000000-0000-0000-0000-000000000020/20000000-0000-0000-0000-000000000021\" (reference \"R1\")"
            ),
            "{written}"
        );
        assert!(
            written.contains(
                "(path \"/10000000-0000-0000-0000-000000000020/20000000-0000-0000-0000-000000000022\" (reference \"R2\")"
            ),
            "{written}"
        );
        let mut reopened = SchematicDocument::empty();
        reopened.open_path(&root).expect("reopen hierarchy");
        let references: Vec<&str> = reopened
            .data()
            .components
            .iter()
            .map(|component| component.reference_designator.as_str())
            .collect();
        assert_eq!(references, ["R1", "R2"]);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn dragging_a_selected_pin_moves_its_symbol() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kicad-parser/tests/fixtures/compat.kicad_sch");
        let data = crate::document::load_schematic(fixture).expect("fixture loads").data;
        let mut document = SchematicDocument::from_data(data);
        let component_id = document.data().components[0].id;
        document.selections = vec![SchematicSelection::Pin(component_id, 0)];
        let before = document.data().components[0].placement.position;
        assert!(document.drag_selected(Point::new(1.27, 0.0)).expect("pin drag"));
        let after = document.data().components[0].placement.position;
        assert!((after.x - (before.x + 1.27)).abs() < 1e-6);
        assert!((after.y - before.y).abs() < 1e-6);
    }

    #[test]
    fn drag_net_collision_report_marks_overlapping_pins() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kicad-parser/tests/fixtures/compat.kicad_sch");
        let mut data = crate::document::load_schematic(fixture).expect("fixture loads").data;
        let template = data.components[0].clone();
        let r1_id = template.id;
        let delta = Point::new(10.0, 0.0);
        let symbol = resolve_schematic_symbol(&data, &template).expect("symbol");
        let pin_one = template.placement.pin_connection(&symbol.pins[0]).expect("pin one");
        let pin_two = template.placement.pin_connection(&symbol.pins[1]).expect("pin two");
        let mut cloned = template.clone();
        cloned.id = Uuid::new_v5(&template.id, b"drag-collision-second");
        cloned.reference_designator = "R2".to_string();
        cloned.placement.position = Point::new(
            template.placement.position.x + delta.x,
            template.placement.position.y + delta.y,
        );
        data.components.push(cloned);
        let sheet = &mut data.sheets[0];
        sheet.components.push(Uuid::new_v5(&template.id, b"drag-collision-second"));
        sheet.labels.push(core::sheet::Label {
            id: Uuid::new_v5(&r1_id, b"drag-label-a"),
            name: "A".to_string(),
            label_type: core::sheet::LabelType::Local,
            position: core::sheet::LabelPosition { x: pin_one.x, y: pin_one.y, rotation: 0.0 },
            preserved: Vec::new(),
        });
        sheet.labels.push(core::sheet::Label {
            id: Uuid::new_v5(&r1_id, b"drag-label-b"),
            name: "B".to_string(),
            label_type: core::sheet::LabelType::Local,
            position: core::sheet::LabelPosition {
                x: pin_two.x + delta.x,
                y: pin_two.y + delta.y,
                rotation: 0.0,
            },
            preserved: Vec::new(),
        });
        let mut document = SchematicDocument::from_data(data);
        document.selections = vec![SchematicSelection::Component(r1_id)];
        let report = document.drag_net_collision_report(delta);
        assert!(!report.collisions.is_empty(), "expected a collision marker: {report:?}");
    }
}
