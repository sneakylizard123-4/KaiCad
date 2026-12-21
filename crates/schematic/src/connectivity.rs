//! Geometry-derived schematic connectivity.
//!
//! Nets are derived deterministically from placed pins, wires, junctions,
//! labels, power symbols and hierarchical sheet pins. The result is an adapter
//! format for the existing netlist and ERC engine plus point lookups for the
//! editor's net highlighting and error markers.

use std::collections::{BTreeMap, BTreeSet};

use core::Point;
use core::component::Component;
use core::project::SchematicData;
use core::sheet::{LabelType, Sheet};
use core::symbol::{Pin, PinType, Symbol};
use uuid::Uuid;

use crate::erc::ViolationSeverity;
use crate::netlist::{Netlist, generate_netlist};

/// Quantization used to compare schematic coordinates.
const GRID_SCALE: f64 = 10_000.0;

/// A pin on a derived net.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NetPin {
    /// Placed component that owns the pin.
    pub component_id: Uuid,
    /// Reference designator of the component.
    pub reference: String,
    /// Pin number from the library symbol.
    pub pin_number: String,
    /// Pin name from the library symbol.
    pub pin_name: String,
    /// Deterministic synthetic pin ID for the netlist adapter.
    pub pin_id: Uuid,
    /// Connection point in schematic millimetres.
    pub position: Point,
}

/// One point that belongs to a derived net.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NetPoint {
    /// Sheet that owns the point.
    pub sheet_id: Uuid,
    /// Point position in schematic millimetres.
    pub position: Point,
}

/// An electrically connected net derived from schematic geometry.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DerivedNet {
    /// Deterministic net ID.
    pub id: Uuid,
    /// Deterministic display name.
    pub name: String,
    /// Pins connected to this net.
    pub pins: Vec<NetPin>,
    /// Sheet-local points connected to this net.
    pub points: Vec<NetPoint>,
    /// Wires that carry this net.
    pub wire_ids: Vec<Uuid>,
    /// Labels attached to this net.
    pub label_ids: Vec<Uuid>,
}

/// Complete derived connectivity snapshot.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Connectivity {
    /// Derived nets in deterministic name order.
    pub nets: Vec<DerivedNet>,
}

impl Connectivity {
    /// Find the net connected to a component pin.
    pub fn pin_net(&self, component_id: Uuid, pin_number: &str) -> Option<&DerivedNet> {
        self.nets.iter().find(|net| {
            net.pins
                .iter()
                .any(|pin| pin.component_id == component_id && pin.pin_number == pin_number)
        })
    }

    /// Find the net connected to a sheet-local point.
    pub fn net_at_point(&self, sheet_id: Uuid, point: Point) -> Option<&DerivedNet> {
        let key = point_key(sheet_id, point);
        self.nets.iter().find(|net| {
            net.points.iter().any(|item| point_key(item.sheet_id, item.position) == key)
        })
    }

    /// Find a net by its stable ID.
    pub fn net(&self, id: Uuid) -> Option<&DerivedNet> {
        self.nets.iter().find(|net| net.id == id)
    }
}

/// A design-check finding with an optional sheet marker position.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ConnectivityViolation {
    /// Stable machine-readable rule identifier.
    pub rule_id: String,
    /// Human-readable description.
    pub description: String,
    /// Severity of the finding.
    pub severity: ViolationSeverity,
    /// Sheet that owns the marker.
    pub sheet_id: Option<Uuid>,
    /// Marker position in that sheet's millimetres.
    pub position: Option<Point>,
}

/// Result of geometry-aware electrical rule checking.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ConnectivityErcResult {
    /// Whether the design has no error or critical violations.
    pub valid: bool,
    /// Deterministically ordered findings.
    pub violations: Vec<ConnectivityViolation>,
}

#[derive(Debug)]
struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new() -> Self {
        Self { parent: Vec::new() }
    }

    fn add(&mut self) -> usize {
        let index = self.parent.len();
        self.parent.push(index);
        index
    }

    fn find(&mut self, mut index: usize) -> usize {
        while self.parent[index] != index {
            self.parent[index] = self.parent[self.parent[index]];
            index = self.parent[index];
        }
        index
    }

    fn union(&mut self, first: usize, second: usize) {
        let first = self.find(first);
        let second = self.find(second);
        if first != second {
            let (low, high) = if first < second { (first, second) } else { (second, first) };
            self.parent[high] = low;
        }
    }
}

type PointKey = (Uuid, i64, i64);

fn point_key(sheet_id: Uuid, point: Point) -> PointKey {
    (sheet_id, (point.x * GRID_SCALE).round() as i64, (point.y * GRID_SCALE).round() as i64)
}

fn point_on_segment(point: Point, start: Point, end: Point) -> bool {
    point.distance_to_segment(&start, &end) <= 1e-4
}

struct Builder<'a> {
    data: &'a SchematicData,
    uf: UnionFind,
    point_nodes: BTreeMap<PointKey, usize>,
    point_positions: BTreeMap<usize, NetPoint>,
    pins: Vec<(usize, NetPin)>,
    component_sheet: BTreeMap<Uuid, Uuid>,
    power_names: BTreeMap<usize, BTreeSet<String>>,
}

impl<'a> Builder<'a> {
    fn new(data: &'a SchematicData) -> Self {
        Self {
            data,
            uf: UnionFind::new(),
            point_nodes: BTreeMap::new(),
            point_positions: BTreeMap::new(),
            pins: Vec::new(),
            component_sheet: BTreeMap::new(),
            power_names: BTreeMap::new(),
        }
    }

    fn node(&mut self, sheet_id: Uuid, point: Point) -> Option<usize> {
        if !point.x.is_finite() || !point.y.is_finite() {
            return None;
        }
        let key = point_key(sheet_id, point);
        if let Some(node) = self.point_nodes.get(&key) {
            return Some(*node);
        }
        let node = self.uf.add();
        self.point_nodes.insert(key, node);
        self.point_positions.insert(node, NetPoint { sheet_id, position: point });
        Some(node)
    }

    fn build(mut self) -> Connectivity {
        let root_sheet_id = self
            .data
            .sheets
            .iter()
            .find(|sheet| sheet.parent.is_none())
            .or(self.data.sheets.first())
            .map(|sheet| sheet.id);
        for sheet in &self.data.sheets {
            for component_id in &sheet.components {
                self.component_sheet.insert(*component_id, sheet.id);
            }
        }
        if let Some(root) = root_sheet_id {
            for component in &self.data.components {
                self.component_sheet.entry(component.id).or_insert(root);
            }
        }

        let sheets = self.data.sheets.clone();
        for sheet in &sheets {
            self.register_sheet(sheet);
        }
        for sheet in &sheets {
            self.connect_wire_interiors(sheet);
        }
        for sheet in &sheets {
            self.connect_local_labels(sheet);
        }
        self.connect_global_labels(&sheets);
        self.connect_sheet_pins(&sheets);
        self.connect_power_symbols(&sheets);
        self.finish()
    }

    fn register_sheet(&mut self, sheet: &Sheet) {
        for marker in &sheet.no_connects {
            self.node(sheet.id, marker.position);
        }
        for junction in &sheet.junctions {
            self.node(sheet.id, junction.position);
        }
        for wire in &sheet.wires {
            let mut previous: Option<usize> = None;
            for point in &wire.points {
                let Some(node) = self.node(sheet.id, *point) else {
                    previous = None;
                    continue;
                };
                if let Some(previous_node) = previous {
                    self.uf.union(previous_node, node);
                }
                previous = Some(node);
            }
        }
        for label in &sheet.labels {
            self.node(sheet.id, Point::new(label.position.x, label.position.y));
        }
        for child in &self.data.sheets {
            if child.parent != Some(sheet.id) {
                continue;
            }
            for pin in &child.pins {
                self.node(sheet.id, pin.position);
            }
        }
        for component in self.components_on_sheet(sheet.id) {
            let Some(symbol) = resolve_symbol(self.data, component) else {
                continue;
            };
            for pin in &symbol.pins {
                if !pin_applies(pin, component) {
                    continue;
                }
                let Some(position) = component.placement.pin_connection(pin) else {
                    continue;
                };
                let Some(node) = self.node(sheet.id, position) else {
                    continue;
                };
                let pin_id = Uuid::new_v5(
                    &component.id,
                    format!(
                        "kaicad-connectivity-pin|{}|{}|{}",
                        pin.number, pin.source_ordinal, pin.id
                    )
                    .as_bytes(),
                );
                self.pins.push((
                    node,
                    NetPin {
                        component_id: component.id,
                        reference: component.reference_designator.clone(),
                        pin_number: pin.number.clone(),
                        pin_name: pin.name.clone(),
                        pin_id,
                        position,
                    },
                ));
            }
        }
    }

    fn components_on_sheet(&self, sheet_id: Uuid) -> Vec<&'a Component> {
        self.data
            .components
            .iter()
            .filter(|component| self.component_sheet.get(&component.id) == Some(&sheet_id))
            .collect()
    }

    fn connect_wire_interiors(&mut self, sheet: &Sheet) {
        let mut terminals: BTreeSet<PointKey> = BTreeSet::new();
        for label in &sheet.labels {
            terminals.insert(point_key(sheet.id, Point::new(label.position.x, label.position.y)));
        }
        for junction in &sheet.junctions {
            terminals.insert(point_key(sheet.id, junction.position));
        }
        for child in &self.data.sheets {
            if child.parent == Some(sheet.id) {
                for pin in &child.pins {
                    terminals.insert(point_key(sheet.id, pin.position));
                }
            }
        }
        for component in self.components_on_sheet(sheet.id) {
            if let Some(symbol) = resolve_symbol(self.data, component) {
                for pin in &symbol.pins {
                    if pin_applies(pin, component)
                        && let Some(position) = component.placement.pin_connection(pin)
                    {
                        terminals.insert(point_key(sheet.id, position));
                    }
                }
            }
        }
        for key in terminals {
            let Some(terminal_node) = self.point_nodes.get(&key).copied() else {
                continue;
            };
            let terminal = self
                .point_positions
                .get(&terminal_node)
                .map(|point| point.position)
                .expect("registered point has a position");
            for wire in &sheet.wires {
                for segment in wire.points.windows(2) {
                    let [start, end] = segment else { continue };
                    let start_key = point_key(sheet.id, *start);
                    let end_key = point_key(sheet.id, *end);
                    if key == start_key || key == end_key {
                        continue;
                    }
                    if point_on_segment(terminal, *start, *end)
                        && let (Some(&start_node), Some(&end_node)) =
                            (self.point_nodes.get(&start_key), self.point_nodes.get(&end_key))
                    {
                        self.uf.union(terminal_node, start_node);
                        self.uf.union(terminal_node, end_node);
                    }
                }
            }
        }
    }

    fn connect_local_labels(&mut self, sheet: &Sheet) {
        let mut locals: BTreeMap<&str, usize> = BTreeMap::new();
        let mut hierarchical: BTreeMap<&str, usize> = BTreeMap::new();
        for label in &sheet.labels {
            let point = Point::new(label.position.x, label.position.y);
            let Some(&node) = self.point_nodes.get(&point_key(sheet.id, point)) else {
                continue;
            };
            match label.label_type {
                LabelType::Local => {
                    if let Some(&first) = locals.get(label.name.as_str()) {
                        self.uf.union(first, node);
                    } else {
                        locals.insert(&label.name, node);
                    }
                }
                LabelType::Hierarchical => {
                    if let Some(&first) = hierarchical.get(label.name.as_str()) {
                        self.uf.union(first, node);
                    } else {
                        hierarchical.insert(&label.name, node);
                    }
                }
                LabelType::Global | LabelType::Power => {}
            }
        }
    }

    fn connect_global_labels(&mut self, sheets: &[Sheet]) {
        let mut globals: BTreeMap<&str, usize> = BTreeMap::new();
        for sheet in sheets {
            for label in &sheet.labels {
                if !matches!(label.label_type, LabelType::Global | LabelType::Power) {
                    continue;
                }
                let point = Point::new(label.position.x, label.position.y);
                let Some(&node) = self.point_nodes.get(&point_key(sheet.id, point)) else {
                    continue;
                };
                if let Some(&first) = globals.get(label.name.as_str()) {
                    self.uf.union(first, node);
                } else {
                    globals.insert(&label.name, node);
                }
            }
        }
    }

    fn connect_sheet_pins(&mut self, sheets: &[Sheet]) {
        let mut labels: BTreeMap<(Uuid, String), Vec<usize>> = BTreeMap::new();
        for sheet in sheets {
            for label in &sheet.labels {
                if label.label_type != LabelType::Hierarchical {
                    continue;
                }
                let point = Point::new(label.position.x, label.position.y);
                if let Some(&node) = self.point_nodes.get(&point_key(sheet.id, point)) {
                    labels.entry((sheet.id, label.name.clone())).or_default().push(node);
                }
            }
        }
        for child in sheets.iter().filter(|sheet| sheet.parent.is_some()) {
            let parent = child.parent.expect("child has a parent");
            for pin in &child.pins {
                let Some(&pin_node) = self.point_nodes.get(&point_key(parent, pin.position)) else {
                    continue;
                };
                if let Some(nodes) = labels.get(&(child.id, pin.name.clone())) {
                    for &node in nodes {
                        self.uf.union(pin_node, node);
                    }
                }
            }
        }
    }

    fn connect_power_symbols(&mut self, sheets: &[Sheet]) {
        let mut globals: BTreeMap<String, usize> = BTreeMap::new();
        for sheet in sheets {
            for label in &sheet.labels {
                if matches!(label.label_type, LabelType::Global | LabelType::Power) {
                    let point = Point::new(label.position.x, label.position.y);
                    if let Some(&node) = self.point_nodes.get(&point_key(sheet.id, point)) {
                        globals.entry(label.name.clone()).or_insert(node);
                    }
                }
            }
        }
        for component in &self.data.components {
            let Some(symbol) = resolve_symbol(self.data, component) else {
                continue;
            };
            if !symbol.power {
                continue;
            }
            let name = component
                .properties
                .iter()
                .find(|property| property.name == "Value")
                .map(|property| property.value.clone())
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| component.reference_designator.clone());
            let sheet_id = self.component_sheet.get(&component.id).copied();
            let mut first: Option<usize> = None;
            for pin in &symbol.pins {
                if !pin_applies(pin, component) {
                    continue;
                }
                let Some(sheet_id) = sheet_id else {
                    continue;
                };
                let Some(position) = component.placement.pin_connection(pin) else {
                    continue;
                };
                let Some(&node) = self.point_nodes.get(&point_key(sheet_id, position)) else {
                    continue;
                };
                if let Some(existing) = first {
                    self.uf.union(existing, node);
                } else {
                    first = Some(node);
                }
            }
            let Some(first) = first else {
                continue;
            };
            if let Some(&global) = globals.get(&name) {
                self.uf.union(first, global);
            } else {
                globals.insert(name.clone(), first);
            }
            self.power_names.entry(first).or_default().insert(name);
        }
    }

    fn finish(mut self) -> Connectivity {
        let mut roots: BTreeMap<usize, usize> = BTreeMap::new();
        for &node in self.point_nodes.values() {
            let root = self.uf.find(node);
            roots.insert(node, root);
        }
        let mut points: BTreeMap<usize, Vec<NetPoint>> = BTreeMap::new();
        for (node, root) in &roots {
            if let Some(point) = self.point_positions.get(node) {
                points.entry(*root).or_default().push(point.clone());
            }
        }
        let mut wire_ids: BTreeMap<usize, BTreeSet<Uuid>> = BTreeMap::new();
        for sheet in &self.data.sheets {
            for wire in &sheet.wires {
                let root = wire
                    .points
                    .first()
                    .and_then(|point| self.point_nodes.get(&point_key(sheet.id, *point)))
                    .and_then(|node| roots.get(node))
                    .copied();
                if let Some(root) = root {
                    wire_ids.entry(root).or_default().insert(wire.id);
                }
            }
        }
        let mut label_ids: BTreeMap<usize, BTreeSet<Uuid>> = BTreeMap::new();
        let mut names: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for sheet in &self.data.sheets {
            for label in &sheet.labels {
                let point = Point::new(label.position.x, label.position.y);
                let root = self
                    .point_nodes
                    .get(&point_key(sheet.id, point))
                    .and_then(|node| roots.get(node))
                    .copied();
                let Some(root) = root else {
                    continue;
                };
                label_ids.entry(root).or_default().insert(label.id);
                names.entry(root).or_default().insert(label.name.clone());
            }
        }
        let mut pins_by_root: BTreeMap<usize, Vec<NetPin>> = BTreeMap::new();
        for (node, pin) in &self.pins {
            let Some(root) = roots.get(node).copied() else {
                continue;
            };
            pins_by_root.entry(root).or_default().push(pin.clone());
        }
        for (&node, power_names) in &self.power_names {
            let root = roots.get(&node).copied().unwrap_or(node);
            names.entry(root).or_default().extend(power_names.iter().cloned());
        }
        let mut all_roots: BTreeSet<usize> = BTreeSet::new();
        all_roots.extend(pins_by_root.keys().copied());
        all_roots.extend(label_ids.keys().copied());
        all_roots.extend(wire_ids.keys().copied());
        let mut nets = Vec::new();
        let mut unnamed = 0usize;
        for root in all_roots {
            let mut pins = pins_by_root.remove(&root).unwrap_or_default();
            pins.sort_by(|a, b| {
                a.reference
                    .cmp(&b.reference)
                    .then(a.pin_number.cmp(&b.pin_number))
                    .then(a.pin_id.cmp(&b.pin_id))
            });
            let mut points = points.remove(&root).unwrap_or_default();
            points.sort_by(|a, b| {
                a.sheet_id.cmp(&b.sheet_id).then(
                    (a.position.x.to_bits(), a.position.y.to_bits())
                        .cmp(&(b.position.x.to_bits(), b.position.y.to_bits())),
                )
            });
            let mut names = names.remove(&root).unwrap_or_default();
            let name = if let Some(name) = names.pop_first() {
                name
            } else if let Some(first) = pins.first() {
                format!("Net-({}-Pad{})", first.reference, first.pin_number)
            } else {
                unnamed += 1;
                format!("Net-(unnamed-{unnamed})")
            };
            let seed = {
                let mut seed = format!("kaicad-derived-net|{name}");
                for point in &points {
                    seed.push_str(&format!(
                        "|{}:{:.4}:{:.4}",
                        point.sheet_id, point.position.x, point.position.y
                    ));
                }
                seed
            };
            let id = Uuid::new_v5(&Uuid::NAMESPACE_OID, seed.as_bytes());
            nets.push(DerivedNet {
                id,
                name,
                pins,
                points,
                wire_ids: wire_ids.remove(&root).unwrap_or_default().into_iter().collect(),
                label_ids: label_ids.remove(&root).unwrap_or_default().into_iter().collect(),
            });
        }
        nets.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        Connectivity { nets }
    }
}

/// Derive deterministic connectivity from schematic geometry.
pub fn derive_connectivity(data: &SchematicData) -> Connectivity {
    Builder::new(data).build()
}

/// Convert derived connectivity into the existing pin/netlist adapter.
///
/// Each resolved library pin receives a synthetic ID derived from its placed
/// component and pin identity, so repeated placements of the same library
/// symbol do not collide in the netlist.
pub fn derive_netlist(data: &SchematicData) -> Netlist {
    let connectivity = derive_connectivity(data);
    let mut symbols = Vec::with_capacity(data.components.len());
    for component in &data.components {
        let Some(library_symbol) = resolve_symbol(data, component) else {
            continue;
        };
        let mut symbol = Symbol {
            id: component.id,
            name: component.reference_designator.clone(),
            library: component.library_id.clone(),
            ..Symbol::default()
        };
        let mut pins = Vec::new();
        for pin in &library_symbol.pins {
            if !pin_applies(pin, component) {
                continue;
            }
            pins.push(Pin {
                id: Uuid::new_v5(
                    &component.id,
                    format!(
                        "kaicad-connectivity-pin|{}|{}|{}",
                        pin.number, pin.source_ordinal, pin.id
                    )
                    .as_bytes(),
                ),
                ..pin.clone()
            });
        }
        symbol.pins = pins;
        symbols.push(symbol);
    }
    let nets: Vec<core::net::Net> = connectivity
        .nets
        .iter()
        .filter(|net| !net.pins.is_empty())
        .map(|net| core::net::Net {
            id: net.id,
            name: net.name.clone(),
            pins: net.pins.iter().map(|pin| pin.pin_id).collect(),
            ..core::net::Net::default()
        })
        .collect();
    generate_netlist(&symbols, &nets)
}

/// Run geometry-aware electrical rule checks.
pub fn run_connectivity_erc(data: &SchematicData) -> ConnectivityErcResult {
    let connectivity = derive_connectivity(data);
    let component_sheet = {
        let root = data
            .sheets
            .iter()
            .find(|sheet| sheet.parent.is_none())
            .or(data.sheets.first())
            .map(|sheet| sheet.id);
        let mut map = BTreeMap::new();
        for sheet in &data.sheets {
            for component in &sheet.components {
                map.insert(*component, sheet.id);
            }
        }
        if let Some(root) = root {
            for component in &data.components {
                map.entry(component.id).or_insert(root);
            }
        }
        map
    };
    let no_connects: BTreeSet<PointKey> = data
        .sheets
        .iter()
        .flat_map(|sheet| {
            sheet.no_connects.iter().map(move |marker| point_key(sheet.id, marker.position))
        })
        .collect();
    let mut violations = Vec::new();
    for net in &connectivity.nets {
        if net.pins.is_empty() || net.pins.len() >= 2 {
            continue;
        }
        let pin = &net.pins[0];
        let sheet_id = component_sheet.get(&pin.component_id).copied();
        let marked = sheet_id
            .is_some_and(|sheet_id| no_connects.contains(&point_key(sheet_id, pin.position)));
        if marked {
            continue;
        }
        violations.push(ConnectivityViolation {
            rule_id: "net-single-pin".to_string(),
            description: format!("net \"{}\" has 1 pin; at least 2 are required", net.name),
            severity: ViolationSeverity::Warning,
            sheet_id,
            position: Some(pin.position),
        });
    }
    // A pin marked no-connect may not also have a multi-pin net.
    for net in &connectivity.nets {
        if net.pins.len() < 2 {
            continue;
        }
        for pin in &net.pins {
            let sheet_id = component_sheet.get(&pin.component_id).copied();
            if sheet_id
                .is_some_and(|sheet_id| no_connects.contains(&point_key(sheet_id, pin.position)))
            {
                violations.push(ConnectivityViolation {
                    rule_id: "no-connect-conflict".to_string(),
                    description: format!(
                        "pin {} on {} is marked no-connect but belongs to net \"{}\"",
                        pin.pin_number, pin.reference, net.name
                    ),
                    severity: ViolationSeverity::Error,
                    sheet_id,
                    position: Some(pin.position),
                });
            }
        }
    }
    // Two output pins on the same net indicate a drive conflict.
    for net in &connectivity.nets {
        let outputs: Vec<&NetPin> = net
            .pins
            .iter()
            .filter(|pin| {
                let Some(component) =
                    data.components.iter().find(|component| component.id == pin.component_id)
                else {
                    return false;
                };
                let Some(symbol) = resolve_symbol(data, component) else {
                    return false;
                };
                symbol.pins.iter().any(|candidate| {
                    candidate.number == pin.pin_number
                        && matches!(candidate.electrical_type, PinType::Output)
                        && pin_applies(candidate, component)
                })
            })
            .collect();
        if outputs.len() > 1 {
            let first = outputs[0];
            violations.push(ConnectivityViolation {
                rule_id: "multiple-output-pins".to_string(),
                description: format!("net \"{}\" connects {} output pins", net.name, outputs.len()),
                severity: ViolationSeverity::Error,
                sheet_id: component_sheet.get(&first.component_id).copied(),
                position: Some(first.position),
            });
        }
    }
    // Duplicate and unannotated references.
    let mut references: BTreeMap<String, Uuid> = BTreeMap::new();
    for component in &data.components {
        let reference = component.reference_designator.trim();
        if reference.is_empty() || reference.contains('?') {
            violations.push(ConnectivityViolation {
                rule_id: "unannotated-reference".to_string(),
                description: format!(
                    "symbol \"{}\" is not annotated",
                    component.reference_designator
                ),
                severity: ViolationSeverity::Warning,
                sheet_id: component_sheet.get(&component.id).copied(),
                position: Some(component.placement.position),
            });
        }
        if !reference.is_empty() && references.insert(reference.to_string(), component.id).is_some()
        {
            violations.push(ConnectivityViolation {
                rule_id: "duplicate-reference".to_string(),
                description: format!("reference \"{reference}\" is used more than once"),
                severity: ViolationSeverity::Error,
                sheet_id: component_sheet.get(&component.id).copied(),
                position: Some(component.placement.position),
            });
        }
    }
    violations.sort_by(|a, b| {
        a.rule_id
            .cmp(&b.rule_id)
            .then(a.sheet_id.cmp(&b.sheet_id))
            .then(
                a.position
                    .map(|point| (point.x.to_bits(), point.y.to_bits()))
                    .cmp(&b.position.map(|point| (point.x.to_bits(), point.y.to_bits()))),
            )
            .then(a.description.cmp(&b.description))
    });
    let valid = !violations.iter().any(|violation| {
        matches!(violation.severity, ViolationSeverity::Error | ViolationSeverity::Critical)
    });
    ConnectivityErcResult { valid, violations }
}

fn resolve_symbol<'a>(data: &'a SchematicData, component: &Component) -> Option<&'a Symbol> {
    let key = component.cache_lib_id();
    data.symbols.iter().find(|symbol| symbol.name == key || symbol.name == component.library_id)
}

fn pin_applies(pin: &Pin, component: &Component) -> bool {
    (pin.unit == 0 || component.placement.unit == 0 || pin.unit == component.placement.unit)
        && (pin.body_style == 0
            || component.placement.body_style == 0
            || pin.body_style == component.placement.body_style)
}
