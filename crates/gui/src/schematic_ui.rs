//! KiCad 10.99 Schematic Editor actions, toolbar order and original bitmap assets.
//!
//! The models follow `SCH_EDIT_TOOLBAR_SETTINGS::DefaultToolbarConfig` in
//! `eeschema/toolbars_sch_editor.cpp` at upstream commit `d38a98fc41`. Labels,
//! tooltips, icons and native shortcuts come from `common/tool/actions.cpp` and
//! `eeschema/tools/sch_actions.cpp`. Shortcut text uses the non-macOS defaults.
//!
//! [`ActionMetadata::native_shortcut`] preserves the upstream shortcut even for
//! an unimplemented command. UI dispatch must use
//! [`ActionMetadata::active_shortcut`], which is `None` unless this port supports
//! the action. Artwork is CC-BY-SA-4.0; see `assets/schematic/NOTICE.md`.

use eframe::egui::{self, Response, TextureHandle, TextureOptions, Ui, Vec2};

/// Native toolbar bitmap edge length in device-independent points.
pub(crate) const BITMAP_SIZE: f32 = 24.0;
/// Padding on each side of a toolbar bitmap in device-independent points.
pub(crate) const BUTTON_PADDING: f32 = 4.0;
/// Total bitmap button edge length in device-independent points.
#[allow(dead_code)]
pub(crate) const BUTTON_SIZE: f32 = BITMAP_SIZE + BUTTON_PADDING * 2.0;

macro_rules! define_schematic_icons {
    ($($variant:ident => $stem:literal),+ $(,)?) => {
        /// An original KiCad dark-theme 24 px PNG embedded by this module.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(usize)]
        pub(crate) enum SchematicIcon {
            $($variant),+
        }

        impl SchematicIcon {
            pub(crate) const ALL: &[Self] = &[$(Self::$variant),+];

            /// File name below `assets/schematic/`.
            pub(crate) const fn file_name(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!($stem, "_dark_24.png")),+
                }
            }

            const fn index(self) -> usize {
                self as usize
            }

            fn png(self) -> &'static [u8] {
                match self {
                    $(Self::$variant => include_bytes!(concat!(
                        "../assets/schematic/",
                        $stem,
                        "_dark_24.png"
                    ))),+
                }
            }
        }
    };
}

define_schematic_icons! {
    NewGeneric => "new_generic",
    DirectoryOpen => "directory_open",
    Save => "save",
    OptionsSchematic => "options_schematic",
    SheetSet => "sheetset",
    Print => "print_button",
    Plot => "plot",
    Paste => "paste",
    Undo => "undo",
    Redo => "redo",
    Find => "find",
    FindReplace => "find_replace",
    Refresh => "refresh",
    ZoomIn => "zoom_in",
    ZoomOut => "zoom_out",
    ZoomFitInPage => "zoom_fit_in_page",
    ZoomFitToObjects => "zoom_fit_to_objects",
    ZoomArea => "zoom_area",
    Left => "left",
    Up => "up",
    Right => "right",
    RotateCcw => "rotate_ccw",
    RotateCw => "rotate_cw",
    MirrorVertical => "mirror_v",
    MirrorHorizontal => "mirror_h",
    Group => "group",
    Ungroup => "group_ungroup",
    SymbolEditor => "libedit",
    LibraryBrowser => "library_browser",
    FootprintEditor => "module_editor",
    Annotate => "annotate",
    Erc => "erc",
    Simulator => "simulator",
    AssignFootprints => "icon_cvpcb_24",
    Spreadsheet => "spreadsheet",
    BillOfMaterials => "post_bom",
    PcbEditor => "icon_pcbnew_24",
    Grid => "grid",
    GridOverride => "grid_override",
    UnitInch => "unit_inch",
    UnitMil => "unit_mil",
    UnitMillimeter => "unit_mm",
    CursorShape => "cursor_shape",
    CursorFullscreen => "cursor_fullscreen",
    CursorFullscreen45 => "cursor_fullscreen45",
    HiddenPin => "hidden_pin",
    LinesAny => "lines_any",
    Lines90 => "lines90",
    Lines45 => "hv45mode",
    HierarchyNavigator => "hierarchy_nav",
    Tools => "tools",
    Cursor => "cursor",
    Lasso => "lasso",
    NetHighlight => "net_highlight_schematic",
    AddComponent => "add_component",
    AddPower => "add_power",
    AddLine => "add_line",
    AddBus => "add_bus",
    AddLineToBus => "add_line2bus",
    NoConnect => "noconn",
    AddJunction => "add_junction",
    AddLabel => "add_label",
    AddClassFlag => "add_class_flag",
    AddGlobalLabel => "add_glabel",
    AddHierarchicalLabel => "add_hierarchical_label",
    AddKeepoutArea => "add_keepout_area",
    AddHierarchicalSubsheet => "add_hierarchical_subsheet",
    AddHierarchicalPin => "add_hierar_pin",
    ImportHierarchicalLabel => "import_hierarchical_label",
    Text => "text",
    AddTextBox => "add_textbox",
    Table => "table",
    AddRectangle => "add_rectangle",
    AddCircle => "add_circle",
    AddEllipse => "add_ellipse",
    AddArcCenter => "add_arc_center",
    AddArcStartEndMid => "add_arc_start_end_mid",
    AddArcStartEndCenter => "add_arc_start_end_center",
    AddArcTangent => "add_arc_tangent",
    AddArcStartDirectionEnd => "add_arc_start_dir_end",
    AddEllipseArc => "add_ellipse_arc",
    AddBezier => "add_bezier",
    AddGraphicalPolygon => "add_graphical_polygon",
    AddGraphicalSegments => "add_graphical_segments",
    Image => "image",
    InteractiveDelete => "delete_cursor",
    EditValue => "edit_comp_value",
    Finish => "checked_ok",
}

/// Native presentation and first-port availability for one schematic action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActionMetadata {
    /// Exact untranslated KiCad `FriendlyName` string.
    pub(crate) label: &'static str,
    /// Exact untranslated KiCad tooltip, when the native action defines one.
    pub(crate) native_tooltip: Option<&'static str>,
    /// Native non-macOS default shortcut, including for unsupported actions.
    pub(crate) native_shortcut: Option<&'static str>,
    /// Original dark 24 px toolbar asset.
    pub(crate) icon: SchematicIcon,
    /// Whether the existing standalone `.kicad_sch` editor implements this action.
    pub(crate) supported: bool,
}

impl ActionMetadata {
    /// Shortcut that may be dispatched without invoking an unsupported command.
    pub(crate) const fn active_shortcut(self) -> Option<&'static str> {
        if self.supported { self.native_shortcut } else { None }
    }

    /// Native label/tooltip with only an implemented shortcut advertised.
    pub(crate) fn tooltip(self) -> String {
        let mut text = self.label.to_string();
        if let Some(shortcut) = self.active_shortcut() {
            text.push_str(&format!(" [{shortcut}]"));
        }
        if let Some(tooltip) = self.native_tooltip {
            text.push('\n');
            text.push_str(tooltip);
        }
        if !self.supported {
            text.push_str("\nNot implemented in KaiCad");
        }
        text
    }
}

macro_rules! define_schematic_actions {
    ($($variant:ident => ($label:literal, $tooltip:expr, $shortcut:expr, $icon:ident, $supported:literal)),+ $(,)?) => {
        /// Stable action identifiers for native toolbar entries and enabled edit operations.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[allow(dead_code)]
        pub(crate) enum SchematicAction {
            $($variant),+
        }

        #[allow(dead_code)]
        impl SchematicAction {
            pub(crate) const ALL: &[Self] = &[$(Self::$variant),+];

            pub(crate) const fn metadata(self) -> ActionMetadata {
                match self {
                    $(Self::$variant => ActionMetadata {
                        label: $label,
                        native_tooltip: $tooltip,
                        native_shortcut: $shortcut,
                        icon: SchematicIcon::$icon,
                        supported: $supported,
                    }),+
                }
            }

            pub(crate) fn tooltip(self) -> String {
                self.metadata().tooltip()
            }
        }
    };
}

define_schematic_actions! {
    // Top main toolbar, in native order.
    New => ("New...", Some("Create a new document in the editor"), Some("Ctrl+N"), NewGeneric, true),
    Open => ("Open...", Some("Open existing document"), Some("Ctrl+O"), DirectoryOpen, true),
    Save => ("Save", Some("Save changes"), Some("Ctrl+S"), Save, true),
    SchematicSetup => ("Schematic Setup...", Some("Edit schematic setup including annotation styles and electrical rules"), None, OptionsSchematic, true),
    PageSettings => ("Page Settings...", Some("Settings for paper size and title block info"), None, SheetSet, true),
    Print => ("Print...", None, Some("Ctrl+P"), Print, false),
    Plot => ("Plot...", None, None, Plot, false),
    Paste => ("Paste", Some("Paste item(s) from clipboard"), Some("Ctrl+V"), Paste, true),
    Undo => ("Undo", None, Some("Ctrl+Z"), Undo, true),
    Redo => ("Redo", None, Some("Ctrl+Y"), Redo, true),
    Find => ("Find", None, Some("Ctrl+F"), Find, true),
    FindAndReplace => ("Find and Replace", None, Some("Ctrl+Alt+F"), FindReplace, true),
    Refresh => ("Refresh", None, Some("F5"), Refresh, true),
    ZoomIn => ("Zoom In at Cursor", None, Some("F1"), ZoomIn, true),
    ZoomOut => ("Zoom Out at Cursor", None, Some("F2"), ZoomOut, true),
    ZoomToFit => ("Zoom to Fit", Some("Zoom to worksheet area if exists or edited object"), Some("Home"), ZoomFitInPage, true),
    ZoomToAllObjects => ("Zoom to All Objects", Some("Zoom to all objects on screen"), Some("Ctrl+Home"), ZoomFitToObjects, true),
    ZoomToSelectionArea => ("Zoom to Selection Area", Some("Zoom to an area selection created by a mouse drag"), Some("Ctrl+F5"), ZoomArea, false),
    NavigateBack => ("Navigate Back", Some("Move backward in sheet navigation history"), Some("Alt+Left"), Left, true),
    NavigateUp => ("Navigate Up", Some("Navigate up one sheet in the hierarchy"), Some("Alt+Up"), Up, true),
    NavigateForward => ("Navigate Forward", Some("Move forward in sheet navigation history"), Some("Alt+Right"), Right, true),
    RotateCounterclockwise => ("Rotate Counterclockwise", None, Some("R"), RotateCcw, true),
    RotateClockwise => ("Rotate Clockwise", None, Some("Shift+R"), RotateCw, true),
    MirrorVertically => ("Mirror Vertically", Some("Flips selected item(s) from top to bottom"), Some("Y"), MirrorVertical, true),
    MirrorHorizontally => ("Mirror Horizontally", Some("Flips selected item(s) from left to right"), Some("X"), MirrorHorizontal, true),
    GroupItems => ("Group Items", Some("Group the selected items so that they are treated as a single item"), None, Group, false),
    UngroupItems => ("Ungroup Items", Some("Ungroup any selected groups"), None, Ungroup, false),
    SymbolEditor => ("Symbol Editor", Some("Create, delete and edit schematic symbols"), None, SymbolEditor, false),
    SymbolLibraryBrowser => ("Symbol Library Browser", None, None, LibraryBrowser, true),
    FootprintEditor => ("Footprint Editor", Some("Create, delete and edit board footprints"), None, FootprintEditor, false),
    AnnotateSchematic => ("Annotate Schematic...", Some("Fill in schematic symbol reference designators"), None, Annotate, true),
    ElectricalRulesChecker => ("Electrical Rules Checker", Some("Show the electrical rules checker window"), None, Erc, true),
    Simulator => ("Simulator", Some("Show simulation window for running SPICE or IBIS simulations."), None, Simulator, false),
    AssignFootprints => ("Assign Footprints...", Some("Run footprint assignment tool"), None, AssignFootprints, false),
    BulkEditSymbolFields => ("Bulk Edit Symbol Fields...", Some("Edit a table of fields from all symbols in the schematic"), None, Spreadsheet, true),
    GenerateBillOfMaterials => ("Generate Bill of Materials...", Some("Generate a bill of materials for the current schematic"), None, BillOfMaterials, true),
    SwitchToPcbEditor => ("Switch to PCB Editor", Some("Open PCB in board editor"), None, PcbEditor, true),

    // Left toolbar, in native order.
    ShowGrid => ("Show Grid", Some("Display background grid in the edit window"), None, Grid, true),
    GridOverrides => ("Grid Overrides", Some("Enables item-specific grids that override the current grid"), Some("Ctrl+Shift+G"), GridOverride, false),
    Inches => ("Inches", None, None, UnitInch, false),
    Mils => ("Mils", None, None, UnitMil, true),
    Millimeters => ("Millimeters", None, None, UnitMillimeter, true),
    SmallCrosshairs => ("Small crosshairs", Some("Use small crosshairs aligned at 0 and 90 degrees"), None, CursorShape, false),
    FullWindowCrosshairs => ("Full-Window Crosshairs", Some("Display full-window crosshairs aligned at 0 and 90 degrees"), None, CursorFullscreen, false),
    Crosshairs45 => ("45 Degree Crosshairs", Some("Display full-window crosshairs aligned at 45 and 135 degrees"), None, CursorFullscreen45, false),
    ShowHiddenPins => ("Show Hidden Pins", None, None, HiddenPin, true),
    LineModeFree => ("Line Mode for Wires and Buses", Some("Draw and drag at any angle"), None, LinesAny, true),
    LineMode90 => ("Line Mode for Wires and Buses", Some("Constrain drawing and dragging to horizontal or vertical motions"), None, Lines90, true),
    LineMode45 => ("Line Mode for Wires and Buses", Some("Constrain drawing and dragging to horizontal, vertical, or 45-degree angle motions"), None, Lines45, true),
    AnnotateAutomatically => ("Annotate Automatically", Some("Toggle automatic annotation of new symbols"), None, Annotate, false),
    HierarchyNavigator => ("Hierarchy Navigator", Some("Show/hide the schematic sheet hierarchy navigator"), Some("Ctrl+H"), HierarchyNavigator, true),
    Properties => ("Properties", Some("Show/hide the properties manager"), None, Tools, true),

    // Right toolbar, in native order.
    RectangleSelection => ("Rectangle", Some("Set selection mode to use rectangle"), None, Cursor, true),
    LassoSelection => ("Lasso", Some("Set selection mode to use polygon lasso"), None, Lasso, true),
    HighlightNets => ("Highlight Nets", Some("Highlight wires and pins of a net"), None, NetHighlight, true),
    PlaceSymbols => ("Place Symbols", None, Some("A"), AddComponent, true),
    PlacePowerSymbols => ("Place Power Symbols", None, Some("P"), AddPower, true),
    DrawWires => ("Draw Wires", None, Some("W"), AddLine, true),
    DrawBuses => ("Draw Buses", None, Some("B"), AddBus, true),
    PlaceWireToBusEntries => ("Place Wire to Bus Entries", None, Some("Z"), AddLineToBus, true),
    PlaceNoConnectFlags => ("Place/Remove No Connect Flags", None, Some("Q"), NoConnect, true),
    PlaceJunctions => ("Place Junctions", None, Some("J"), AddJunction, true),
    PlaceNetLabels => ("Place Net Labels", None, Some("L"), AddLabel, true),
    PlaceDirectiveLabels => ("Place Directive Labels", None, None, AddClassFlag, true),
    PlaceGlobalLabels => ("Place Global Labels", None, Some("Ctrl+L"), AddGlobalLabel, true),
    PlaceHierarchicalLabels => ("Place Hierarchical Labels", None, Some("H"), AddHierarchicalLabel, true),
    DrawRuleAreas => ("Draw Rule Areas", None, None, AddKeepoutArea, true),
    DrawHierarchicalSheets => ("Draw Hierarchical Sheets", None, Some("S"), AddHierarchicalSubsheet, true),
    PlacePinsFromSheet => ("Place Pins from Sheet", Some("Add sheet pins from existing hierarchical labels found on that sheet"), None, AddHierarchicalPin, true),
    SyncAllSheetPins => ("Sync All Sheet Pins...", Some("Synchronize all sheet pins and hierarchical labels"), None, ImportHierarchicalLabel, true),
    DrawText => ("Draw Text", None, Some("T"), Text, true),
    DrawTextBoxes => ("Draw Text Boxes", None, None, AddTextBox, true),
    DrawTables => ("Draw Tables", None, None, Table, false),
    DrawRectangles => ("Draw Rectangles", None, None, AddRectangle, true),
    DrawCircles => ("Draw Circles", None, None, AddCircle, true),
    DrawEllipses => ("Draw Ellipses", None, None, AddEllipse, false),
    DrawArcCenterStartEnd => ("Draw Arc: Center, Start, End", Some("Draw arcs by clicking the center, the start point, then the end point"), None, AddArcCenter, false),
    DrawArcStartEndMidpoint => ("Draw Arc: Start, End, Midpoint", Some("Draw arcs by clicking the start point, the end point, then a point on the arc"), None, AddArcStartEndMid, true),
    DrawArcStartEndCenter => ("Draw Arc: Start, End, Center", Some("Draw arcs by clicking the start point, the end point, then the center"), None, AddArcStartEndCenter, false),
    DrawArcTangent => ("Draw Arc: Tangent", Some("Draw arcs tangent to the previous arc or to the line or arc ending at the start point"), None, AddArcTangent, false),
    DrawArcStartDirectionEnd => ("Draw Arc: Start, Direction, End", Some("Draw arcs by clicking the start point, a point giving the start direction, then the end point"), None, AddArcStartDirectionEnd, false),
    DrawEllipticalArcs => ("Draw Elliptical Arcs", None, None, AddEllipseArc, false),
    DrawBezierCurve => ("Draw Bezier Curve", None, None, AddBezier, true),
    DrawPolygons => ("Draw Polygons", None, None, AddGraphicalPolygon, false),
    DrawLines => ("Draw Lines", None, Some("I"), AddGraphicalSegments, true),
    PlaceImages => ("Place Images", None, None, Image, true),
    InteractiveDeleteTool => ("Interactive Delete Tool", Some("Delete clicked items"), None, InteractiveDelete, true),

    // Existing native operations needed for correct non-toolbar shortcuts.
    EditValue => ("Edit Value...", None, Some("V"), EditValue, true),
    EditProperties => ("Properties...", None, Some("E"), Tools, true),
    EditReference => ("Edit Reference Designator...", None, Some("U"), EditValue, true),
    EditFootprint => ("Edit Footprint...", None, Some("F"), EditValue, true),
    AutoplaceFields => ("Autoplace Fields", Some("Runs the automatic placement algorithm on the symbol's (or sheet's) fields"), Some("O"), Tools, true),
    ToggleUnits => ("Switch units", Some("Switch between imperial and metric units"), Some("Ctrl+U"), UnitMillimeter, true),
    ResetLocalCoordinates => ("Reset Local Coordinates", None, Some("Space"), Cursor, true),
    HighlightNet => ("Highlight Net", Some("Highlight net under cursor"), Some("`"), NetHighlight, true),
    ClearHighlight => ("Clear Net Highlighting", Some("Clear any existing net highlighting"), Some("~"), NetHighlight, true),
    LeaveSheet => ("Leave Sheet", Some("Display the parent sheet in the schematic editor"), Some("Alt+Backspace"), Up, true),
    PreviousSheet => ("Previous Sheet", Some("Move to previous sheet by number"), Some("PgUp"), Left, true),
    NextSheet => ("Next Sheet", Some("Move to next sheet by number"), Some("PgDn"), Right, true),
    FindNext => ("Find Next", None, Some("F3"), Find, true),
    FindPrevious => ("Find Previous", None, Some("Shift+F3"), Find, true),
    CenterOnCursor => ("Center on Cursor", None, Some("F4"), Cursor, true),
    GridNext => ("Switch to Next Grid", None, Some("N"), Grid, true),
    GridPrev => ("Switch to Previous Grid", None, Some("Shift+N"), Grid, true),
    Move => ("Move", None, Some("M"), Tools, true),
    Drag => ("Drag", Some("Move items while keeping their connections"), Some("G"), Tools, true),
    Finish => ("Finish", Some("Finish current tool"), Some("End"), Finish, true),
}

/// A native mutually exclusive or popup toolbar action group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ToolbarGroup {
    pub(crate) label: &'static str,
    pub(crate) actions: &'static [SchematicAction],
}

/// Non-bitmap controls interleaved with the native top toolbar actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolbarControl {
    CurrentVariant,
    IpcScripting,
    OverrideLocks,
}

impl ToolbarControl {
    /// These project/plugin/locking controls are not implemented in the first port.
    #[allow(dead_code)]
    pub(crate) const fn is_supported(self) -> bool {
        false
    }
}

/// Ordered toolbar model item. Groups remain intact rather than being flattened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolbarEntry {
    Action(SchematicAction),
    Separator,
    Group(ToolbarGroup),
    Control(ToolbarControl),
}

use SchematicAction as A;
use ToolbarEntry::{Action, Control, Group, Separator};

/// Standalone Schematic Editor `TOP_MAIN` default toolbar.
pub(crate) const TOP_TOOLBAR: &[ToolbarEntry] = &[
    Action(A::New),
    Action(A::Open),
    Action(A::Save),
    Separator,
    Action(A::SchematicSetup),
    Separator,
    Action(A::PageSettings),
    Action(A::Print),
    Action(A::Plot),
    Separator,
    Action(A::Paste),
    Separator,
    Action(A::Undo),
    Action(A::Redo),
    Separator,
    Action(A::Find),
    Action(A::FindAndReplace),
    Separator,
    Action(A::Refresh),
    Action(A::ZoomIn),
    Action(A::ZoomOut),
    Action(A::ZoomToFit),
    Action(A::ZoomToAllObjects),
    Action(A::ZoomToSelectionArea),
    Separator,
    Action(A::NavigateBack),
    Action(A::NavigateUp),
    Action(A::NavigateForward),
    Separator,
    Action(A::RotateCounterclockwise),
    Action(A::RotateClockwise),
    Action(A::MirrorVertically),
    Action(A::MirrorHorizontally),
    Action(A::GroupItems),
    Action(A::UngroupItems),
    Separator,
    Action(A::SymbolEditor),
    Action(A::SymbolLibraryBrowser),
    Action(A::FootprintEditor),
    Separator,
    Action(A::AnnotateSchematic),
    Action(A::ElectricalRulesChecker),
    Action(A::Simulator),
    Action(A::AssignFootprints),
    Action(A::BulkEditSymbolFields),
    Action(A::GenerateBillOfMaterials),
    Separator,
    Action(A::SwitchToPcbEditor),
    Control(ToolbarControl::CurrentVariant),
    Control(ToolbarControl::IpcScripting),
    Control(ToolbarControl::OverrideLocks),
];

/// Schematic Editor `LEFT` default toolbar.
pub(crate) const LEFT_TOOLBAR: &[ToolbarEntry] = &[
    Action(A::ShowGrid),
    Action(A::GridOverrides),
    Group(ToolbarGroup { label: "Units", actions: &[A::Inches, A::Mils, A::Millimeters] }),
    Group(ToolbarGroup {
        label: "Crosshair modes",
        actions: &[A::SmallCrosshairs, A::FullWindowCrosshairs, A::Crosshairs45],
    }),
    Separator,
    Action(A::ShowHiddenPins),
    Separator,
    Group(ToolbarGroup {
        label: "Line modes",
        actions: &[A::LineModeFree, A::LineMode90, A::LineMode45],
    }),
    Separator,
    Action(A::AnnotateAutomatically),
    Separator,
    Action(A::HierarchyNavigator),
    Action(A::Properties),
];

/// Schematic Editor `RIGHT` default toolbar.
pub(crate) const RIGHT_TOOLBAR: &[ToolbarEntry] = &[
    Group(ToolbarGroup {
        label: "Selection modes",
        actions: &[A::RectangleSelection, A::LassoSelection],
    }),
    Action(A::HighlightNets),
    Separator,
    Action(A::PlaceSymbols),
    Action(A::PlacePowerSymbols),
    Action(A::DrawWires),
    Action(A::DrawBuses),
    Action(A::PlaceWireToBusEntries),
    Action(A::PlaceNoConnectFlags),
    Action(A::PlaceJunctions),
    Group(ToolbarGroup {
        label: "Labels",
        actions: &[
            A::PlaceNetLabels,
            A::PlaceDirectiveLabels,
            A::PlaceGlobalLabels,
            A::PlaceHierarchicalLabels,
        ],
    }),
    Action(A::DrawRuleAreas),
    Action(A::DrawHierarchicalSheets),
    Action(A::PlacePinsFromSheet),
    Action(A::SyncAllSheetPins),
    Separator,
    Group(ToolbarGroup { label: "Text objects", actions: &[A::DrawText, A::DrawTextBoxes] }),
    Action(A::DrawTables),
    Action(A::DrawRectangles),
    Group(ToolbarGroup { label: "Circle", actions: &[A::DrawCircles, A::DrawEllipses] }),
    Group(ToolbarGroup {
        label: "Arc",
        actions: &[
            A::DrawArcCenterStartEnd,
            A::DrawArcStartEndMidpoint,
            A::DrawArcStartEndCenter,
            A::DrawArcTangent,
            A::DrawArcStartDirectionEnd,
            A::DrawEllipticalArcs,
        ],
    }),
    Action(A::DrawBezierCurve),
    Action(A::DrawPolygons),
    Action(A::DrawLines),
    Action(A::PlaceImages),
    Action(A::InteractiveDeleteTool),
];

/// Decoded GPU textures for every original icon, indexed by [`SchematicIcon`].
pub(crate) struct SchematicAssets {
    textures: Vec<TextureHandle>,
}

impl SchematicAssets {
    /// Decode and upload all embedded original toolbar PNGs.
    ///
    /// Embedded assets are validated at build time by `include_bytes!` and their
    /// dimensions are checked here, so invalid artwork fails deterministically.
    pub(crate) fn load(ctx: &egui::Context) -> Self {
        let textures = SchematicIcon::ALL.iter().map(|icon| texture(ctx, *icon)).collect();
        Self { textures }
    }

    pub(crate) fn texture(&self, icon: SchematicIcon) -> &TextureHandle {
        &self.textures[icon.index()]
    }

    /// Draw an original-icon action button, forcibly disabling unsupported actions.
    ///
    /// `enabled` permits context-sensitive disabling (for example, empty undo
    /// history); it can never enable an action marked unsupported.
    pub(crate) fn action_button(
        &self,
        ui: &mut Ui,
        action: SchematicAction,
        enabled: bool,
        selected: bool,
    ) -> Response {
        let metadata = action.metadata();
        bitmap_button(
            ui,
            self.texture(metadata.icon),
            metadata.tooltip(),
            enabled && metadata.supported,
            selected,
        )
    }
}

fn texture(ctx: &egui::Context, icon: SchematicIcon) -> TextureHandle {
    let decoded = image::load_from_memory(icon.png())
        .unwrap_or_else(|error| {
            panic!("embedded schematic asset {} is invalid: {error}", icon.file_name())
        })
        .to_rgba8();
    let size = [decoded.width() as usize, decoded.height() as usize];
    assert_eq!(size, [24, 24], "schematic asset {} is not 24 px", icon.file_name());
    let image = egui::ColorImage::from_rgba_unmultiplied(size, decoded.as_raw());
    ctx.load_texture(format!("kicad-schematic-{}", icon.file_name()), image, TextureOptions::LINEAR)
}

/// Draw a 24 px bitmap with 4 DIP padding, producing a 32 px response.
pub(crate) fn bitmap_button(
    ui: &mut Ui,
    texture: &TextureHandle,
    tooltip: impl Into<String>,
    enabled: bool,
    selected: bool,
) -> Response {
    let padding = ui.spacing().button_padding;
    ui.spacing_mut().button_padding = Vec2::splat(BUTTON_PADDING);
    let response = ui.add_enabled(
        enabled,
        egui::ImageButton::new((texture.id(), Vec2::splat(BITMAP_SIZE)))
            .frame(true)
            .selected(selected),
    );
    ui.spacing_mut().button_padding = padding;
    response.on_hover_text(tooltip.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn separator_indices(entries: &[ToolbarEntry]) -> Vec<usize> {
        entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| (*entry == Separator).then_some(index))
            .collect()
    }

    #[test]
    fn native_shortcuts_keep_kicad_meanings() {
        for (action, shortcut) in [
            (A::New, "Ctrl+N"),
            (A::Open, "Ctrl+O"),
            (A::Save, "Ctrl+S"),
            (A::DrawWires, "W"),
            (A::PlaceNoConnectFlags, "Q"),
            (A::PlaceJunctions, "J"),
            (A::PlaceNetLabels, "L"),
            (A::PlaceGlobalLabels, "Ctrl+L"),
            (A::EditValue, "V"),
            (A::Finish, "End"),
            (A::Redo, "Ctrl+Y"),
            (A::Refresh, "F5"),
            (A::ZoomToFit, "Home"),
            (A::ZoomIn, "F1"),
            (A::ZoomOut, "F2"),
            (A::HierarchyNavigator, "Ctrl+H"),
            (A::EditProperties, "E"),
            (A::EditReference, "U"),
            (A::EditFootprint, "F"),
            (A::AutoplaceFields, "O"),
            (A::ToggleUnits, "Ctrl+U"),
            (A::HighlightNet, "`"),
            (A::ClearHighlight, "~"),
            (A::LeaveSheet, "Alt+Backspace"),
            (A::PreviousSheet, "PgUp"),
            (A::NextSheet, "PgDn"),
            (A::FindNext, "F3"),
            (A::FindPrevious, "Shift+F3"),
            (A::CenterOnCursor, "F4"),
        ] {
            assert_eq!(action.metadata().active_shortcut(), Some(shortcut));
        }
        assert_eq!(A::RectangleSelection.metadata().native_shortcut, None);
        assert_eq!(A::RectangleSelection.metadata().active_shortcut(), None);
    }

    #[test]
    fn menu_backed_schematic_actions_are_marked_supported() {
        for action in [
            A::SchematicSetup,
            A::GenerateBillOfMaterials,
            A::ShowHiddenPins,
            A::InteractiveDeleteTool,
        ] {
            assert!(action.metadata().supported, "{action:?} must be supported");
            assert!(!action.tooltip().contains("Not implemented in KaiCad"));
        }
    }

    #[test]
    fn unsupported_commands_never_advertise_active_shortcuts() {
        for action in A::ALL {
            let metadata = action.metadata();
            if !metadata.supported {
                assert_eq!(metadata.active_shortcut(), None, "unsupported action: {action:?}");
                assert!(!action.tooltip().contains(" ["), "unsupported action: {action:?}");
            }
        }
        assert_eq!(A::Paste.metadata().native_shortcut, Some("Ctrl+V"));
        assert_eq!(A::PlaceSymbols.metadata().native_shortcut, Some("A"));
        assert!(A::PlaceSymbols.tooltip().contains(" [A]"));
        assert!(!A::PlaceSymbols.tooltip().contains("Not implemented in KaiCad"));
        assert!(
            A::DrawEllipses.tooltip().ends_with("Not implemented in KaiCad"),
            "unimplemented tools must still be marked"
        );
    }

    #[test]
    fn default_toolbars_preserve_native_separators_and_groups() {
        assert_eq!(TOP_TOOLBAR.len(), 51);
        assert_eq!(separator_indices(TOP_TOOLBAR), [3, 5, 9, 11, 14, 17, 24, 28, 35, 39, 46]);
        assert_eq!(TOP_TOOLBAR[0], Action(A::New));
        assert_eq!(TOP_TOOLBAR[47], Action(A::SwitchToPcbEditor));
        assert_eq!(TOP_TOOLBAR[48], Control(ToolbarControl::CurrentVariant));
        assert_eq!(TOP_TOOLBAR[49], Control(ToolbarControl::IpcScripting));
        assert_eq!(TOP_TOOLBAR[50], Control(ToolbarControl::OverrideLocks));

        assert_eq!(LEFT_TOOLBAR.len(), 13);
        assert_eq!(separator_indices(LEFT_TOOLBAR), [4, 6, 8, 10]);
        assert_eq!(
            LEFT_TOOLBAR[2],
            Group(ToolbarGroup { label: "Units", actions: &[A::Inches, A::Mils, A::Millimeters] })
        );
        assert_eq!(
            LEFT_TOOLBAR[7],
            Group(ToolbarGroup {
                label: "Line modes",
                actions: &[A::LineModeFree, A::LineMode90, A::LineMode45],
            })
        );

        assert_eq!(RIGHT_TOOLBAR.len(), 26);
        assert_eq!(separator_indices(RIGHT_TOOLBAR), [2, 15]);
        assert_eq!(
            RIGHT_TOOLBAR[0],
            Group(ToolbarGroup {
                label: "Selection modes",
                actions: &[A::RectangleSelection, A::LassoSelection],
            })
        );
        assert_eq!(
            RIGHT_TOOLBAR[10],
            Group(ToolbarGroup {
                label: "Labels",
                actions: &[
                    A::PlaceNetLabels,
                    A::PlaceDirectiveLabels,
                    A::PlaceGlobalLabels,
                    A::PlaceHierarchicalLabels,
                ],
            })
        );
        assert_eq!(
            RIGHT_TOOLBAR[20],
            Group(ToolbarGroup {
                label: "Arc",
                actions: &[
                    A::DrawArcCenterStartEnd,
                    A::DrawArcStartEndMidpoint,
                    A::DrawArcStartEndCenter,
                    A::DrawArcTangent,
                    A::DrawArcStartDirectionEnd,
                    A::DrawEllipticalArcs,
                ],
            })
        );
        assert_eq!(RIGHT_TOOLBAR[25], Action(A::InteractiveDeleteTool));
    }

    #[test]
    fn original_assets_decode_and_buttons_are_32_dip_headlessly() {
        let context = egui::Context::default();
        let _ = context.run(egui::RawInput::default(), |ctx| {
            let assets = SchematicAssets::load(ctx);
            for icon in SchematicIcon::ALL {
                assert_eq!(assets.texture(*icon).size(), [24, 24], "asset: {icon:?}");
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                let response = assets.action_button(ui, A::New, true, false);
                assert_eq!(response.rect.size(), Vec2::splat(BUTTON_SIZE));
                assert!(response.enabled());

                let response = assets.action_button(ui, A::DrawBuses, true, false);
                assert_eq!(response.rect.size(), Vec2::splat(BUTTON_SIZE));
                assert!(response.enabled());
                let response = assets.action_button(ui, A::DrawTextBoxes, true, false);
                assert_eq!(response.rect.size(), Vec2::splat(BUTTON_SIZE));
                assert!(response.enabled());
                let response = assets.action_button(ui, A::DrawTables, true, false);
                assert_eq!(response.rect.size(), Vec2::splat(BUTTON_SIZE));
                assert!(!response.enabled());

                let response = bitmap_button(
                    ui,
                    assets.texture(SchematicIcon::Save),
                    A::Save.tooltip(),
                    true,
                    true,
                );
                assert_eq!(response.rect.size(), Vec2::splat(32.0));
            });
        });
    }
}
