//! KaiCad schematic engine — netlist generation and export, connectivity graph
//! traversal and electrical rule checking.

pub mod connectivity;
pub mod erc;
pub mod graph;
pub mod netlist;

pub use connectivity::{
    CONNECTIVITY_ERC_RULES, ClassAssignments, Connectivity, ConnectivityErcResult,
    ConnectivityViolation, DerivedNet, NetPin, NetPoint, apply_erc_severity_overrides,
    bus_members_for_bus, derive_class_assignments, derive_connectivity, derive_netlist,
    export_kicad_netlist, normalize_pin_conflict_key, parse_bus_members,
    parse_bus_members_with_aliases, parse_pin_type_kicad_name, pin_conflict_key,
    pin_type_kicad_name, run_connectivity_erc, run_connectivity_erc_with_netclasses,
    run_connectivity_erc_with_options,
};
pub use erc::{ERCResult, Violation, ViolationSeverity, run_erc};
pub use graph::{Edge, EdgeProperty, Graph, Node, NodeProperty, NodeType};
pub use netlist::{Connection, Netlist, PinRef, generate_netlist, to_kicad_netlist};
