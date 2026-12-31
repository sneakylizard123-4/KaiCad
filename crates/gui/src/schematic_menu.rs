//! KiCad 10 Schematic Editor menu model.
//!
//! Mirrors `eeschema/menubar.cpp` at upstream commit `d38a98fc41`, including
//! the default-visible View > Panels list (incremental connectivity is enabled
//! in KiCad's default advanced config) and the standard Help menu from
//! `common/eda_base_frame.cpp`. Items share the action metadata in
//! `schematic_ui`; menu-only commands and panel toggles stay separate so
//! disabled entries remain honest.

use crate::schematic_ui::SchematicAction as A;

/// A dock panel listed under View > Panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SchematicPanel {
    Properties,
    VersionControl,
    Search,
    HierarchyNavigator,
    NetNavigator,
    DesignBlocks,
    RemoteSymbols,
}

impl SchematicPanel {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Properties => "Properties",
            Self::VersionControl => "Version Control",
            Self::Search => "Search",
            Self::HierarchyNavigator => "Hierarchy Navigator",
            Self::NetNavigator => "Net Navigator",
            Self::DesignBlocks => "Design Blocks",
            Self::RemoteSymbols => "Remote Symbols",
        }
    }

    pub(crate) const fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::HierarchyNavigator => Some("Ctrl+H"),
            Self::Search => Some("Ctrl+G"),
            _ => None,
        }
    }

    pub(crate) const fn supported(self) -> bool {
        matches!(
            self,
            Self::Properties | Self::Search | Self::HierarchyNavigator | Self::NetNavigator
        )
    }
}

/// A schematic menu command without a toolbar bitmap in `schematic_ui`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SchematicMenuCommand {
    SaveAs,
    Quit,
    Revert,
    ImportNonKicadSchematic,
    ImportFootprintAssignments,
    ImportGraphics,
    ExportDrawingToClipboard,
    ExportFootprintAssignments,
    ExportNetlist,
    ExportSymbols,
    ExportForOlderVersion,
    CompareSchematicWithFile,
    CompareSchematicWithLocalHistory,
    Cut,
    Copy,
    CopyAsText,
    PasteSpecial,
    Delete,
    SelectAll,
    UnselectAll,
    EditTextAndGraphicsProperties,
    ChangeSymbols,
    EditSheetPageNumber,
    CreateArray,
    AlignLeft,
    AlignHorizontalCenter,
    AlignRight,
    AlignTop,
    AlignVerticalCenter,
    AlignBottom,
    DistributeHorizontally,
    DistributeVertically,
    ExcludeFromSimulation,
    ExcludeFromBillOfMaterials,
    ExcludeFromBoard,
    ExcludeFromPositionFiles,
    DoNotPopulate,
    ZoomToSelectedObjects,
    PreviousSheet,
    NextSheet,
    ShowHiddenFields,
    ShowDirectiveLabels,
    ShowErcErrors,
    ShowErcWarnings,
    ShowErcExclusions,
    MarkSimulationExclusions,
    ShowOpVoltages,
    ShowOpCurrents,
    ShowPinAlternateIcons,
    ImportSheet,
    DrawArcs,
    ShowBusSyntaxHelp,
    PreviousMarker,
    NextMarker,
    ExcludeMarker,
    CompareSymbolWithLibrary,
    UpdatePcbFromSchematic,
    SwitchToProjectManager,
    CalculatorTools,
    UpdateSymbolsFromLibrary,
    RescueSymbols,
    RemapLegacyLibrarySymbols,
    BulkEditSymbolLibraryLinks,
    IncrementAnnotationsFrom,
    GenerateLegacyBillOfMaterials,
    UpdateSchematicFromPcb,
    CreateNetChain,
    AddDesignVariant,
    RemoveDesignVariant,
    EditVariantDescription,
    RenameDesignVariant,
    CopyDesignVariant,
    RefreshPlugins,
    RevealPluginFolderInFinder,
    ConfigurePaths,
    ManageSymbolLibraries,
    ManageDesignBlockLibraries,
    Preferences,
    LanguageDefault,
    Help,
    GettingStarted,
    ListHotkeys,
    GetInvolved,
    Donate,
    ReportBug,
    About,
}

impl SchematicMenuCommand {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::SaveAs => "Save As...",
            Self::Quit => "Quit",
            Self::Revert => "Revert",
            Self::ImportNonKicadSchematic => "Non-KiCad Schematic...",
            Self::ImportFootprintAssignments => "Footprint Assignments...",
            Self::ImportGraphics => "Graphics...",
            Self::ExportDrawingToClipboard => "Drawing to Clipboard",
            Self::ExportFootprintAssignments => "Footprint Associations...",
            Self::ExportNetlist => "Netlist...",
            Self::ExportSymbols => "Symbols...",
            Self::ExportForOlderVersion => "For Older KiCad Version...",
            Self::CompareSchematicWithFile => "Compare Schematic with File...",
            Self::CompareSchematicWithLocalHistory => "Compare Schematic with Local History...",
            Self::Cut => "Cut",
            Self::Copy => "Copy",
            Self::CopyAsText => "Copy as Text",
            Self::PasteSpecial => "Paste Special...",
            Self::Delete => "Delete",
            Self::SelectAll => "Select All",
            Self::UnselectAll => "Unselect All",
            Self::EditTextAndGraphicsProperties => "Edit Text & Graphics Properties...",
            Self::ChangeSymbols => "Change Symbols...",
            Self::EditSheetPageNumber => "Edit Sheet Page Number...",
            Self::CreateArray => "Create Array...",
            Self::AlignLeft => "Align Left",
            Self::AlignHorizontalCenter => "Align Horizontal Center",
            Self::AlignRight => "Align Right",
            Self::AlignTop => "Align Top",
            Self::AlignVerticalCenter => "Align Vertical Center",
            Self::AlignBottom => "Align Bottom",
            Self::DistributeHorizontally => "Distribute Horizontally",
            Self::DistributeVertically => "Distribute Vertically",
            Self::ExcludeFromSimulation => "Exclude from Simulation",
            Self::ExcludeFromBillOfMaterials => "Exclude from Bill of Materials",
            Self::ExcludeFromBoard => "Exclude from Board",
            Self::ExcludeFromPositionFiles => "Exclude from Position Files",
            Self::DoNotPopulate => "Do not Populate",
            Self::ZoomToSelectedObjects => "Zoom to Selected Objects",
            Self::PreviousSheet => "Previous Sheet",
            Self::NextSheet => "Next Sheet",
            Self::ShowHiddenFields => "Show Hidden Fields",
            Self::ShowDirectiveLabels => "Show Directive Labels",
            Self::ShowErcErrors => "Show ERC Errors",
            Self::ShowErcWarnings => "Show ERC Warnings",
            Self::ShowErcExclusions => "Show ERC Exclusions",
            Self::MarkSimulationExclusions => "Mark items excluded from simulation",
            Self::ShowOpVoltages => "Show OP Voltages",
            Self::ShowOpCurrents => "Show OP Currents",
            Self::ShowPinAlternateIcons => "Show Pin Alternate Icons",
            Self::ImportSheet => "Import Sheet...",
            Self::DrawArcs => "Draw Arcs",
            Self::ShowBusSyntaxHelp => "Show Bus Syntax Help",
            Self::PreviousMarker => "Previous Marker",
            Self::NextMarker => "Next Marker",
            Self::ExcludeMarker => "Exclude Marker",
            Self::CompareSymbolWithLibrary => "Compare Symbol with Library",
            Self::UpdatePcbFromSchematic => "Update PCB from Schematic...",
            Self::SwitchToProjectManager => "Switch to Project Manager",
            Self::CalculatorTools => "Calculator Tools",
            Self::UpdateSymbolsFromLibrary => "Update Symbols from Library...",
            Self::RescueSymbols => "Rescue Symbols...",
            Self::RemapLegacyLibrarySymbols => "Remap Legacy Library Symbols...",
            Self::BulkEditSymbolLibraryLinks => "Bulk Edit Symbol Library Links...",
            Self::IncrementAnnotationsFrom => "Increment Annotations From...",
            Self::GenerateLegacyBillOfMaterials => "Generate Legacy Bill of Materials...",
            Self::UpdateSchematicFromPcb => "Update Schematic from PCB...",
            Self::CreateNetChain => "Create Net Chain...",
            Self::AddDesignVariant => "Add Design Variant...",
            Self::RemoveDesignVariant => "Remove Design Variant...",
            Self::EditVariantDescription => "Edit Variant Description...",
            Self::RenameDesignVariant => "Rename Design Variant...",
            Self::CopyDesignVariant => "Copy Design Variant...",
            Self::RefreshPlugins => "Refresh Plugins",
            Self::RevealPluginFolderInFinder => "Reveal Plugin Folder in Finder",
            Self::ConfigurePaths => "Configure Paths...",
            Self::ManageSymbolLibraries => "Manage Symbol Libraries...",
            Self::ManageDesignBlockLibraries => "Manage Design Block Libraries...",
            Self::Preferences => "Preferences...",
            Self::LanguageDefault => "Default",
            Self::Help => "Help",
            Self::GettingStarted => "Getting Started with KiCad",
            Self::ListHotkeys => "List Hotkeys...",
            Self::GetInvolved => "Get Involved",
            Self::Donate => "Donate",
            Self::ReportBug => "Report Bug",
            Self::About => "About KiCad",
        }
    }

    pub(crate) const fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::SaveAs => Some("Ctrl+Shift+S"),
            Self::Quit => Some("Ctrl+Q"),
            Self::ImportGraphics => Some("Ctrl+Shift+F"),
            Self::Cut => Some("Ctrl+X"),
            Self::Copy => Some("Ctrl+C"),
            Self::CopyAsText => Some("Ctrl+Shift+C"),
            Self::PasteSpecial => Some("Ctrl+Shift+V"),
            Self::Delete => Some("Del"),
            Self::SelectAll => Some("Ctrl+A"),
            Self::UnselectAll => Some("Ctrl+Shift+A"),
            Self::PreviousSheet => Some("PgUp"),
            Self::NextSheet => Some("PgDn"),
            Self::UpdatePcbFromSchematic => Some("F8"),
            Self::Preferences => Some("Ctrl+,"),
            Self::ListHotkeys => Some("Ctrl+F1"),
            _ => None,
        }
    }

    pub(crate) const fn supported(self) -> bool {
        matches!(
            self,
            Self::SaveAs
                | Self::Quit
                | Self::Revert
                | Self::ImportFootprintAssignments
                | Self::ExportFootprintAssignments
                | Self::ExportNetlist
                | Self::Cut
                | Self::Copy
                | Self::CopyAsText
                | Self::SelectAll
                | Self::Delete
                | Self::UnselectAll
                | Self::AlignLeft
                | Self::AlignHorizontalCenter
                | Self::AlignRight
                | Self::AlignTop
                | Self::AlignVerticalCenter
                | Self::AlignBottom
                | Self::DistributeHorizontally
                | Self::DistributeVertically
                | Self::ExcludeFromSimulation
                | Self::ExcludeFromBillOfMaterials
                | Self::ExcludeFromBoard
                | Self::ExcludeFromPositionFiles
                | Self::DoNotPopulate
                | Self::ZoomToSelectedObjects
                | Self::PreviousSheet
                | Self::NextSheet
                | Self::ShowHiddenFields
                | Self::ShowErcErrors
                | Self::ShowErcWarnings
                | Self::ShowErcExclusions
                | Self::ShowBusSyntaxHelp
                | Self::DrawArcs
                | Self::PreviousMarker
                | Self::NextMarker
                | Self::ExcludeMarker
                | Self::CompareSymbolWithLibrary
                | Self::CompareSchematicWithFile
                | Self::CompareSchematicWithLocalHistory
                | Self::UpdatePcbFromSchematic
                | Self::UpdateSchematicFromPcb
                | Self::ChangeSymbols
                | Self::RescueSymbols
                | Self::RemapLegacyLibrarySymbols
                | Self::UpdateSymbolsFromLibrary
                | Self::BulkEditSymbolLibraryLinks
                | Self::ManageSymbolLibraries
                | Self::SwitchToProjectManager
                | Self::IncrementAnnotationsFrom
                | Self::Preferences
                | Self::Help
                | Self::GettingStarted
                | Self::ListHotkeys
                | Self::GetInvolved
                | Self::Donate
                | Self::ReportBug
                | Self::About
        )
    }
}

/// One entry in a schematic editor menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuEntry {
    /// Shared action with toolbar metadata and an implementation flag.
    Action(A),
    /// Menu-only command.
    Command(SchematicMenuCommand),
    /// Show or hide a dock panel.
    Panel(SchematicPanel),
    /// Session-local recent schematic documents plus Clear Recent Files.
    OpenRecent,
    Separator,
    Submenu(&'static str, &'static [MenuEntry]),
}

/// Top-level menu with its label and ordered entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SchematicMenu {
    pub(crate) label: &'static str,
    pub(crate) entries: &'static [MenuEntry],
}

use MenuEntry::{Action, Command, OpenRecent, Panel, Separator, Submenu};

const PANELS: &[MenuEntry] = &[
    Panel(SchematicPanel::Properties),
    Panel(SchematicPanel::VersionControl),
    Panel(SchematicPanel::Search),
    Panel(SchematicPanel::HierarchyNavigator),
    Panel(SchematicPanel::NetNavigator),
    Panel(SchematicPanel::DesignBlocks),
    Panel(SchematicPanel::RemoteSymbols),
];

const IMPORT_SUBMENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::ImportNonKicadSchematic),
    Command(SchematicMenuCommand::ImportFootprintAssignments),
    Command(SchematicMenuCommand::ImportGraphics),
];

const EXPORT_SUBMENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::ExportDrawingToClipboard),
    Command(SchematicMenuCommand::ExportNetlist),
    Command(SchematicMenuCommand::ExportFootprintAssignments),
    Command(SchematicMenuCommand::ExportSymbols),
    Command(SchematicMenuCommand::ExportForOlderVersion),
];

const ALIGN_SUBMENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::AlignLeft),
    Command(SchematicMenuCommand::AlignHorizontalCenter),
    Command(SchematicMenuCommand::AlignRight),
    Command(SchematicMenuCommand::AlignTop),
    Command(SchematicMenuCommand::AlignVerticalCenter),
    Command(SchematicMenuCommand::AlignBottom),
    Separator,
    Command(SchematicMenuCommand::DistributeHorizontally),
    Command(SchematicMenuCommand::DistributeVertically),
];

const ATTRIBUTES_SUBMENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::ExcludeFromSimulation),
    Command(SchematicMenuCommand::ExcludeFromBillOfMaterials),
    Command(SchematicMenuCommand::ExcludeFromBoard),
    Command(SchematicMenuCommand::ExcludeFromPositionFiles),
    Command(SchematicMenuCommand::DoNotPopulate),
];

const VARIANTS_SUBMENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::AddDesignVariant),
    Command(SchematicMenuCommand::RemoveDesignVariant),
    Command(SchematicMenuCommand::EditVariantDescription),
    Command(SchematicMenuCommand::RenameDesignVariant),
    Command(SchematicMenuCommand::CopyDesignVariant),
];

const EXTERNAL_PLUGINS_SUBMENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::RefreshPlugins),
    Command(SchematicMenuCommand::RevealPluginFolderInFinder),
];

const LANGUAGE_SUBMENU: &[MenuEntry] = &[Command(SchematicMenuCommand::LanguageDefault)];

const FILE_MENU: &[MenuEntry] = &[
    Action(A::New),
    Action(A::Open),
    OpenRecent,
    Separator,
    Action(A::Save),
    Command(SchematicMenuCommand::SaveAs),
    Command(SchematicMenuCommand::Revert),
    Separator,
    Submenu("Import", IMPORT_SUBMENU),
    Submenu("Export", EXPORT_SUBMENU),
    Separator,
    Command(SchematicMenuCommand::CompareSchematicWithFile),
    Command(SchematicMenuCommand::CompareSchematicWithLocalHistory),
    Separator,
    Action(A::SchematicSetup),
    Separator,
    Action(A::PageSettings),
    Action(A::Print),
    Action(A::Plot),
    Separator,
    Command(SchematicMenuCommand::Quit),
];

const EDIT_MENU: &[MenuEntry] = &[
    Action(A::Undo),
    Action(A::Redo),
    Separator,
    Command(SchematicMenuCommand::Cut),
    Command(SchematicMenuCommand::Copy),
    Command(SchematicMenuCommand::CopyAsText),
    Action(A::Paste),
    Command(SchematicMenuCommand::PasteSpecial),
    Command(SchematicMenuCommand::Delete),
    Separator,
    Command(SchematicMenuCommand::SelectAll),
    Command(SchematicMenuCommand::UnselectAll),
    Separator,
    Action(A::Find),
    Action(A::FindAndReplace),
    Separator,
    Action(A::InteractiveDeleteTool),
    Command(SchematicMenuCommand::EditTextAndGraphicsProperties),
    Command(SchematicMenuCommand::ChangeSymbols),
    Command(SchematicMenuCommand::EditSheetPageNumber),
    Command(SchematicMenuCommand::CreateArray),
    Submenu("Align/Distribute", ALIGN_SUBMENU),
    Submenu("Attributes", ATTRIBUTES_SUBMENU),
];

const VIEW_MENU: &[MenuEntry] = &[
    Submenu("Panels", PANELS),
    Separator,
    Action(A::SymbolLibraryBrowser),
    Separator,
    Action(A::ZoomIn),
    Action(A::ZoomOut),
    Action(A::ZoomToFit),
    Action(A::ZoomToAllObjects),
    Command(SchematicMenuCommand::ZoomToSelectedObjects),
    Action(A::ZoomToSelectionArea),
    Action(A::Refresh),
    Separator,
    Action(A::NavigateBack),
    Action(A::NavigateUp),
    Action(A::NavigateForward),
    Command(SchematicMenuCommand::PreviousSheet),
    Command(SchematicMenuCommand::NextSheet),
    Separator,
    Action(A::ShowHiddenPins),
    Command(SchematicMenuCommand::ShowHiddenFields),
    Command(SchematicMenuCommand::ShowDirectiveLabels),
    Command(SchematicMenuCommand::ShowErcErrors),
    Command(SchematicMenuCommand::ShowErcWarnings),
    Command(SchematicMenuCommand::ShowErcExclusions),
    Command(SchematicMenuCommand::MarkSimulationExclusions),
    Command(SchematicMenuCommand::ShowOpVoltages),
    Command(SchematicMenuCommand::ShowOpCurrents),
    Command(SchematicMenuCommand::ShowPinAlternateIcons),
];

const PLACE_MENU: &[MenuEntry] = &[
    Action(A::PlaceSymbols),
    Action(A::PlacePowerSymbols),
    Action(A::DrawWires),
    Action(A::DrawBuses),
    Action(A::PlaceWireToBusEntries),
    Action(A::PlaceNoConnectFlags),
    Action(A::PlaceJunctions),
    Action(A::PlaceNetLabels),
    Action(A::PlaceGlobalLabels),
    Action(A::PlaceDirectiveLabels),
    Action(A::DrawRuleAreas),
    Separator,
    Action(A::PlaceHierarchicalLabels),
    Action(A::DrawHierarchicalSheets),
    Action(A::PlacePinsFromSheet),
    Action(A::SyncAllSheetPins),
    Command(SchematicMenuCommand::ImportSheet),
    Separator,
    Action(A::DrawText),
    Action(A::DrawTextBoxes),
    Action(A::DrawTables),
    Action(A::DrawRectangles),
    Action(A::DrawCircles),
    Action(A::DrawEllipses),
    Action(A::DrawEllipticalArcs),
    Command(SchematicMenuCommand::DrawArcs),
    Action(A::DrawBezierCurve),
    Action(A::DrawPolygons),
    Action(A::DrawLines),
    Action(A::PlaceImages),
];

const INSPECT_MENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::ShowBusSyntaxHelp),
    Separator,
    Action(A::ElectricalRulesChecker),
    Command(SchematicMenuCommand::PreviousMarker),
    Command(SchematicMenuCommand::NextMarker),
    Command(SchematicMenuCommand::ExcludeMarker),
    Separator,
    Command(SchematicMenuCommand::CompareSymbolWithLibrary),
    Separator,
    Action(A::Simulator),
];

const TOOLS_MENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::UpdatePcbFromSchematic),
    Action(A::SwitchToPcbEditor),
    Command(SchematicMenuCommand::SwitchToProjectManager),
    Command(SchematicMenuCommand::CalculatorTools),
    Separator,
    Action(A::SymbolEditor),
    Command(SchematicMenuCommand::UpdateSymbolsFromLibrary),
    Separator,
    Command(SchematicMenuCommand::RescueSymbols),
    Command(SchematicMenuCommand::RemapLegacyLibrarySymbols),
    Separator,
    Action(A::BulkEditSymbolFields),
    Command(SchematicMenuCommand::BulkEditSymbolLibraryLinks),
    Separator,
    Action(A::AnnotateSchematic),
    Command(SchematicMenuCommand::IncrementAnnotationsFrom),
    Separator,
    Action(A::AssignFootprints),
    Action(A::GenerateBillOfMaterials),
    Command(SchematicMenuCommand::GenerateLegacyBillOfMaterials),
    Separator,
    Command(SchematicMenuCommand::UpdateSchematicFromPcb),
    Separator,
    Command(SchematicMenuCommand::CreateNetChain),
    Separator,
    Submenu("Variants", VARIANTS_SUBMENU),
    Separator,
    Submenu("External Plugins", EXTERNAL_PLUGINS_SUBMENU),
];

const PREFERENCES_MENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::ConfigurePaths),
    Command(SchematicMenuCommand::ManageSymbolLibraries),
    Command(SchematicMenuCommand::ManageDesignBlockLibraries),
    Command(SchematicMenuCommand::Preferences),
    Separator,
    Submenu("Set Language", LANGUAGE_SUBMENU),
];

const HELP_MENU: &[MenuEntry] = &[
    Command(SchematicMenuCommand::Help),
    Command(SchematicMenuCommand::GettingStarted),
    Command(SchematicMenuCommand::ListHotkeys),
    Command(SchematicMenuCommand::GetInvolved),
    Command(SchematicMenuCommand::Donate),
    Command(SchematicMenuCommand::ReportBug),
    Separator,
    Command(SchematicMenuCommand::About),
];

/// The KiCad 10 schematic editor menu bar in native order.
pub(crate) const MENUS: &[SchematicMenu] = &[
    SchematicMenu { label: "File", entries: FILE_MENU },
    SchematicMenu { label: "Edit", entries: EDIT_MENU },
    SchematicMenu { label: "View", entries: VIEW_MENU },
    SchematicMenu { label: "Place", entries: PLACE_MENU },
    SchematicMenu { label: "Inspect", entries: INSPECT_MENU },
    SchematicMenu { label: "Tools", entries: TOOLS_MENU },
    SchematicMenu { label: "Preferences", entries: PREFERENCES_MENU },
    SchematicMenu { label: "Help", entries: HELP_MENU },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_labels(entries: &[MenuEntry], labels: &mut Vec<&'static str>) {
        for entry in entries {
            match entry {
                MenuEntry::Action(action) => labels.push(action.metadata().label),
                MenuEntry::Command(command) => labels.push(command.label()),
                MenuEntry::Panel(panel) => labels.push(panel.label()),
                MenuEntry::OpenRecent => labels.push("Open Recent"),
                MenuEntry::Submenu(label, children) => {
                    labels.push(label);
                    collect_labels(children, labels);
                }
                MenuEntry::Separator => {}
            }
        }
    }

    fn submenu(menu: &str, name: &str) -> &'static [MenuEntry] {
        MENUS
            .iter()
            .find(|item| item.label == menu)
            .and_then(|item| {
                item.entries.iter().find_map(|entry| match entry {
                    MenuEntry::Submenu(label, children) if *label == name => Some(*children),
                    _ => None,
                })
            })
            .unwrap_or_else(|| panic!("{menu} > {name}"))
    }

    #[test]
    fn menu_bar_matches_kicad_top_level_order() {
        let labels: Vec<&str> = MENUS.iter().map(|menu| menu.label).collect();
        assert_eq!(
            labels,
            ["File", "Edit", "View", "Place", "Inspect", "Tools", "Preferences", "Help"]
        );
    }

    #[test]
    fn view_panels_match_kicad_source_order() {
        let panels = submenu("View", "Panels");
        let labels: Vec<&str> = panels
            .iter()
            .map(|entry| match entry {
                MenuEntry::Panel(panel) => panel.label(),
                _ => panic!("View > Panels must only contain panels"),
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Properties",
                "Version Control",
                "Search",
                "Hierarchy Navigator",
                "Net Navigator",
                "Design Blocks",
                "Remote Symbols",
            ]
        );
        assert!(!labels.contains(&"Selection Filter"));
        assert!(!labels.contains(&"Simulator"));
        assert!(SchematicPanel::Properties.supported());
        assert!(SchematicPanel::Search.supported());
        assert!(SchematicPanel::HierarchyNavigator.supported());
        assert!(!SchematicPanel::VersionControl.supported());
        assert!(SchematicPanel::NetNavigator.supported());
        assert!(!SchematicPanel::DesignBlocks.supported());
        assert!(!SchematicPanel::RemoteSymbols.supported());
        assert_eq!(SchematicPanel::Search.shortcut(), Some("Ctrl+G"));
        assert_eq!(SchematicPanel::HierarchyNavigator.shortcut(), Some("Ctrl+H"));
        assert_eq!(SchematicPanel::Properties.shortcut(), None);
    }

    #[test]
    fn menu_entries_match_kicad_source_structure() {
        for menu in MENUS {
            let mut labels = Vec::new();
            collect_labels(menu.entries, &mut labels);
            assert!(!labels.is_empty(), "empty menu {}", menu.label);
            assert!(labels.iter().all(|label| !label.is_empty()), "empty label in {}", menu.label);
        }

        for (menu, submenu_name, expected) in [
            (
                "File",
                "Import",
                &["Non-KiCad Schematic...", "Footprint Assignments...", "Graphics..."][..],
            ),
            (
                "File",
                "Export",
                &[
                    "Drawing to Clipboard",
                    "Netlist...",
                    "Footprint Associations...",
                    "Symbols...",
                    "For Older KiCad Version...",
                ][..],
            ),
            (
                "Edit",
                "Attributes",
                &[
                    "Exclude from Simulation",
                    "Exclude from Bill of Materials",
                    "Exclude from Board",
                    "Exclude from Position Files",
                    "Do not Populate",
                ][..],
            ),
            (
                "Tools",
                "Variants",
                &[
                    "Add Design Variant...",
                    "Remove Design Variant...",
                    "Edit Variant Description...",
                    "Rename Design Variant...",
                    "Copy Design Variant...",
                ][..],
            ),
            (
                "Tools",
                "External Plugins",
                &["Refresh Plugins", "Reveal Plugin Folder in Finder"][..],
            ),
            ("Preferences", "Set Language", &["Default"][..]),
        ] {
            let entries = submenu(menu, submenu_name);
            let labels: Vec<&str> = entries
                .iter()
                .map(|entry| match entry {
                    MenuEntry::Command(command) => command.label(),
                    _ => panic!("{menu} > {submenu_name} must contain commands"),
                })
                .collect();
            assert_eq!(labels, expected, "{menu} > {submenu_name}");
        }

        let help = MENUS.iter().find(|menu| menu.label == "Help").expect("Help");
        let mut help_labels = Vec::new();
        collect_labels(help.entries, &mut help_labels);
        assert_eq!(
            help_labels,
            [
                "Help",
                "Getting Started with KiCad",
                "List Hotkeys...",
                "Get Involved",
                "Donate",
                "Report Bug",
                "About KiCad",
            ]
        );

        let preferences =
            MENUS.iter().find(|menu| menu.label == "Preferences").expect("Preferences");
        let mut preference_labels = Vec::new();
        collect_labels(preferences.entries, &mut preference_labels);
        assert!(!preference_labels.contains(&"Manage Footprint Libraries..."));
        assert!(!preference_labels.contains(&"Keyboard Shortcuts..."));

        assert!(SchematicMenuCommand::SaveAs.supported());
        assert!(SchematicMenuCommand::Quit.supported());
        assert!(SchematicMenuCommand::Revert.supported());
        assert!(SchematicMenuCommand::ExportNetlist.supported());
        assert!(SchematicMenuCommand::ImportFootprintAssignments.supported());
        assert!(SchematicMenuCommand::ExportFootprintAssignments.supported());
        assert!(SchematicMenuCommand::Delete.supported());
        assert!(SchematicMenuCommand::UnselectAll.supported());
        assert!(SchematicMenuCommand::ExcludeFromBillOfMaterials.supported());
        assert!(SchematicMenuCommand::ShowErcErrors.supported());
        assert!(SchematicMenuCommand::ShowErcWarnings.supported());
        assert!(SchematicMenuCommand::ShowErcExclusions.supported());
        assert!(SchematicMenuCommand::PreviousMarker.supported());
        assert!(SchematicMenuCommand::NextMarker.supported());
        assert!(SchematicMenuCommand::ExcludeMarker.supported());
        assert!(SchematicMenuCommand::ShowBusSyntaxHelp.supported());
        assert!(SchematicMenuCommand::IncrementAnnotationsFrom.supported());
        assert!(SchematicMenuCommand::Preferences.supported());
        assert!(SchematicMenuCommand::Help.supported());
        assert!(SchematicMenuCommand::ReportBug.supported());
        assert!(SchematicMenuCommand::About.supported());
        assert!(SchematicMenuCommand::ManageSymbolLibraries.supported());
        assert!(SchematicMenuCommand::CompareSymbolWithLibrary.supported());
        assert!(SchematicMenuCommand::UpdatePcbFromSchematic.supported());
        assert!(SchematicMenuCommand::UpdateSchematicFromPcb.supported());
        assert!(SchematicMenuCommand::ChangeSymbols.supported());
        assert!(SchematicMenuCommand::RescueSymbols.supported());
        assert!(SchematicMenuCommand::RemapLegacyLibrarySymbols.supported());
        assert!(SchematicMenuCommand::UpdateSymbolsFromLibrary.supported());
        assert!(SchematicMenuCommand::BulkEditSymbolLibraryLinks.supported());
        assert!(!SchematicMenuCommand::ConfigurePaths.supported());
        assert!(!SchematicMenuCommand::AddDesignVariant.supported());
        assert_eq!(SchematicMenuCommand::Delete.shortcut(), Some("Del"));
        assert_eq!(SchematicMenuCommand::SaveAs.shortcut(), Some("Ctrl+Shift+S"));
        assert_eq!(SchematicMenuCommand::Quit.shortcut(), Some("Ctrl+Q"));
        assert_eq!(SchematicMenuCommand::ListHotkeys.shortcut(), Some("Ctrl+F1"));
    }
}
