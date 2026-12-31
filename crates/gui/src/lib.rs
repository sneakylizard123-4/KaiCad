//! KaiCad Studio — a native desktop PCB editor and inspection shell.
//!
//! The crate separates the testable application state and document I/O from
//! the native window. [`StudioState`] owns a [`pcb::PcbDesign`], runs DRC and
//! tracks the current view and file path; [`StudioApp`] is the `eframe`
//! adapter that draws it. Rendering uses the deterministic CPU rasterizer in
//! the `renderer` crate, so no Vulkan loader is required.
//!
//! The current shell starts at a launcher for new and recent documents. Its
//! editors provide board inspection, 2D zoom/pan, track routing, selection
//! and editing of footprints, tracks and vias, and a schematic workspace with
//! body/pin-aware selection, component transforms and field editing, a KiCad
//! schematic menu bar, Properties/Search/Schematic Hierarchy/Selection Filter
//! panels, wire deletion and wire capture. Footprint placement from a library,
//! pad editing, symbol placement, context menus and cross-probing are later
//! increments.

mod app;
mod back_annotation;
mod demo;
mod document;
mod editor;
mod file_picker;
mod footprint_assignment;
mod footprint_catalog;
mod forward_annotation;
pub mod icons;
mod jobset;
mod launcher;
mod launcher_ui;
mod local_history;
mod project_import;
mod project_template;
mod project_tree;
mod schematic;
mod schematic_canvas;
mod schematic_compare;
mod schematic_library;
mod schematic_menu;
mod schematic_plot;
mod schematic_ui;
mod symbol_editor;
pub mod theme;
pub mod workspace;

pub use app::{
    MAX_VIEWPORT_SIDE, Notice, NoticeKind, StudioApp, StudioState, StudioTool, viewport_size,
};
pub use demo::{blank_design, demo_design};
pub use document::{
    DocumentError, LoadedBoard, LoadedSchematic, design_from_json, design_to_json, load_design,
    load_schematic, save_design, save_schematic,
};
pub use editor::{
    BoardSelection, MAX_EDIT_HISTORY, MOVE_GRID, PAD_SNAP_RADIUS, PadNetEditError, PlacementError,
    RouteClick, RouteEditError, SelectionEditError, TrackEditor, footprint_board_bounds,
};
pub use launcher::{
    LauncherDocumentKind, MAX_RECENT_DOCUMENTS, MAX_RECENT_PROJECTS, RecentDocument,
    RecentDocuments, RecentProjects,
};
pub use schematic::{
    AnnotationMode, AnnotationNumbering, AnnotationOptions, AnnotationScope, AnnotationSortOrder,
    MAX_SCHEMATIC_HISTORY, MAX_SCHEMATIC_ZOOM, MIN_SCHEMATIC_ZOOM, NoConnectClick,
    SCHEMATIC_ZOOM_STEP, SchematicAlign, SchematicDistribute, SchematicDocument,
    SchematicEditError, SchematicSearchHit, SchematicSearchKind, SchematicSearchOptions,
    SchematicSelection, SchematicSelectionMode, SchematicTool, SchematicTransform, SelectionFilter,
    SymbolUpdateReport, WIRE_GRID, WireClick, WireLineMode,
};
pub use schematic_library::{
    CatalogChoice, CatalogEntry, DefaultSymbolIndex, LibraryAvailability, SymbolCatalog,
    compare_symbol_with_library, discover_default_symbol_table, resolve_library_uri,
};
