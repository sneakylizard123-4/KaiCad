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
use core::sheet::{DirectiveLabel, Label, LabelType, RuleArea, Sheet};
use core::symbol::{Pin, PinType, Symbol};
use uuid::Uuid;

use crate::erc::ViolationSeverity;
use crate::netlist::{Netlist, escape_token, generate_netlist};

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

/// Design-class assignments resolved from directive labels, rule areas and
/// component class fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ClassAssignments {
    /// Sorted class names keyed by derived-net ID.
    #[serde(default)]
    pub net_classes: BTreeMap<Uuid, Vec<String>>,
    /// Sorted class names keyed by component ID.
    #[serde(default)]
    pub component_classes: BTreeMap<Uuid, Vec<String>>,
}

impl ClassAssignments {
    /// Class names assigned to a derived net.
    pub fn for_net(&self, net_id: Uuid) -> &[String] {
        self.net_classes.get(&net_id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Class names assigned to a component.
    pub fn for_component(&self, component_id: Uuid) -> &[String] {
        self.component_classes.get(&component_id).map(Vec::as_slice).unwrap_or(&[])
    }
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

/// Rule IDs emitted by [`run_connectivity_erc`] with their default severities.
pub const CONNECTIVITY_ERC_RULES: &[(&str, ViolationSeverity)] = &[
    ("pin_not_connected", ViolationSeverity::Error),
    ("pin_not_driven", ViolationSeverity::Error),
    ("power_pin_not_driven", ViolationSeverity::Error),
    ("pin_to_pin", ViolationSeverity::Error),
    ("no_connect_connected", ViolationSeverity::Warning),
    ("no_connect_dangling", ViolationSeverity::Warning),
    ("multiple_net_names", ViolationSeverity::Warning),
    ("isolated_pin_label", ViolationSeverity::Warning),
    ("label_dangling", ViolationSeverity::Error),
    ("label_multiple_wires", ViolationSeverity::Warning),
    ("bus_definition_conflict", ViolationSeverity::Error),
    ("bus_to_bus_conflict", ViolationSeverity::Error),
    ("bus_to_net_conflict", ViolationSeverity::Error),
    ("net_not_bus_member", ViolationSeverity::Warning),
    ("unconnected_wire_endpoint", ViolationSeverity::Warning),
    ("unannotated", ViolationSeverity::Error),
    ("duplicate_reference", ViolationSeverity::Error),
    ("duplicate_sheet_names", ViolationSeverity::Error),
    ("empty_label_name", ViolationSeverity::Error),
    ("empty_power_value", ViolationSeverity::Error),
    ("field_name_whitespace", ViolationSeverity::Warning),
    ("wired_implicit_power", ViolationSeverity::Warning),
    ("endpoint_off_grid", ViolationSeverity::Warning),
    ("ground_pin_not_ground", ViolationSeverity::Warning),
    ("similar_labels", ViolationSeverity::Warning),
    ("similar_power", ViolationSeverity::Warning),
    ("similar_label_and_power", ViolationSeverity::Warning),
    ("same_local_global_label", ViolationSeverity::Warning),
    ("same_local_global_power", ViolationSeverity::Warning),
    ("undefined_netclass", ViolationSeverity::Error),
];

/// Apply per-rule severity overrides to a connectivity ERC result.
///
/// A `None` override ignores the rule and removes its findings. `Some` replaces
/// the finding severity. The violation order stays deterministic.
pub fn apply_erc_severity_overrides(
    mut result: ConnectivityErcResult,
    overrides: &BTreeMap<String, Option<ViolationSeverity>>,
) -> ConnectivityErcResult {
    if overrides.is_empty() {
        return result;
    }
    result.violations.retain_mut(|violation| match overrides.get(&violation.rule_id) {
        Some(None) => false,
        Some(Some(severity)) => {
            violation.severity = *severity;
            true
        }
        None => true,
    });
    result.valid = !result.violations.iter().any(|violation| {
        matches!(violation.severity, ViolationSeverity::Error | ViolationSeverity::Critical)
    });
    result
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

fn point_on_polyline(point: Point, points: &[Point]) -> bool {
    match points {
        [] => false,
        [single] => point.distance_to(single) <= 1e-4,
        _ => points.windows(2).any(|segment| point_on_segment(point, segment[0], segment[1])),
    }
}

const MAX_BUS_MEMBERS: usize = 1024;
const MAX_BUS_NESTING: usize = 16;

/// Alias table keyed by trimmed alias name with source member text.
type BusAliasMap = BTreeMap<String, Vec<String>>;

/// Expand a KiCad bus label into its signal member names.
///
/// Vector buses such as `DATA[0..3]` expand to `DATA0` through `DATA3`.
/// Group buses such as `CTRL{EN RST}` expand to `CTRL.EN` and `CTRL.RST`;
/// unnamed groups such as `{EN RST}` expand to `EN` and `RST`. Markup wrappers
/// such as `D_{[1..2]}` and `~{LATCH}` are removed before expansion. Returns
/// `None` when the text is not a valid bus label or expands to too many names.
pub fn parse_bus_members(name: &str) -> Option<Vec<String>> {
    parse_bus_members_with_aliases(name, &BusAliasMap::new())
}

/// Expand a bus label using schematic bus alias definitions.
///
/// `aliases` maps alias names to their member expressions. An alias is used
/// inside group braces, for example `{USB}` or `USB1{USB}`. Alias cycles and
/// expansions over 1024 members are rejected with `None`.
pub fn parse_bus_members_with_aliases(
    name: &str,
    aliases: &BTreeMap<String, Vec<String>>,
) -> Option<Vec<String>> {
    let aliases: BusAliasMap = aliases
        .iter()
        .map(|(name, members)| {
            (
                name.trim().to_string(),
                members
                    .iter()
                    .map(|member| member.trim().to_string())
                    .filter(|member| !member.is_empty())
                    .collect(),
            )
        })
        .collect();
    let mut visiting = BTreeSet::new();
    parse_bus_expression(name, &aliases, &mut visiting, 0)
}

fn parse_bus_expression(
    source: &str,
    aliases: &BusAliasMap,
    visiting: &mut BTreeSet<String>,
    depth: usize,
) -> Option<Vec<String>> {
    if depth > MAX_BUS_NESTING {
        return None;
    }
    let stripped = strip_bus_markup(source.trim())?;
    let source = stripped.trim();
    if source.len() < 2 {
        return None;
    }
    if source.ends_with(']') {
        return parse_vector_bus(source);
    }
    if source.ends_with('}') {
        return parse_group_bus(source, aliases, visiting, depth);
    }
    None
}

fn parse_vector_bus(source: &str) -> Option<Vec<String>> {
    let open = source.find('[')?;
    let prefix_raw = source[..open].trim();
    if prefix_raw.contains(['{', '}', '[', ']']) {
        return None;
    }
    let prefix = decode_bus_literal(prefix_raw)?;
    if prefix.is_empty() {
        return None;
    }
    let inside = &source[open + 1..source.len() - 1];
    let (start, end) = inside.split_once("..")?;
    if end.contains("..") {
        return None;
    }
    let start: i64 = start.trim().parse().ok()?;
    let end: i64 = end.trim().parse().ok()?;
    if start < 0 || end < 0 {
        return None;
    }
    let count = end.abs_diff(start).saturating_add(1) as usize;
    if count == 0 || count > MAX_BUS_MEMBERS {
        return None;
    }
    let mut members = Vec::with_capacity(count);
    let step = if end >= start { 1 } else { -1 };
    let mut value = start;
    loop {
        members.push(format!("{prefix}{value}"));
        if value == end {
            break;
        }
        value += step;
    }
    Some(members)
}

fn parse_group_bus(
    source: &str,
    aliases: &BusAliasMap,
    visiting: &mut BTreeSet<String>,
    depth: usize,
) -> Option<Vec<String>> {
    let open = group_open_index(source)?;
    let prefix_raw = source[..open].trim();
    if prefix_raw.contains(['{', '}', '[', ']']) {
        return None;
    }
    let prefix = decode_bus_literal(prefix_raw)?;
    let inside = &source[open + 1..source.len() - 1];
    let tokens = split_group_tokens(inside)?;
    if tokens.is_empty() {
        return None;
    }
    let mut members = Vec::new();
    for token in tokens {
        let literal = decode_bus_literal(&token)?;
        if literal.is_empty() {
            return None;
        }
        let expanded = if let Some(expansion) = expand_alias(&literal, aliases, visiting, depth)? {
            expansion
        } else if token.trim().ends_with(']') || token.trim().ends_with('}') {
            parse_bus_expression(&token, aliases, visiting, depth + 1)?
        } else {
            vec![literal]
        };
        for member in expanded {
            let full = if prefix.is_empty() { member } else { format!("{prefix}.{member}") };
            members.push(full);
            if members.len() > MAX_BUS_MEMBERS {
                return None;
            }
        }
    }
    (!members.is_empty()).then_some(members)
}

/// Return `Some(members)` when `name` is an alias, `Some(None)` when it is
/// not, and `None` when an alias cycle or oversized expansion is invalid.
fn expand_alias(
    name: &str,
    aliases: &BusAliasMap,
    visiting: &mut BTreeSet<String>,
    depth: usize,
) -> Option<Option<Vec<String>>> {
    let Some(source_members) = aliases.get(name) else {
        return Some(None);
    };
    if !visiting.insert(name.to_string()) {
        return None;
    }
    let mut members = Vec::new();
    for raw in source_members {
        let stripped = strip_bus_markup(raw.trim())?;
        let raw = stripped.trim();
        if raw.is_empty() {
            return None;
        }
        let expanded = if raw.ends_with(']') || raw.ends_with('}') {
            parse_bus_expression(raw, aliases, visiting, depth + 1)?
        } else {
            vec![decode_bus_literal(raw)?]
        };
        members.extend(expanded);
        if members.len() > MAX_BUS_MEMBERS {
            return None;
        }
    }
    visiting.remove(name);
    Some(Some(members))
}

/// Find the opening brace of a group label whose closing brace ends `source`.
fn group_open_index(source: &str) -> Option<usize> {
    let mut quote = false;
    let mut escape = false;
    let mut depth = 0usize;
    let mut open = None;
    for (index, character) in source.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if character == '\\' {
            escape = true;
            continue;
        }
        if character == '"' {
            quote = !quote;
            continue;
        }
        if quote {
            continue;
        }
        match character {
            '{' => {
                if depth == 0 && open.is_none() {
                    open = Some(index);
                }
                depth += 1;
            }
            '}' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
                if depth == 0 && index + 1 != source.len() {
                    return None;
                }
            }
            _ => {}
        }
    }
    if quote || escape || depth != 0 { None } else { open }
}

fn split_group_tokens(inside: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = false;
    let mut escape = false;
    let mut brace_depth = 0usize;
    for character in inside.chars() {
        if escape {
            current.push('\\');
            current.push(character);
            escape = false;
            continue;
        }
        if character == '\\' {
            escape = true;
            continue;
        }
        if character == '"' {
            quote = !quote;
            current.push(character);
            continue;
        }
        if quote {
            current.push(character);
            continue;
        }
        match character {
            '{' => {
                brace_depth += 1;
                current.push(character);
            }
            '}' => {
                brace_depth = brace_depth.checked_sub(1)?;
                current.push(character);
            }
            character if character.is_whitespace() && brace_depth == 0 => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(character),
        }
    }
    if escape || quote || brace_depth != 0 {
        return None;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Some(tokens)
}

fn decode_bus_literal(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some(String::new());
    }
    let text = if trimmed.starts_with('"') {
        if trimmed.len() < 2 || !trimmed.ends_with('"') {
            return None;
        }
        &trimmed[1..trimmed.len() - 1]
    } else {
        if trimmed.contains('"') {
            return None;
        }
        trimmed
    };
    let mut output = String::new();
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            output.push(characters.next()?);
        } else {
            output.push(character);
        }
    }
    Some(output)
}

/// Remove bus-text markup wrappers while keeping their visible content.
fn strip_bus_markup(source: &str) -> Option<String> {
    let characters: Vec<char> = source.chars().collect();
    let mut output = String::with_capacity(source.len());
    let mut stack: Vec<bool> = Vec::new();
    let mut quote = false;
    let mut escape = false;
    let mut index = 0usize;
    while index < characters.len() {
        let character = characters[index];
        if escape {
            output.push(character);
            escape = false;
            index += 1;
            continue;
        }
        if character == '\\' {
            output.push(character);
            escape = true;
            index += 1;
            continue;
        }
        if character == '"' {
            quote = !quote;
            output.push(character);
            index += 1;
            continue;
        }
        if quote {
            output.push(character);
            index += 1;
            continue;
        }
        if matches!(character, '~' | '_' | '^') && characters.get(index + 1) == Some(&'{') {
            stack.push(true);
            index += 2;
            continue;
        }
        match character {
            '{' => {
                stack.push(false);
                output.push(character);
            }
            '}' => match stack.pop() {
                Some(true) => {}
                Some(false) | None => output.push(character),
            },
            _ => output.push(character),
        }
        index += 1;
    }
    if quote || escape || !stack.is_empty() { None } else { Some(output) }
}

fn is_bus_label_name(name: &str, aliases: &BusAliasMap) -> bool {
    parse_bus_members_with_aliases(name, aliases).is_some()
}

fn label_priority(label_type: LabelType) -> u8 {
    match label_type {
        LabelType::Power => 0,
        LabelType::Global => 1,
        LabelType::Hierarchical => 2,
        LabelType::Local => 3,
    }
}

fn connected_bus_groups(sheet: &Sheet) -> Vec<Vec<usize>> {
    if sheet.buses.is_empty() {
        return Vec::new();
    }
    let mut uf = UnionFind::new();
    for _ in &sheet.buses {
        uf.add();
    }
    for first in 0..sheet.buses.len() {
        for second in (first + 1)..sheet.buses.len() {
            let touches = sheet.buses[first]
                .points
                .iter()
                .any(|point| point_on_polyline(*point, &sheet.buses[second].points))
                || sheet.buses[second]
                    .points
                    .iter()
                    .any(|point| point_on_polyline(*point, &sheet.buses[first].points));
            if touches {
                uf.union(first, second);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for index in 0..sheet.buses.len() {
        groups.entry(uf.find(index)).or_default().push(index);
    }
    groups.into_values().collect()
}

/// Find bus labels attached to one connected bus group and expand them.
fn network_bus_labels<'a>(
    sheet: &'a Sheet,
    group: &[usize],
    aliases: &BusAliasMap,
) -> Vec<(&'a Label, Vec<String>)> {
    sheet
        .labels
        .iter()
        .filter_map(|label| {
            let members = parse_bus_members_with_aliases(&label.name, aliases)?;
            let position = Point::new(label.position.x, label.position.y);
            let attached =
                group.iter().any(|index| point_on_polyline(position, &sheet.buses[*index].points));
            attached.then_some((label, members))
        })
        .collect()
}

fn primary_bus_members<'a>(
    labels: &'a [(&Label, Vec<String>)],
) -> Option<(&'a Label, &'a Vec<String>)> {
    labels
        .iter()
        .min_by_key(|(label, _)| label_priority(label.label_type))
        .map(|(label, members)| (*label, members))
}

/// Expand the bus members connected to a bus line on a sheet.
///
/// The search follows graphically connected bus segments, considers bus alias
/// definitions from every loaded sheet, and returns the members of the
/// highest-priority attached bus label (power, global, hierarchical, local).
pub fn bus_members_for_bus(
    data: &SchematicData,
    sheet_id: Uuid,
    bus_id: Uuid,
) -> Option<Vec<String>> {
    let sheet = data.sheets.iter().find(|sheet| sheet.id == sheet_id)?;
    let index = sheet.buses.iter().position(|bus| bus.id == bus_id)?;
    let aliases = collect_bus_aliases(data);
    let group = connected_bus_groups(sheet).into_iter().find(|group| group.contains(&index))?;
    let labels = network_bus_labels(sheet, &group, &aliases);
    primary_bus_members(&labels).map(|(_, members)| members.clone())
}

fn collect_bus_aliases(data: &SchematicData) -> BusAliasMap {
    let mut aliases = BusAliasMap::new();
    for sheet in &data.sheets {
        for alias in &sheet.bus_aliases {
            let name = alias.name.trim();
            if name.is_empty() {
                continue;
            }
            aliases.entry(name.to_string()).or_insert_with(|| {
                alias
                    .members
                    .iter()
                    .map(|member| member.trim().to_string())
                    .filter(|member| !member.is_empty())
                    .collect()
            });
        }
    }
    aliases
}

fn bus_alias_conflict_violations(data: &SchematicData) -> Vec<ConnectivityViolation> {
    let mut definitions: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    let mut violations = Vec::new();
    for sheet in &data.sheets {
        for alias in &sheet.bus_aliases {
            let name = alias.name.trim();
            if name.is_empty() {
                continue;
            }
            let mut members: Vec<String> = alias
                .members
                .iter()
                .map(|member| member.trim().to_string())
                .filter(|member| !member.is_empty())
                .collect();
            members.sort();
            if let Some((first_sheet, first_members)) = definitions.get(name) {
                if first_members != &members {
                    violations.push(ConnectivityViolation {
                        rule_id: "bus_definition_conflict".to_string(),
                        description: format!(
                            "Bus alias {name} has conflicting definitions in {first_sheet} and {}",
                            sheet.name
                        ),
                        severity: ViolationSeverity::Error,
                        sheet_id: Some(sheet.id),
                        position: Some(Point::new(0.0, 0.0)),
                    });
                }
            } else {
                definitions.insert(name.to_string(), (sheet.name.clone(), members));
            }
        }
    }
    violations
}

struct Builder<'a> {
    data: &'a SchematicData,
    uf: UnionFind,
    point_nodes: BTreeMap<PointKey, usize>,
    point_positions: BTreeMap<usize, NetPoint>,
    pins: Vec<(usize, NetPin)>,
    component_sheet: BTreeMap<Uuid, Uuid>,
    power_names: BTreeMap<usize, BTreeSet<String>>,
    sheet_paths: BTreeMap<Uuid, String>,
    bus_aliases: BusAliasMap,
    bus_names: BTreeMap<usize, BTreeSet<(u8, String)>>,
}

/// Net-name precedence: lower values win, as in KiCad.
const PRIORITY_POWER: u8 = 0;
const PRIORITY_GLOBAL: u8 = 1;
const PRIORITY_HIERARCHICAL: u8 = 2;
const PRIORITY_LOCAL: u8 = 3;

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
            sheet_paths: BTreeMap::new(),
            bus_aliases: collect_bus_aliases(data),
            bus_names: BTreeMap::new(),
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
        let mut sheet_paths = BTreeMap::new();
        if let Some(root) = root_sheet_id {
            sheet_paths.insert(root, String::new());
        }
        loop {
            let mut added = false;
            for sheet in &sheets {
                if sheet_paths.contains_key(&sheet.id) {
                    continue;
                }
                let Some(parent) = sheet.parent else {
                    continue;
                };
                if let Some(parent_path) = sheet_paths.get(&parent).cloned() {
                    let path = format!("{parent_path}/{}", sheet.name);
                    sheet_paths.insert(sheet.id, path);
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
        self.sheet_paths = sheet_paths;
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
        self.connect_bus_members(&sheets);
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
            if is_bus_label_name(&label.name, &self.bus_aliases) {
                continue;
            }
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
                let (pin_name, _) = effective_pin(pin, component);
                self.pins.push((
                    node,
                    NetPin {
                        component_id: component.id,
                        reference: component.reference_designator.clone(),
                        pin_number: pin.number.clone(),
                        pin_name,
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
            if is_bus_label_name(&label.name, &self.bus_aliases) {
                continue;
            }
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
            if is_bus_label_name(&label.name, &self.bus_aliases) {
                continue;
            }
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
                if !matches!(label.label_type, LabelType::Global | LabelType::Power)
                    || is_bus_label_name(&label.name, &self.bus_aliases)
                {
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
                if label.label_type != LabelType::Hierarchical
                    || is_bus_label_name(&label.name, &self.bus_aliases)
                {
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
                if matches!(label.label_type, LabelType::Global | LabelType::Power)
                    && !is_bus_label_name(&label.name, &self.bus_aliases)
                {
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
        // An invisible power input pin on a non-power symbol creates an
        // implicit global net named after the pin.
        for component in &self.data.components {
            let Some(symbol) = resolve_symbol(self.data, component) else {
                continue;
            };
            if symbol.power {
                continue;
            }
            let Some(sheet_id) = self.component_sheet.get(&component.id).copied() else {
                continue;
            };
            for pin in &symbol.pins {
                if !pin_applies(pin, component) || pin.visible {
                    continue;
                }
                let (pin_name, electrical_type) = effective_pin(pin, component);
                if !matches!(electrical_type, PinType::Power) || pin_name.trim().is_empty() {
                    continue;
                }
                let Some(position) = component.placement.pin_connection(pin) else {
                    continue;
                };
                let Some(&node) = self.point_nodes.get(&point_key(sheet_id, position)) else {
                    continue;
                };
                if let Some(&global) = globals.get(&pin_name) {
                    self.uf.union(global, node);
                } else {
                    globals.insert(pin_name.clone(), node);
                }
                self.power_names.entry(node).or_default().insert(pin_name);
            }
        }
    }

    /// Connect bus-entry wires that name a member to synthesized member nets.
    ///
    /// Global bus member nets share one node across sheets; local and
    /// hierarchical member nets stay on their own sheet. Member nets with no
    /// attached label, wire or pin are not emitted by `finish`.
    fn connect_bus_members(&mut self, sheets: &[Sheet]) {
        let mut member_nodes: BTreeMap<(Option<Uuid>, String), usize> = BTreeMap::new();
        for sheet in sheets {
            if sheet.buses.is_empty() {
                continue;
            }
            let sheet_path = self.sheet_paths.get(&sheet.id).cloned().unwrap_or_default();
            for group in connected_bus_groups(sheet) {
                let labels = network_bus_labels(sheet, &group, &self.bus_aliases);
                let Some((primary_label, members)) = primary_bus_members(&labels) else {
                    continue;
                };
                let global =
                    matches!(primary_label.label_type, LabelType::Global | LabelType::Power);
                let scope = if global { None } else { Some(sheet.id) };
                for member in members {
                    let node = *member_nodes
                        .entry((scope, member.clone()))
                        .or_insert_with(|| self.uf.add());
                    let (priority, name) = match primary_label.label_type {
                        LabelType::Power => (PRIORITY_POWER, member.clone()),
                        LabelType::Global => (PRIORITY_GLOBAL, member.clone()),
                        LabelType::Hierarchical => {
                            (PRIORITY_HIERARCHICAL, format!("{sheet_path}/{member}"))
                        }
                        LabelType::Local => (PRIORITY_LOCAL, format!("{sheet_path}/{member}")),
                    };
                    self.bus_names.entry(node).or_default().insert((priority, name));
                }
                for entry in &sheet.bus_entries {
                    let start_on_bus = group.iter().any(|index| {
                        point_on_polyline(entry.position, &sheet.buses[*index].points)
                    });
                    let end_on_bus = group
                        .iter()
                        .any(|index| point_on_polyline(entry.end(), &sheet.buses[*index].points));
                    if start_on_bus == end_on_bus {
                        continue;
                    }
                    let wire_endpoint = if start_on_bus { entry.end() } else { entry.position };
                    for wire in &sheet.wires {
                        if !point_on_polyline(wire_endpoint, &wire.points) {
                            continue;
                        }
                        for label in &sheet.labels {
                            if is_bus_label_name(&label.name, &self.bus_aliases) {
                                continue;
                            }
                            let label_point = Point::new(label.position.x, label.position.y);
                            if !point_on_polyline(label_point, &wire.points)
                                || !members.iter().any(|member| member == &label.name)
                            {
                                continue;
                            }
                            let Some(&member_node) = member_nodes.get(&(scope, label.name.clone()))
                            else {
                                continue;
                            };
                            let Some(&label_node) =
                                self.point_nodes.get(&point_key(sheet.id, label_point))
                            else {
                                continue;
                            };
                            self.uf.union(member_node, label_node);
                        }
                    }
                }
            }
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
        let mut names: BTreeMap<usize, BTreeMap<String, u8>> = BTreeMap::new();
        for sheet in &self.data.sheets {
            let sheet_path = self.sheet_paths.get(&sheet.id).map(String::as_str).unwrap_or("");
            for label in &sheet.labels {
                if is_bus_label_name(&label.name, &self.bus_aliases) {
                    continue;
                }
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
                let (priority, name) = match label.label_type {
                    LabelType::Power => (PRIORITY_POWER, label.name.clone()),
                    LabelType::Global => (PRIORITY_GLOBAL, label.name.clone()),
                    LabelType::Hierarchical => {
                        (PRIORITY_HIERARCHICAL, format!("{sheet_path}/{}", label.name))
                    }
                    LabelType::Local => (PRIORITY_LOCAL, format!("{sheet_path}/{}", label.name)),
                };
                names.entry(root).or_default().entry(name).or_insert(priority);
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
            for name in power_names {
                names.entry(root).or_default().insert(name.clone(), PRIORITY_POWER);
            }
        }
        for (&node, bus_names) in &self.bus_names {
            let root = self.uf.find(node);
            for (priority, name) in bus_names {
                names.entry(root).or_default().insert(name.clone(), *priority);
            }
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
            let names = names.remove(&root).unwrap_or_default();
            let name = if let Some((name, _)) =
                names.into_iter().min_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)))
            {
                name
            } else if let Some(first) = pins.first() {
                if pins.len() == 1 {
                    format!("unconnected-({}-Pad{})", first.reference, first.pin_number)
                } else {
                    format!("Net-({}-Pad{})", first.reference, first.pin_number)
                }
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

/// Resolve net-class and component-class assignments from the schematic.
///
/// A directive label on a rule-area border applies to every wire, bus, label,
/// pin or net point that crosses or lies inside that area. Component classes
/// also apply to enclosed symbols. A directive label not attached to a rule
/// area applies its net class to the net under its anchor. Symbol
/// `Component Class` properties always apply to that symbol.
pub fn derive_class_assignments(data: &SchematicData) -> ClassAssignments {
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
    let mut net_classes: BTreeMap<Uuid, BTreeSet<String>> = BTreeMap::new();
    let mut component_classes: BTreeMap<Uuid, BTreeSet<String>> = BTreeMap::new();
    for sheet in &data.sheets {
        for directive in &sheet.directive_labels {
            let attached_areas: Vec<&RuleArea> = sheet
                .rule_areas
                .iter()
                .filter(|area| point_on_polygon_border(directive.position, &area.points, 1e-4))
                .collect();
            let net_class = directive.net_class().trim();
            if attached_areas.is_empty() && !net_class.is_empty() {
                if let Some(net_id) = net_at_directive(&connectivity, sheet, directive.position) {
                    net_classes.entry(net_id).or_default().insert(net_class.to_string());
                }
            }
            for area in attached_areas {
                let area_net_classes: Vec<&str> = sheet
                    .directive_labels
                    .iter()
                    .filter(|label| point_on_polygon_border(label.position, &area.points, 1e-4))
                    .map(|label| label.net_class().trim())
                    .filter(|name| !name.is_empty())
                    .collect();
                let area_component_classes: Vec<&str> = sheet
                    .directive_labels
                    .iter()
                    .filter(|label| point_on_polygon_border(label.position, &area.points, 1e-4))
                    .map(|label| label.component_class().trim())
                    .filter(|name| !name.is_empty())
                    .collect();
                if !area_net_classes.is_empty() {
                    for net in &connectivity.nets {
                        let covered = net.points.iter().any(|point| {
                            point.sheet_id == sheet.id
                                && point_covered_by_area(point.position, area)
                        }) || net.wire_ids.iter().any(|wire_id| {
                            sheet.wires.iter().any(|wire| {
                                wire.id == *wire_id && polyline_covered_by_area(&wire.points, area)
                            })
                        }) || net.pins.iter().any(|pin| {
                            component_sheet.get(&pin.component_id) == Some(&sheet.id)
                                && point_covered_by_area(pin.position, area)
                        });
                        if covered {
                            net_classes
                                .entry(net.id)
                                .or_default()
                                .extend(area_net_classes.iter().map(|name| (*name).to_string()));
                        }
                    }
                }
                if !area_component_classes.is_empty() {
                    for component in data
                        .components
                        .iter()
                        .filter(|component| component_sheet.get(&component.id) == Some(&sheet.id))
                    {
                        let mut covered = point_covered_by_area(component.placement.position, area);
                        if !covered && let Some(symbol) = resolve_symbol(data, component) {
                            covered = symbol.pins.iter().any(|pin| {
                                pin_applies(pin, component)
                                    && component
                                        .placement
                                        .pin_connection(pin)
                                        .is_some_and(|point| point_covered_by_area(point, area))
                            });
                        }
                        if covered {
                            component_classes.entry(component.id).or_default().extend(
                                area_component_classes.iter().map(|name| (*name).to_string()),
                            );
                        }
                    }
                }
            }
        }
    }
    for component in &data.components {
        for property in &component.properties {
            if DirectiveLabel::is_component_class_field(&property.name) {
                let value = property.value.trim();
                if !value.is_empty() {
                    component_classes.entry(component.id).or_default().insert(value.to_string());
                }
            }
        }
    }
    ClassAssignments {
        net_classes: net_classes
            .into_iter()
            .map(|(id, values)| (id, values.into_iter().collect()))
            .collect(),
        component_classes: component_classes
            .into_iter()
            .map(|(id, values)| (id, values.into_iter().collect()))
            .collect(),
    }
}

fn net_at_directive(connectivity: &Connectivity, sheet: &Sheet, position: Point) -> Option<Uuid> {
    if let Some(net) = connectivity.net_at_point(sheet.id, position) {
        return Some(net.id);
    }
    for wire in &sheet.wires {
        if point_on_polyline(position, &wire.points)
            && let Some(net) = connectivity.nets.iter().find(|net| net.wire_ids.contains(&wire.id))
        {
            return Some(net.id);
        }
    }
    None
}

fn point_on_polygon_border(point: Point, points: &[Point], tolerance: f64) -> bool {
    if points.len() < 2 {
        return false;
    }
    (0..points.len()).any(|index| {
        let start = points[index];
        let end = points[(index + 1) % points.len()];
        point.distance_to_segment(&start, &end) <= tolerance
    })
}

fn point_in_polygon(point: Point, points: &[Point]) -> bool {
    if points.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = points[points.len() - 1];
    for &current in points {
        let crosses = (current.y > point.y) != (previous.y > point.y)
            && point.x
                < (previous.x - current.x) * (point.y - current.y) / (previous.y - current.y)
                    + current.x;
        if crosses {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

fn point_covered_by_area(point: Point, area: &RuleArea) -> bool {
    point_on_polygon_border(point, &area.points, 1e-4) || point_in_polygon(point, &area.points)
}

fn segments_cross(
    first_start: Point,
    first_end: Point,
    second_start: Point,
    second_end: Point,
) -> bool {
    let orientation =
        |a: Point, b: Point, c: Point| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let o1 = orientation(first_start, first_end, second_start);
    let o2 = orientation(first_start, first_end, second_end);
    let o3 = orientation(second_start, second_end, first_start);
    let o4 = orientation(second_start, second_end, first_end);
    (o1 * o2 < 0.0) && (o3 * o4 < 0.0)
}

fn polyline_covered_by_area(points: &[Point], area: &RuleArea) -> bool {
    if points.iter().any(|point| point_covered_by_area(*point, area)) {
        return true;
    }
    if points.len() < 2 || area.points.len() < 3 {
        return false;
    }
    points.windows(2).any(|segment| {
        (0..area.points.len()).any(|index| {
            segments_cross(
                segment[0],
                segment[1],
                area.points[index],
                area.points[(index + 1) % area.points.len()],
            )
        })
    })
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
        // KiCad excludes power symbols from netlist components and nodes.
        if library_symbol.power {
            continue;
        }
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

/// Render a KiCad S-expression netlist with full component, library and net metadata.
///
/// The output follows KiCad's version E netlist structure: design sheets, components
/// with field and library source data, library parts, libraries and nets with pin
/// types. Generation is deterministic and never reads the clock or environment.
pub fn export_kicad_netlist(data: &SchematicData) -> String {
    let netlist = derive_netlist(data);
    let mut output = String::new();
    output.push_str("(export (version \"E\")\n");
    write_export_design(&mut output, data);

    let export_sheets = export_sheet_paths(data);
    let mut net_symbols: Vec<&Symbol> = netlist.symbols.iter().collect();
    net_symbols.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    let mut pin_info: BTreeMap<Uuid, ExportPinNode> = BTreeMap::new();
    let mut libparts: BTreeMap<(String, String), Option<&Symbol>> = BTreeMap::new();
    let mut libraries: BTreeSet<String> = BTreeSet::new();

    if net_symbols.is_empty() {
        output.push_str("  (components)\n");
    } else {
        output.push_str("  (components\n");
        for net_symbol in &net_symbols {
            let component = data.components.iter().find(|component| component.id == net_symbol.id);
            let lib_symbol = component.and_then(|component| resolve_symbol(data, component));
            let library_id = component.map(|component| component.library_id.as_str()).unwrap_or("");
            let (lib, part) = match library_id.split_once(':') {
                Some((lib, part)) => (lib.to_string(), part.to_string()),
                None => (String::new(), library_id.to_string()),
            };
            if !lib.is_empty() {
                libraries.insert(lib.clone());
            }
            libparts.entry((lib.clone(), part.clone())).or_insert(lib_symbol);

            let value = component_property(component, lib_symbol, "Value");
            let description = component_property(component, lib_symbol, "Description");
            let sheet = component
                .and_then(|component| {
                    data.sheets.iter().find(|sheet| sheet.components.contains(&component.id))
                })
                .or_else(|| data.sheets.iter().find(|sheet| sheet.parent.is_none()))
                .or_else(|| data.sheets.first());
            let (sheet_names, sheet_tstamps) = sheet
                .and_then(|sheet| export_sheets.iter().find(|item| item.id == sheet.id))
                .map(|item| (item.names.clone(), item.tstamps.clone()))
                .unwrap_or(("/".to_string(), "/".to_string()));
            write_export_component(
                &mut output,
                net_symbol,
                component,
                lib_symbol,
                &lib,
                &part,
                &value,
                &description,
                sheet,
                &sheet_names,
                &sheet_tstamps,
            );
            for pin in &net_symbol.pins {
                let (name, electrical_type) = lib_symbol
                    .and_then(|symbol| {
                        symbol
                            .pins
                            .iter()
                            .find(|candidate| {
                                candidate.number == pin.number
                                    && candidate.source_ordinal == pin.source_ordinal
                            })
                            .map(|candidate| {
                                component
                                    .map(|component| effective_pin(candidate, component))
                                    .unwrap_or_else(|| {
                                        (candidate.name.clone(), candidate.electrical_type)
                                    })
                            })
                    })
                    .unwrap_or_else(|| (pin.name.clone(), pin.electrical_type));
                pin_info.insert(
                    pin.id,
                    ExportPinNode {
                        reference: net_symbol.name.clone(),
                        number: pin.number.clone(),
                        name,
                        electrical_type,
                    },
                );
            }
        }
        output.push_str("  )\n");
    }

    output.push_str("  (groups)\n  (variants)\n");
    write_export_libparts(&mut output, &libparts);
    if libraries.is_empty() {
        output.push_str("  (libraries)\n");
    } else {
        output.push_str("  (libraries\n");
        for library in &libraries {
            output.push_str(&format!(
                "    (library (logical {}) (uri \"\"))\n",
                quote_export(library)
            ));
        }
        output.push_str("  )\n");
    }

    let mut nets: Vec<&core::net::Net> = netlist.nets.iter().collect();
    nets.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    if nets.is_empty() {
        output.push_str("  (nets)\n");
    } else {
        output.push_str("  (nets\n");
        for (index, net) in nets.iter().enumerate() {
            output.push_str(&format!(
                "    (net (code \"{}\") (name {}) (class \"Default\")\n",
                index + 1,
                quote_export(&net.name)
            ));
            let mut nodes: Vec<&ExportPinNode> =
                net.pins.iter().filter_map(|pin_id| pin_info.get(pin_id)).collect();
            nodes.sort_by(|a, b| {
                a.reference
                    .cmp(&b.reference)
                    .then(a.number.cmp(&b.number))
                    .then(a.name.cmp(&b.name))
            });
            for node in nodes {
                output.push_str("      (node\n");
                output.push_str(&format!(
                    "        (ref {}) (pin {}) (pintype \"{}\")\n",
                    quote_export(&node.reference),
                    quote_export(&node.number),
                    kicad_pin_type(node.electrical_type)
                ));
                if !node.name.is_empty() && node.name != "~" {
                    output
                        .push_str(&format!("        (pinfunction {})\n", quote_export(&node.name)));
                }
                output.push_str("      )\n");
            }
            output.push_str("    )\n");
        }
        output.push_str("  )\n");
    }
    output.push_str(")\n");
    output
}

#[derive(Debug)]
struct ExportSheet {
    id: Uuid,
    number: usize,
    names: String,
    tstamps: String,
}

#[derive(Debug)]
struct ExportPinNode {
    reference: String,
    number: String,
    name: String,
    electrical_type: PinType,
}

fn export_sheet_paths(data: &SchematicData) -> Vec<ExportSheet> {
    let Some(root) =
        data.sheets.iter().find(|sheet| sheet.parent.is_none()).or(data.sheets.first())
    else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut visited = BTreeSet::new();
    let mut stack = vec![(root.id, "/".to_string(), "/".to_string())];
    while let Some((id, names, tstamps)) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        let Some(sheet) = data.sheets.iter().find(|sheet| sheet.id == id) else {
            continue;
        };
        result.push(ExportSheet { id, number: result.len() + 1, names, tstamps });
        let (parent_names, parent_tstamps) = result
            .last()
            .map(|item| (item.names.clone(), item.tstamps.clone()))
            .unwrap_or_else(|| ("/".to_string(), "/".to_string()));
        for child in sheet.children.iter().rev() {
            let Some(child_sheet) = data.sheets.iter().find(|candidate| candidate.id == *child)
            else {
                continue;
            };
            let child_names = format!("{parent_names}{}/", child_sheet.name);
            let child_tstamps = format!("{parent_tstamps}{child}/");
            stack.push((*child, child_names, child_tstamps));
        }
    }
    for sheet in &data.sheets {
        if visited.insert(sheet.id) {
            result.push(ExportSheet {
                id: sheet.id,
                number: result.len() + 1,
                names: format!("/{}/", sheet.name),
                tstamps: format!("/{}/", sheet.id),
            });
        }
    }
    result
}

fn write_export_design(output: &mut String, data: &SchematicData) {
    output.push_str("  (design\n    (source \"\")\n    (date \"\")\n    (tool \"KaiCad\")\n");
    let sheets = export_sheet_paths(data);
    if sheets.is_empty() {
        output.push_str("    (sheet (number \"1\") (name \"/\") (tstamps \"/\"))\n");
    } else {
        for sheet in &sheets {
            let source = data
                .sheets
                .iter()
                .find(|candidate| candidate.id == sheet.id)
                .map(|candidate| candidate.file_name.as_str())
                .unwrap_or("");
            output.push_str("    (sheet\n");
            output.push_str(&format!("      (number \"{}\")\n", sheet.number));
            output.push_str(&format!("      (name {})\n", quote_export(&sheet.names)));
            output.push_str(&format!("      (tstamps {})\n", quote_export(&sheet.tstamps)));
            output.push_str("      (title_block\n        (title)\n        (company)\n        (rev)\n        (date)\n");
            output.push_str(&format!("        (source {})\n", quote_export(source)));
            for comment in 1..=9 {
                output.push_str("        (comment\n");
                output.push_str(&format!("          (number \"{comment}\")\n"));
                output.push_str("          (value \"\")\n        )\n");
            }
            output.push_str("      )\n    )\n");
        }
    }
    output.push_str("  )\n");
}

#[allow(clippy::too_many_arguments)]
fn write_export_component(
    output: &mut String,
    net_symbol: &Symbol,
    component: Option<&Component>,
    lib_symbol: Option<&Symbol>,
    lib: &str,
    part: &str,
    value: &str,
    description: &str,
    sheet: Option<&Sheet>,
    sheet_names: &str,
    sheet_tstamps: &str,
) {
    output.push_str("    (comp\n");
    output.push_str(&format!("      (ref {})\n", quote_export(&net_symbol.name)));
    output.push_str(&format!("      (value {})\n", quote_export(value)));
    let mut field_names =
        vec!["Footprint".to_string(), "Datasheet".to_string(), "Description".to_string()];
    for property in component.iter().flat_map(|component| component.properties.iter()) {
        if matches!(property.name.as_str(), "Reference" | "Value")
            || field_names.iter().any(|name| name == &property.name)
        {
            continue;
        }
        field_names.push(property.name.clone());
    }
    output.push_str("      (fields\n");
    for name in field_names {
        let field_value = component_property(component, lib_symbol, &name);
        if field_value.is_empty() {
            output.push_str(&format!("        (field (name {}))\n", quote_export(&name)));
        } else {
            output.push_str(&format!(
                "        (field (name {}) {})\n",
                quote_export(&name),
                quote_export(&field_value)
            ));
        }
    }
    output.push_str("      )\n");
    output.push_str(&format!(
        "      (libsource (lib {}) (part {}) (description {}))\n",
        quote_export(lib),
        quote_export(part),
        quote_export(description)
    ));
    output.push_str(&format!(
        "      (property (name \"Sheetname\") (value {}))\n",
        quote_export(sheet.map(|sheet| sheet.name.as_str()).unwrap_or("Root"))
    ));
    output.push_str(&format!(
        "      (property (name \"Sheetfile\") (value {}))\n",
        quote_export(sheet.map(|sheet| sheet.file_name.as_str()).unwrap_or(""))
    ));
    output.push_str(&format!(
        "      (sheetpath (names {}) (tstamps {}))\n",
        quote_export(sheet_names),
        quote_export(sheet_tstamps)
    ));
    output.push_str(&format!(
        "      (tstamps {})\n",
        quote_export(
            &component
                .map_or_else(|| net_symbol.id.to_string(), |component| component.id.to_string())
        )
    ));
    let mut units: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for pin in &net_symbol.pins {
        let unit = if pin.unit == 0 { 1 } else { pin.unit };
        units.entry(unit).or_default().push(pin.number.clone());
    }
    if units.is_empty() {
        output.push_str("      (units)\n");
    } else {
        output.push_str("      (units\n");
        for (unit, mut pins) in units {
            pins.sort();
            output.push_str("        (unit\n");
            output.push_str(&format!("          (name {})\n", quote_export(&unit_name(unit))));
            if pins.is_empty() {
                output.push_str("          (pins)\n");
            } else {
                output.push_str("          (pins\n");
                for pin in pins {
                    output.push_str(&format!("            (pin (num {}))\n", quote_export(&pin)));
                }
                output.push_str("          )\n");
            }
            output.push_str("        )\n");
        }
        output.push_str("      )\n");
    }
    output.push_str("    )\n");
}

fn write_export_libparts(
    output: &mut String,
    libparts: &BTreeMap<(String, String), Option<&Symbol>>,
) {
    if libparts.is_empty() {
        output.push_str("  (libparts)\n");
        return;
    }
    output.push_str("  (libparts\n");
    for ((lib, part), symbol) in libparts {
        output.push_str("    (libpart\n");
        output.push_str(&format!("      (lib {})\n", quote_export(lib)));
        output.push_str(&format!("      (part {})\n", quote_export(part)));
        output.push_str("      (fields\n");
        for name in ["Reference", "Value", "Footprint", "Datasheet", "Description"] {
            let default = match name {
                "Reference" => "U".to_string(),
                "Value" => part.clone(),
                _ => String::new(),
            };
            let value = symbol
                .and_then(|symbol| symbol.properties.iter().find(|p| p.name == name))
                .map(|property| property.value.clone())
                .unwrap_or(default);
            if value.is_empty() {
                output.push_str(&format!("        (field (name {}))\n", quote_export(name)));
            } else {
                output.push_str(&format!(
                    "        (field (name {}) {})\n",
                    quote_export(name),
                    quote_export(&value)
                ));
            }
        }
        output.push_str("      )\n");
        let mut pins: Vec<&Pin> =
            symbol.map(|symbol| symbol.pins.iter().collect()).unwrap_or_default();
        pins.sort_by(|a, b| {
            a.number
                .cmp(&b.number)
                .then(a.unit.cmp(&b.unit))
                .then(a.body_style.cmp(&b.body_style))
                .then(a.source_ordinal.cmp(&b.source_ordinal))
        });
        if pins.is_empty() {
            output.push_str("      (pins)\n");
        } else {
            output.push_str("      (pins\n");
            for pin in pins {
                let name = if pin.name == "~" { "" } else { pin.name.as_str() };
                output.push_str("        (pin\n");
                output.push_str(&format!("          (num {})\n", quote_export(&pin.number)));
                output.push_str(&format!("          (name {})\n", quote_export(name)));
                output.push_str(&format!(
                    "          (type \"{}\")\n",
                    kicad_pin_type(pin.electrical_type)
                ));
                output.push_str("        )\n");
            }
            output.push_str("      )\n");
        }
        output.push_str("    )\n");
    }
    output.push_str("  )\n");
}

fn component_property(
    component: Option<&Component>,
    symbol: Option<&Symbol>,
    name: &str,
) -> String {
    component
        .and_then(|component| component.properties.iter().find(|property| property.name == name))
        .map(|property| property.value.clone())
        .or_else(|| {
            symbol
                .and_then(|symbol| symbol.properties.iter().find(|property| property.name == name))
                .map(|property| property.value.clone())
        })
        .unwrap_or_default()
}

fn unit_name(unit: u32) -> String {
    let mut value = unit.max(1);
    let mut name = String::new();
    while value > 0 {
        let remainder = (value - 1) % 26;
        name.insert(0, (b'A' + remainder as u8) as char);
        value = (value - 1) / 26;
    }
    name
}

fn kicad_pin_type(pin_type: PinType) -> &'static str {
    match pin_type {
        PinType::Input => "input",
        PinType::Output => "output",
        PinType::Bidirectional => "bidirectional",
        PinType::Passive => "passive",
        PinType::Power => "power_in",
        PinType::PowerOut => "power_out",
        PinType::OpenCollector => "open_collector",
        PinType::OpenEmitter => "open_emitter",
        PinType::TriState => "tri_state",
        PinType::Free => "free",
        PinType::NoConnect => "no_connect",
        PinType::Unspecified => "unspecified",
    }
}

fn quote_export(value: &str) -> String {
    format!("\"{}\"", escape_token(value))
}

struct PhysicalConnectivity {
    connected_pin_points: BTreeSet<PointKey>,
    dangling_wire_endpoints: Vec<(Uuid, Point)>,
}

fn physical_node(
    uf: &mut UnionFind,
    point_nodes: &mut BTreeMap<PointKey, usize>,
    key: PointKey,
) -> usize {
    if let Some(node) = point_nodes.get(&key) {
        return *node;
    }
    let node = uf.add();
    point_nodes.insert(key, node);
    node
}

/// Build physical connectivity from drawn wires, pins, labels and sheet pins.
///
/// Unlike [`derive_connectivity`], this does not merge global names, power names
/// or hidden power pins. It tells the ERC which pins actually touch a wire or
/// another item on the drawing.
fn build_physical_connectivity(
    data: &SchematicData,
    component_sheet: &BTreeMap<Uuid, Uuid>,
) -> PhysicalConnectivity {
    let aliases = collect_bus_aliases(data);
    let mut uf = UnionFind::new();
    let mut point_nodes: BTreeMap<PointKey, usize> = BTreeMap::new();
    let mut pin_points: Vec<PointKey> = Vec::new();
    let mut other_terminal_points: Vec<PointKey> = Vec::new();
    let mut connection_counts: BTreeMap<PointKey, usize> = BTreeMap::new();

    for sheet in &data.sheets {
        let mut terminals: Vec<(PointKey, Point)> = Vec::new();
        for wire in &sheet.wires {
            if wire.points.len() < 2 {
                continue;
            }
            let mut previous: Option<usize> = None;
            for point in &wire.points {
                let node = physical_node(&mut uf, &mut point_nodes, point_key(sheet.id, *point));
                if let Some(previous) = previous {
                    uf.union(previous, node);
                }
                previous = Some(node);
            }
            let start = wire.points[0];
            let end = wire.points[wire.points.len() - 1];
            if start != end {
                *connection_counts.entry(point_key(sheet.id, start)).or_default() += 1;
                *connection_counts.entry(point_key(sheet.id, end)).or_default() += 1;
            }
        }
        for label in &sheet.labels {
            if is_bus_label_name(&label.name, &aliases) {
                continue;
            }
            let point = Point::new(label.position.x, label.position.y);
            let key = point_key(sheet.id, point);
            physical_node(&mut uf, &mut point_nodes, key);
            other_terminal_points.push(key);
            terminals.push((key, point));
            *connection_counts.entry(key).or_default() += 1;
        }
        for entry in &sheet.bus_entries {
            let end = entry.end();
            *connection_counts.entry(point_key(sheet.id, entry.position)).or_default() += 1;
            *connection_counts.entry(point_key(sheet.id, end)).or_default() += 1;
        }
        for child in &data.sheets {
            if child.parent != Some(sheet.id) {
                continue;
            }
            for pin in &child.pins {
                let key = point_key(sheet.id, pin.position);
                physical_node(&mut uf, &mut point_nodes, key);
                other_terminal_points.push(key);
                terminals.push((key, pin.position));
                *connection_counts.entry(key).or_default() += 1;
            }
        }
        for junction in &sheet.junctions {
            let key = point_key(sheet.id, junction.position);
            physical_node(&mut uf, &mut point_nodes, key);
            terminals.push((key, junction.position));
            *connection_counts.entry(key).or_default() += 1;
        }
        for marker in &sheet.no_connects {
            *connection_counts.entry(point_key(sheet.id, marker.position)).or_default() += 1;
        }
        for component in &data.components {
            if component_sheet.get(&component.id) != Some(&sheet.id) {
                continue;
            }
            let Some(symbol) = resolve_symbol(data, component) else {
                continue;
            };
            for pin in &symbol.pins {
                if !pin_applies(pin, component) {
                    continue;
                }
                let Some(position) = component.placement.pin_connection(pin) else {
                    continue;
                };
                let key = point_key(sheet.id, position);
                physical_node(&mut uf, &mut point_nodes, key);
                pin_points.push(key);
                terminals.push((key, position));
                *connection_counts.entry(key).or_default() += 1;
            }
        }
        for (key, terminal) in &terminals {
            let Some(&terminal_node) = point_nodes.get(key) else {
                continue;
            };
            for wire in &sheet.wires {
                for segment in wire.points.windows(2) {
                    let [start, end] = segment else { continue };
                    let start_key = point_key(sheet.id, *start);
                    let end_key = point_key(sheet.id, *end);
                    if *key == start_key || *key == end_key {
                        continue;
                    }
                    if point_on_segment(*terminal, *start, *end)
                        && let (Some(&start_node), Some(&end_node)) =
                            (point_nodes.get(&start_key), point_nodes.get(&end_key))
                    {
                        uf.union(terminal_node, start_node);
                        uf.union(terminal_node, end_node);
                    }
                }
            }
        }
    }

    let mut pin_root_counts: BTreeMap<usize, usize> = BTreeMap::new();
    for key in &pin_points {
        if let Some(&node) = point_nodes.get(key) {
            *pin_root_counts.entry(uf.find(node)).or_default() += 1;
        }
    }
    let mut other_root_counts: BTreeMap<usize, usize> = BTreeMap::new();
    for key in &other_terminal_points {
        if let Some(&node) = point_nodes.get(key) {
            *other_root_counts.entry(uf.find(node)).or_default() += 1;
        }
    }
    let mut connected_pin_points = BTreeSet::new();
    for key in &pin_points {
        if let Some(&node) = point_nodes.get(key) {
            let root = uf.find(node);
            let count = pin_root_counts.get(&root).copied().unwrap_or(0)
                + other_root_counts.get(&root).copied().unwrap_or(0);
            if count >= 2 {
                connected_pin_points.insert(*key);
            }
        }
    }
    let mut dangling_wire_endpoints = Vec::new();
    for sheet in &data.sheets {
        for wire in &sheet.wires {
            if wire.points.len() < 2 {
                continue;
            }
            let start = wire.points[0];
            let end = wire.points[wire.points.len() - 1];
            if start == end {
                continue;
            }
            let start_key = point_key(sheet.id, start);
            let end_key = point_key(sheet.id, end);
            let start_dangling = connection_counts.get(&start_key).copied().unwrap_or(0) < 2;
            let end_dangling = connection_counts.get(&end_key).copied().unwrap_or(0) < 2;
            if start_dangling || end_dangling {
                // KiCad anchors a dangling-wire marker at the wire's start point.
                dangling_wire_endpoints.push((sheet.id, start));
            }
        }
    }
    PhysicalConnectivity { connected_pin_points, dangling_wire_endpoints }
}

/// KiCad pin type name used in the editable pin conflict matrix.
pub fn pin_type_kicad_name(pin_type: PinType) -> &'static str {
    match pin_type {
        PinType::Input => "Input",
        PinType::Output => "Output",
        PinType::Bidirectional => "Bidirectional",
        PinType::TriState => "Tri-state",
        PinType::Passive => "Passive",
        PinType::Free => "Free",
        PinType::Unspecified => "Unspecified",
        PinType::Power => "Power input",
        PinType::PowerOut => "Power output",
        PinType::OpenCollector => "Open collector",
        PinType::OpenEmitter => "Open emitter",
        PinType::NoConnect => "Unconnected",
    }
}

/// Parse a KiCad pin type name from the pin conflict matrix.
pub fn parse_pin_type_kicad_name(name: &str) -> Option<PinType> {
    match name.trim() {
        "Input" => Some(PinType::Input),
        "Output" => Some(PinType::Output),
        "Bidirectional" => Some(PinType::Bidirectional),
        "Tri-state" => Some(PinType::TriState),
        "Passive" => Some(PinType::Passive),
        "Free" => Some(PinType::Free),
        "Unspecified" => Some(PinType::Unspecified),
        "Power input" => Some(PinType::Power),
        "Power output" => Some(PinType::PowerOut),
        "Open collector" => Some(PinType::OpenCollector),
        "Open emitter" => Some(PinType::OpenEmitter),
        "Unconnected" => Some(PinType::NoConnect),
        _ => None,
    }
}

fn pin_type_index(pin_type: PinType) -> usize {
    match pin_type {
        PinType::Input => 0,
        PinType::Output => 1,
        PinType::Bidirectional => 2,
        PinType::TriState => 3,
        PinType::Passive => 4,
        PinType::Free => 5,
        PinType::Unspecified => 6,
        PinType::Power => 7,
        PinType::PowerOut => 8,
        PinType::OpenCollector => 9,
        PinType::OpenEmitter => 10,
        PinType::NoConnect => 11,
    }
}

/// Canonical key for one editable pin conflict matrix cell.
///
/// The two KiCad pin type names are ordered by the matrix column order and
/// joined with `|`, for example `Input|Output`.
pub fn pin_conflict_key(a: PinType, b: PinType) -> String {
    let (first, second) = if pin_type_index(a) <= pin_type_index(b) { (a, b) } else { (b, a) };
    format!("{}|{}", pin_type_kicad_name(first), pin_type_kicad_name(second))
}

/// Normalize a stored pin conflict override key to canonical form.
///
/// Returns `None` when either side is not a known KiCad pin type name.
pub fn normalize_pin_conflict_key(key: &str) -> Option<String> {
    let (left, right) = key.split_once('|')?;
    let left = parse_pin_type_kicad_name(left)?;
    let right = parse_pin_type_kicad_name(right)?;
    Some(pin_conflict_key(left, right))
}

/// Default KiCad electrical pin conflict matrix.
///
/// Order matches `common/pin_type.h`: Input, Output, Bidirectional, Tri-state,
/// Passive, Free, Unspecified, Power input, Power output, Open collector,
/// Open emitter, Unconnected.
fn pin_conflict_matrix(
    a: PinType,
    b: PinType,
    overrides: &BTreeMap<String, Option<ViolationSeverity>>,
) -> Option<ViolationSeverity> {
    if let Some(severity) = overrides.get(&pin_conflict_key(a, b)) {
        return *severity;
    }
    const OK: u8 = 0;
    const WARN: u8 = 1;
    const ERROR: u8 = 2;
    const MATRIX: [[u8; 12]; 12] = [
        [OK, OK, OK, OK, OK, OK, WARN, OK, OK, OK, OK, ERROR],
        [OK, ERROR, OK, WARN, OK, OK, WARN, OK, ERROR, ERROR, ERROR, ERROR],
        [OK, OK, OK, OK, OK, OK, WARN, OK, WARN, OK, WARN, ERROR],
        [OK, WARN, OK, OK, OK, OK, WARN, WARN, ERROR, WARN, WARN, ERROR],
        [OK, OK, OK, OK, OK, OK, WARN, OK, OK, OK, OK, ERROR],
        [OK, OK, OK, OK, OK, OK, OK, OK, OK, OK, OK, ERROR],
        [WARN, WARN, WARN, WARN, WARN, OK, WARN, WARN, WARN, WARN, WARN, ERROR],
        [OK, OK, OK, WARN, OK, OK, WARN, OK, OK, OK, OK, ERROR],
        [OK, ERROR, WARN, ERROR, OK, OK, WARN, OK, ERROR, ERROR, ERROR, ERROR],
        [OK, ERROR, OK, WARN, OK, OK, WARN, OK, ERROR, OK, OK, ERROR],
        [OK, ERROR, WARN, WARN, OK, OK, WARN, OK, ERROR, OK, OK, ERROR],
        [ERROR, ERROR, ERROR, ERROR, ERROR, ERROR, ERROR, ERROR, ERROR, ERROR, ERROR, ERROR],
    ];
    match MATRIX[pin_type_index(a)][pin_type_index(b)] {
        OK => None,
        WARN => Some(ViolationSeverity::Warning),
        _ => Some(ViolationSeverity::Error),
    }
}

fn pin_is_physical_connected(
    physical: &PhysicalConnectivity,
    component_sheet: &BTreeMap<Uuid, Uuid>,
    pin: &NetPin,
) -> bool {
    component_sheet.get(&pin.component_id).is_some_and(|sheet_id| {
        physical.connected_pin_points.contains(&point_key(*sheet_id, pin.position))
    })
}

fn net_pin_type(data: &SchematicData, pin: &NetPin) -> PinType {
    let Some(component) = data.components.iter().find(|component| component.id == pin.component_id)
    else {
        return PinType::Unspecified;
    };
    let Some(symbol) = resolve_symbol(data, component) else {
        return PinType::Unspecified;
    };
    symbol
        .pins
        .iter()
        .find(|candidate| candidate.number == pin.pin_number && pin_applies(candidate, component))
        .map(|candidate| effective_pin(candidate, component).1)
        .unwrap_or(PinType::Unspecified)
}

struct NamedEntry {
    name: String,
    sheet_id: Uuid,
    position: Point,
    is_power_pin: bool,
    is_global: bool,
    is_local_label: bool,
}

fn normalize_similar_label(name: &str) -> String {
    name.trim().trim_start_matches('+').to_lowercase().replace(['µ', 'μ'], "u")
}

fn is_ground_name(text: &str) -> bool {
    let upper = text.to_uppercase();
    upper.contains("GND")
        || upper == "EARTH"
        || upper.starts_with("EARTH_")
        || upper == "VSS"
        || upper == "VSSA"
}

fn point_off_connection_grid(point: Point) -> bool {
    const GRID: f64 = 1.27;
    let off_grid = |value: f64| {
        let steps = value / GRID;
        (steps - steps.round()).abs() > 1e-4
    };
    off_grid(point.x) || off_grid(point.y)
}

fn component_value(component: &Component) -> &str {
    component
        .properties
        .iter()
        .find(|property| property.name == "Value")
        .map(|property| property.value.as_str())
        .unwrap_or("")
}

/// Run geometry-aware electrical rule checks.
pub fn run_connectivity_erc(data: &SchematicData) -> ConnectivityErcResult {
    run_connectivity_erc_with_netclasses(data, &[])
}

/// Run geometry-aware electrical rule checks with the project net-class table.
///
/// Net-class names are matched exactly and case-sensitively, as in KiCad. Pass
/// an empty slice when no project net-class table is available.
pub fn run_connectivity_erc_with_netclasses(
    data: &SchematicData,
    net_classes: &[String],
) -> ConnectivityErcResult {
    run_connectivity_erc_inner(data, net_classes, &BTreeMap::new())
}

/// Run geometry-aware electrical rule checks with project net classes and
/// editable pin conflict matrix overrides.
///
/// Override keys use [`pin_conflict_key`]. `None` ignores that pin-type pair
/// and `Some` replaces the default conflict severity.
pub fn run_connectivity_erc_with_options(
    data: &SchematicData,
    net_classes: &[String],
    pin_conflict_overrides: &BTreeMap<String, Option<ViolationSeverity>>,
) -> ConnectivityErcResult {
    run_connectivity_erc_inner(data, net_classes, pin_conflict_overrides)
}

fn run_connectivity_erc_inner(
    data: &SchematicData,
    net_classes: &[String],
    pin_conflict_overrides: &BTreeMap<String, Option<ViolationSeverity>>,
) -> ConnectivityErcResult {
    let aliases = collect_bus_aliases(data);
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
    let physical = build_physical_connectivity(data, &component_sheet);
    let mut violations = bus_alias_conflict_violations(data);
    let known_classes: BTreeSet<&str> =
        net_classes.iter().map(|name| name.trim()).filter(|name| !name.is_empty()).collect();
    for sheet in &data.sheets {
        for directive in &sheet.directive_labels {
            let position = directive.position;
            let on_rule_area = sheet
                .rule_areas
                .iter()
                .any(|area| point_on_polygon_border(position, &area.points, 1e-4));
            let attached = on_rule_area
                || sheet.wires.iter().any(|wire| point_on_polyline(position, &wire.points))
                || sheet.buses.iter().any(|bus| point_on_polyline(position, &bus.points))
                || sheet.labels.iter().any(|label| {
                    point_key(sheet.id, Point::new(label.position.x, label.position.y))
                        == point_key(sheet.id, position)
                })
                || sheet.components.iter().any(|component_id| {
                    data.components
                        .iter()
                        .find(|component| component.id == *component_id)
                        .is_some_and(|component| {
                            resolve_symbol(data, component).is_some_and(|symbol| {
                                symbol.pins.iter().any(|pin| {
                                    pin_applies(pin, component)
                                        && component.placement.pin_connection(pin).is_some_and(
                                            |point| {
                                                point_key(sheet.id, point)
                                                    == point_key(sheet.id, position)
                                            },
                                        )
                                })
                            })
                        })
                });
            if !attached {
                violations.push(ConnectivityViolation {
                    rule_id: "label_dangling".to_string(),
                    description: "Directive label is not connected".to_string(),
                    severity: ViolationSeverity::Error,
                    sheet_id: Some(sheet.id),
                    position: Some(position),
                });
            }
            let net_class = directive.net_class().trim();
            if !net_class.is_empty() && net_class != "Default" && !known_classes.contains(net_class)
            {
                violations.push(ConnectivityViolation {
                    rule_id: "undefined_netclass".to_string(),
                    description: format!("Netclass {net_class} is not defined"),
                    severity: ViolationSeverity::Error,
                    sheet_id: Some(sheet.id),
                    position: Some(position),
                });
            }
        }
    }
    for net in &connectivity.nets {
        for pin in &net.pins {
            let sheet_id = component_sheet.get(&pin.component_id).copied();
            let marked = sheet_id
                .is_some_and(|sheet_id| no_connects.contains(&point_key(sheet_id, pin.position)));
            if marked {
                continue;
            }
            let electrical_type = net_pin_type(data, pin);
            if matches!(electrical_type, PinType::NoConnect | PinType::Free) {
                continue;
            }
            if !pin_is_physical_connected(&physical, &component_sheet, pin) {
                violations.push(ConnectivityViolation {
                    rule_id: "pin_not_connected".to_string(),
                    description: format!(
                        "Pin {} of {} is not connected",
                        pin.pin_number, pin.reference
                    ),
                    severity: ViolationSeverity::Error,
                    sheet_id,
                    position: Some(pin.position),
                });
            }
        }
    }
    let net_has_no_connect_flag = |net: &DerivedNet| {
        net.points
            .iter()
            .any(|point| no_connects.contains(&point_key(point.sheet_id, point.position)))
    };
    // No-connect flags must attach to one pin and nothing else.
    for sheet in &data.sheets {
        for marker in &sheet.no_connects {
            let key = point_key(sheet.id, marker.position);
            let Some(net) = connectivity.nets.iter().find(|net| {
                net.points.iter().any(|point| point_key(point.sheet_id, point.position) == key)
            }) else {
                violations.push(ConnectivityViolation {
                    rule_id: "no_connect_dangling".to_string(),
                    description: "Unconnected \"no connection\" flag".to_string(),
                    severity: ViolationSeverity::Warning,
                    sheet_id: Some(sheet.id),
                    position: Some(marker.position),
                });
                continue;
            };
            if net.pins.len() >= 2 {
                let connected_pin = net
                    .pins
                    .iter()
                    .find(|pin| {
                        component_sheet.get(&pin.component_id) == Some(&sheet.id)
                            && point_key(sheet.id, pin.position) == key
                    })
                    .or_else(|| net.pins.first());
                violations.push(ConnectivityViolation {
                    rule_id: "no_connect_connected".to_string(),
                    description: "A pin with a \"no connection\" flag is connected".to_string(),
                    severity: ViolationSeverity::Warning,
                    sheet_id: Some(sheet.id),
                    position: Some(connected_pin.map_or(marker.position, |pin| pin.position)),
                });
            } else if net.pins.is_empty() && net.label_ids.is_empty() {
                violations.push(ConnectivityViolation {
                    rule_id: "no_connect_dangling".to_string(),
                    description: "Unconnected \"no connection\" flag".to_string(),
                    severity: ViolationSeverity::Warning,
                    sheet_id: Some(sheet.id),
                    position: Some(marker.position),
                });
            }
        }
    }
    // Pin-to-pin conflict matrix and driver checks.
    for net in &connectivity.nets {
        let pin_types: Vec<(&NetPin, PinType)> =
            net.pins.iter().map(|pin| (pin, net_pin_type(data, pin))).collect();
        let no_connect = net_has_no_connect_flag(net)
            || pin_types.iter().any(|(_, pin_type)| *pin_type == PinType::NoConnect);
        let power_net = pin_types.iter().any(|(_, pin_type)| *pin_type == PinType::Power);
        let has_signal_driver = pin_types.iter().any(|(_, pin_type)| {
            matches!(
                pin_type,
                PinType::Output
                    | PinType::PowerOut
                    | PinType::Passive
                    | PinType::TriState
                    | PinType::Bidirectional
            )
        });
        let has_power_driver = pin_types.iter().any(|(_, pin_type)| *pin_type == PinType::PowerOut);
        if !no_connect {
            if power_net {
                if !has_power_driver
                    && let Some((pin, _)) =
                        pin_types.iter().find(|(_, pin_type)| *pin_type == PinType::Power)
                {
                    violations.push(ConnectivityViolation {
                        rule_id: "power_pin_not_driven".to_string(),
                        description: "Input Power pin not driven by any Output Power pins"
                            .to_string(),
                        severity: ViolationSeverity::Error,
                        sheet_id: component_sheet.get(&pin.component_id).copied(),
                        position: Some(pin.position),
                    });
                }
            } else if !has_signal_driver
                && let Some((pin, _)) =
                    pin_types.iter().find(|(_, pin_type)| *pin_type == PinType::Input)
            {
                violations.push(ConnectivityViolation {
                    rule_id: "pin_not_driven".to_string(),
                    description: "Input pin not driven by any Output pins".to_string(),
                    severity: ViolationSeverity::Error,
                    sheet_id: component_sheet.get(&pin.component_id).copied(),
                    position: Some(pin.position),
                });
            }
        }
        for first in 0..pin_types.len() {
            for second in (first + 1)..pin_types.len() {
                let (pin_a, type_a) = pin_types[first];
                let (pin_b, type_b) = pin_types[second];
                let stacked = pin_a.component_id == pin_b.component_id
                    && pin_a.position == pin_b.position
                    && pin_a.pin_name == pin_b.pin_name
                    && (type_a == type_b
                        || matches!(type_a, PinType::Passive | PinType::Free)
                        || matches!(type_b, PinType::Passive | PinType::Free));
                if stacked {
                    continue;
                }
                let Some(severity) = pin_conflict_matrix(type_a, type_b, pin_conflict_overrides)
                else {
                    continue;
                };
                violations.push(ConnectivityViolation {
                    rule_id: "pin_to_pin".to_string(),
                    description: format!(
                        "Pins of type {} and {} are connected",
                        pin_type_kicad_name(type_a),
                        pin_type_kicad_name(type_b)
                    ),
                    severity,
                    sheet_id: component_sheet.get(&pin_a.component_id).copied(),
                    position: Some(pin_a.position),
                });
            }
        }
    }
    // Label connectivity and multiple net names.
    let labels_by_id: BTreeMap<Uuid, (&Label, Uuid)> = data
        .sheets
        .iter()
        .flat_map(|sheet| sheet.labels.iter().map(move |label| (label.id, (label, sheet.id))))
        .collect();
    for net in &connectivity.nets {
        let labels: Vec<&Label> = net
            .label_ids
            .iter()
            .filter_map(|id| labels_by_id.get(id).map(|(label, _)| *label))
            .collect();
        if labels.is_empty() {
            continue;
        }
        let distinct: BTreeSet<&str> = labels.iter().map(|label| label.name.as_str()).collect();
        if distinct.len() > 1 {
            let mut ordered: Vec<&str> = Vec::new();
            if distinct.contains(net.name.as_str()) {
                ordered.push(net.name.as_str());
            }
            for label in &labels {
                if label.name != net.name && !ordered.contains(&label.name.as_str()) {
                    ordered.push(label.name.as_str());
                }
            }
            for name in &distinct {
                if !ordered.contains(name) {
                    ordered.push(name);
                }
            }
            let first = ordered.first().copied().unwrap_or("");
            let others: Vec<&str> = ordered.iter().skip(1).copied().collect();
            let marker =
                labels.iter().find(|label| label.name == first).copied().unwrap_or(labels[0]);
            let sheet_id = labels_by_id.get(&marker.id).map(|(_, sheet_id)| *sheet_id);
            violations.push(ConnectivityViolation {
                rule_id: "multiple_net_names".to_string(),
                description: format!(
                    "Both {} and {} are attached to the same items; {} will be used in the netlist",
                    first,
                    others.join(", "),
                    net.name
                ),
                severity: ViolationSeverity::Warning,
                sheet_id,
                position: Some(Point::new(marker.position.x, marker.position.y)),
            });
        }
        if net.pins.len() == 1 {
            for label in &labels {
                let sheet_id = labels_by_id.get(&label.id).map(|(_, sheet_id)| *sheet_id);
                violations.push(ConnectivityViolation {
                    rule_id: "isolated_pin_label".to_string(),
                    description: format!("Label '{}' is connected to only one pin", label.name),
                    severity: ViolationSeverity::Warning,
                    sheet_id,
                    position: Some(Point::new(label.position.x, label.position.y)),
                });
            }
        } else if net.pins.is_empty() {
            for label in &labels {
                let sheet_id = labels_by_id.get(&label.id).map(|(_, sheet_id)| *sheet_id);
                violations.push(ConnectivityViolation {
                    rule_id: "label_dangling".to_string(),
                    description: "Label not connected".to_string(),
                    severity: ViolationSeverity::Error,
                    sheet_id,
                    position: Some(Point::new(label.position.x, label.position.y)),
                });
            }
        }
    }
    // Bus labels on wires and net labels on buses are cross-type errors.
    for sheet in &data.sheets {
        for label in &sheet.labels {
            let position = Point::new(label.position.x, label.position.y);
            let on_bus = sheet.buses.iter().any(|bus| point_on_polyline(position, &bus.points));
            let is_bus = is_bus_label_name(&label.name, &aliases);
            if is_bus {
                let on_wire =
                    sheet.wires.iter().any(|wire| point_on_polyline(position, &wire.points));
                if !on_bus && on_wire {
                    violations.push(ConnectivityViolation {
                        rule_id: "bus_to_net_conflict".to_string(),
                        description: "Bus label connected to a wire instead of a bus".to_string(),
                        severity: ViolationSeverity::Error,
                        sheet_id: Some(sheet.id),
                        position: Some(position),
                    });
                }
            } else if on_bus {
                violations.push(ConnectivityViolation {
                    rule_id: "bus_to_net_conflict".to_string(),
                    description: "Net label connected to a bus instead of a wire".to_string(),
                    severity: ViolationSeverity::Error,
                    sheet_id: Some(sheet.id),
                    position: Some(position),
                });
            }
        }
    }
    // Bus labels define buses, not signal nets. Connected bus geometry shares
    // multiple_net_names, bus_to_bus_conflict and net_not_bus_member checks.
    for sheet in &data.sheets {
        if sheet.buses.is_empty() {
            continue;
        }
        let mut reported: BTreeSet<(Uuid, Uuid)> = BTreeSet::new();
        for group in connected_bus_groups(sheet) {
            let bus_labels = network_bus_labels(sheet, &group, &aliases);
            let mut ordered: Vec<&str> = Vec::new();
            for (label, _) in &bus_labels {
                if !ordered.contains(&label.name.as_str()) {
                    ordered.push(label.name.as_str());
                }
            }
            if ordered.len() > 1 {
                let first = ordered[0];
                let others = ordered[1..].join(", ");
                let marker = bus_labels[0].0;
                violations.push(ConnectivityViolation {
                    rule_id: "multiple_net_names".to_string(),
                    description: format!(
                        "Both {first} and {others} are attached to the same bus; {first} will be used in the netlist"
                    ),
                    severity: ViolationSeverity::Warning,
                    sheet_id: Some(sheet.id),
                    position: Some(Point::new(marker.position.x, marker.position.y)),
                });
                let mut disjoint = false;
                for first_index in 0..bus_labels.len() {
                    for second_index in (first_index + 1)..bus_labels.len() {
                        let (first_label, first_members) = &bus_labels[first_index];
                        let (second_label, second_members) = &bus_labels[second_index];
                        if first_label.name == second_label.name {
                            continue;
                        }
                        if !first_members.iter().any(|member| second_members.contains(member)) {
                            disjoint = true;
                        }
                    }
                }
                if disjoint {
                    violations.push(ConnectivityViolation {
                        rule_id: "bus_to_bus_conflict".to_string(),
                        description: "Buses are graphically connected but share no bus members"
                            .to_string(),
                        severity: ViolationSeverity::Error,
                        sheet_id: Some(sheet.id),
                        position: Some(Point::new(marker.position.x, marker.position.y)),
                    });
                }
            }
            let members: BTreeSet<&str> = primary_bus_members(&bus_labels)
                .map(|(_, members)| members.iter().map(String::as_str).collect())
                .unwrap_or_default();
            for entry in &sheet.bus_entries {
                let entry_end = entry.end();
                let start_on_bus = group
                    .iter()
                    .any(|index| point_on_polyline(entry.position, &sheet.buses[*index].points));
                let end_on_bus = group
                    .iter()
                    .any(|index| point_on_polyline(entry_end, &sheet.buses[*index].points));
                if start_on_bus == end_on_bus {
                    continue;
                }
                let wire_endpoint = if start_on_bus { entry_end } else { entry.position };
                for wire in &sheet.wires {
                    if !point_on_polyline(wire_endpoint, &wire.points) {
                        continue;
                    }
                    for label in &sheet.labels {
                        if is_bus_label_name(&label.name, &aliases)
                            || matches!(label.label_type, LabelType::Global | LabelType::Power)
                        {
                            continue;
                        }
                        let position = Point::new(label.position.x, label.position.y);
                        if !point_on_polyline(position, &wire.points)
                            || members.contains(label.name.as_str())
                            || !reported.insert((entry.id, label.id))
                        {
                            continue;
                        }
                        violations.push(ConnectivityViolation {
                            rule_id: "net_not_bus_member".to_string(),
                            description: format!(
                                "Label '{}' is not a member of the connected bus",
                                label.name
                            ),
                            severity: ViolationSeverity::Warning,
                            sheet_id: Some(sheet.id),
                            position: Some(entry.position),
                        });
                    }
                }
            }
        }
    }
    for (sheet_id, position) in &physical.dangling_wire_endpoints {
        violations.push(ConnectivityViolation {
            rule_id: "unconnected_wire_endpoint".to_string(),
            description: "Unconnected wire endpoint".to_string(),
            severity: ViolationSeverity::Warning,
            sheet_id: Some(*sheet_id),
            position: Some(*position),
        });
    }
    // Duplicate sibling sheet names.
    for parent in &data.sheets {
        let children: Vec<&Sheet> =
            data.sheets.iter().filter(|sheet| sheet.parent == Some(parent.id)).collect();
        for first in 0..children.len() {
            for second in (first + 1)..children.len() {
                if children[first].name.eq_ignore_ascii_case(&children[second].name) {
                    violations.push(ConnectivityViolation {
                        rule_id: "duplicate_sheet_names".to_string(),
                        description: format!(
                            "Duplicate sheet names within a given sheet: {}",
                            children[first].name
                        ),
                        severity: ViolationSeverity::Error,
                        sheet_id: Some(parent.id),
                        position: Some(children[first].position),
                    });
                }
            }
        }
    }
    // Empty label names and label-to-wire structure checks.
    for sheet in &data.sheets {
        let mut multi_wire_labels: BTreeSet<PointKey> = BTreeSet::new();
        for label in &sheet.labels {
            let position = Point::new(label.position.x, label.position.y);
            if matches!(
                label.label_type,
                LabelType::Local | LabelType::Global | LabelType::Hierarchical
            ) && label.name.trim().is_empty()
            {
                violations.push(ConnectivityViolation {
                    rule_id: "empty_label_name".to_string(),
                    description: "Label has an empty name".to_string(),
                    severity: ViolationSeverity::Error,
                    sheet_id: Some(sheet.id),
                    position: Some(position),
                });
            }
            if !position.x.is_finite()
                || !position.y.is_finite()
                || is_bus_label_name(&label.name, &aliases)
            {
                continue;
            }
            let mut crossing_wires: BTreeSet<Uuid> = BTreeSet::new();
            for wire in &sheet.wires {
                for segment in wire.points.windows(2) {
                    let [start, end] = segment else { continue };
                    if position != *start
                        && position != *end
                        && point_on_segment(position, *start, *end)
                    {
                        crossing_wires.insert(wire.id);
                    }
                }
            }
            let key = point_key(sheet.id, position);
            if crossing_wires.len() >= 2 && multi_wire_labels.insert(key) {
                violations.push(ConnectivityViolation {
                    rule_id: "label_multiple_wires".to_string(),
                    description: "Label connects more than one wire".to_string(),
                    severity: ViolationSeverity::Warning,
                    sheet_id: Some(sheet.id),
                    position: Some(position),
                });
            }
        }
    }
    // Component field, power value, hidden-power and endpoint checks.
    for component in &data.components {
        let sheet_id = component_sheet.get(&component.id).copied();
        for property in &component.properties {
            if property.name != property.name.trim() {
                let position = component
                    .property_placements
                    .iter()
                    .find(|placement| placement.name == property.name)
                    .map(|placement| placement.position)
                    .unwrap_or(component.placement.position);
                violations.push(ConnectivityViolation {
                    rule_id: "field_name_whitespace".to_string(),
                    description: format!(
                        "Field name has leading or trailing whitespace: '{}'",
                        property.name
                    ),
                    severity: ViolationSeverity::Warning,
                    sheet_id,
                    position: Some(position),
                });
            }
        }
        let Some(symbol) = resolve_symbol(data, component) else {
            continue;
        };
        let applied_pins: Vec<&Pin> =
            symbol.pins.iter().filter(|pin| pin_applies(pin, component)).collect();
        if symbol.power
            && component_value(component).trim().is_empty()
            && let Some(pin) = applied_pins.first()
            && let Some(position) = component.placement.pin_connection(pin)
        {
            violations.push(ConnectivityViolation {
                rule_id: "empty_power_value".to_string(),
                description: "Power symbol has an empty value".to_string(),
                severity: ViolationSeverity::Error,
                sheet_id,
                position: Some(position),
            });
        }
        for pin in &applied_pins {
            let Some(position) = component.placement.pin_connection(pin) else {
                continue;
            };
            let electrical_type = effective_pin(pin, component).1;
            if !symbol.power
                && !pin.visible
                && electrical_type == PinType::Power
                && sheet_id.is_some_and(|sheet_id| {
                    physical.connected_pin_points.contains(&point_key(sheet_id, position))
                })
            {
                violations.push(ConnectivityViolation {
                    rule_id: "wired_implicit_power".to_string(),
                    description: "Wired hidden power input pin also connects globally by name"
                        .to_string(),
                    severity: ViolationSeverity::Warning,
                    sheet_id,
                    position: Some(position),
                });
            }
        }
        // Only report the first off-grid pin of each symbol, like KiCad.
        if let Some(pin) = applied_pins.iter().find(|pin| {
            effective_pin(pin, component).1 != PinType::NoConnect
                && component.placement.pin_connection(pin).is_some_and(point_off_connection_grid)
        }) && let Some(position) = component.placement.pin_connection(pin)
        {
            violations.push(ConnectivityViolation {
                rule_id: "endpoint_off_grid".to_string(),
                description: "Symbol pin or wire end off connection grid".to_string(),
                severity: ViolationSeverity::Warning,
                sheet_id,
                position: Some(position),
            });
        }
    }
    for sheet in &data.sheets {
        for wire in &sheet.wires {
            if wire.points.len() < 2 {
                continue;
            }
            let start = wire.points[0];
            let end = wire.points[wire.points.len() - 1];
            let off_grid = if point_off_connection_grid(start) {
                Some(start)
            } else if point_off_connection_grid(end) {
                Some(end)
            } else {
                None
            };
            if let Some(position) = off_grid {
                violations.push(ConnectivityViolation {
                    rule_id: "endpoint_off_grid".to_string(),
                    description: "Symbol pin or wire end off connection grid".to_string(),
                    severity: ViolationSeverity::Warning,
                    sheet_id: Some(sheet.id),
                    position: Some(position),
                });
            }
        }
    }
    // Ground-named power pins connected to a non-ground net on a symbol that
    // has another power pin on a ground net.
    for component in &data.components {
        let Some(symbol) = resolve_symbol(data, component) else {
            continue;
        };
        let sheet_id = component_sheet.get(&component.id).copied();
        let mut has_ground_net = false;
        let mut mismatched: Vec<(String, Point)> = Vec::new();
        for pin in &symbol.pins {
            if !pin_applies(pin, component) {
                continue;
            }
            let (pin_name, electrical_type) = effective_pin(pin, component);
            if !matches!(electrical_type, PinType::Power | PinType::PowerOut) {
                continue;
            }
            let Some(position) = component.placement.pin_connection(pin) else {
                continue;
            };
            let net_name = sheet_id
                .and_then(|sheet_id| connectivity.net_at_point(sheet_id, position))
                .map(|net| net.name.as_str())
                .unwrap_or("");
            let ground = is_ground_name(net_name);
            if ground {
                has_ground_net = true;
            }
            if is_ground_name(&pin_name) && !ground {
                mismatched.push((pin_name, position));
            }
        }
        if has_ground_net {
            for (pin_name, position) in mismatched {
                violations.push(ConnectivityViolation {
                    rule_id: "ground_pin_not_ground".to_string(),
                    description: format!("Pin {pin_name} not connected to ground net"),
                    severity: ViolationSeverity::Warning,
                    sheet_id,
                    position: Some(position),
                });
            }
        }
    }
    // Similar names and local/global name collisions.
    let mut named: Vec<NamedEntry> = Vec::new();
    let mut push_named = |entry: NamedEntry| {
        if entry.name.trim().is_empty() {
            return;
        }
        let duplicate = named.iter().any(|existing| {
            existing.name == entry.name
                && existing.sheet_id == entry.sheet_id
                && existing.position == entry.position
                && existing.is_power_pin == entry.is_power_pin
                && existing.is_global == entry.is_global
                && existing.is_local_label == entry.is_local_label
        });
        if !duplicate {
            named.push(entry);
        }
    };
    for sheet in &data.sheets {
        for label in &sheet.labels {
            if is_bus_label_name(&label.name, &aliases) {
                continue;
            }
            let position = Point::new(label.position.x, label.position.y);
            push_named(NamedEntry {
                name: label.name.clone(),
                sheet_id: sheet.id,
                position,
                is_power_pin: false,
                is_global: matches!(label.label_type, LabelType::Global | LabelType::Power),
                is_local_label: label.label_type == LabelType::Local,
            });
        }
    }
    for sheet in &data.sheets {
        for component in &data.components {
            if component_sheet.get(&component.id) != Some(&sheet.id) {
                continue;
            }
            let Some(symbol) = resolve_symbol(data, component) else {
                continue;
            };
            for pin in &symbol.pins {
                if !pin_applies(pin, component) {
                    continue;
                }
                let (pin_name, electrical_type) = effective_pin(pin, component);
                if !matches!(electrical_type, PinType::Power | PinType::PowerOut) {
                    continue;
                }
                if !symbol.power && pin.visible {
                    continue;
                }
                let Some(position) = component.placement.pin_connection(pin) else {
                    continue;
                };
                let name =
                    if symbol.power { component_value(component).to_string() } else { pin_name };
                push_named(NamedEntry {
                    name,
                    sheet_id: sheet.id,
                    position,
                    is_power_pin: true,
                    is_global: true,
                    is_local_label: false,
                });
            }
        }
    }
    let mut similar_groups: BTreeMap<String, Vec<&NamedEntry>> = BTreeMap::new();
    for entry in &named {
        similar_groups.entry(normalize_similar_label(&entry.name)).or_default().push(entry);
    }
    for entries in similar_groups.values() {
        for first in 0..entries.len() {
            for second in (first + 1)..entries.len() {
                let a = entries[first];
                let b = entries[second];
                if a.name == b.name {
                    continue;
                }
                if a.is_local_label && b.is_local_label && a.sheet_id != b.sheet_id {
                    continue;
                }
                let (rule_id, description) = if a.is_power_pin && b.is_power_pin {
                    ("similar_power", "Power pins are similar")
                } else if a.is_power_pin || b.is_power_pin {
                    ("similar_label_and_power", "Power pin and label are similar")
                } else if a.name.trim().to_lowercase() == b.name.trim().to_lowercase() {
                    ("similar_labels", "Labels are similar (lower/upper case difference only)")
                } else {
                    ("similar_labels", "Labels are similar")
                };
                violations.push(ConnectivityViolation {
                    rule_id: rule_id.to_string(),
                    description: description.to_string(),
                    severity: ViolationSeverity::Warning,
                    sheet_id: Some(a.sheet_id),
                    position: Some(a.position),
                });
            }
        }
    }
    let mut local_names: BTreeMap<String, &NamedEntry> = BTreeMap::new();
    let mut global_names: BTreeMap<String, &NamedEntry> = BTreeMap::new();
    for entry in &named {
        if entry.is_local_label {
            local_names.entry(entry.name.clone()).or_insert(entry);
        }
        if entry.is_global {
            global_names.entry(entry.name.clone()).or_insert(entry);
        }
    }
    for (name, global) in &global_names {
        let Some(local) = local_names.get(name) else {
            continue;
        };
        let power = global.is_power_pin && local.is_power_pin;
        violations.push(ConnectivityViolation {
            rule_id: if power {
                "same_local_global_power".to_string()
            } else {
                "same_local_global_label".to_string()
            },
            description: if power {
                "Local and global power symbols have same name".to_string()
            } else {
                "Local and global labels have same name".to_string()
            },
            severity: ViolationSeverity::Warning,
            sheet_id: Some(global.sheet_id),
            position: Some(global.position),
        });
    }
    // Duplicate and unannotated references. Different units of one multi-unit
    // symbol share a reference legally.
    let mut reference_groups: BTreeMap<String, Vec<&Component>> = BTreeMap::new();
    for component in &data.components {
        let reference = component.reference_designator.trim();
        if reference.is_empty() || reference.contains('?') {
            violations.push(ConnectivityViolation {
                rule_id: "unannotated".to_string(),
                description: format!(
                    "Symbol \"{}\" is not annotated",
                    component.reference_designator
                ),
                severity: ViolationSeverity::Error,
                sheet_id: component_sheet.get(&component.id).copied(),
                position: Some(component.placement.position),
            });
        }
        if !reference.is_empty() {
            reference_groups.entry(reference.to_string()).or_default().push(component);
        }
    }
    for (reference, group) in &reference_groups {
        if group.len() < 2 {
            continue;
        }
        let multi_unit = group.iter().all(|component| {
            component.placement.unit != 0 && component.cache_lib_id() == group[0].cache_lib_id()
        }) && {
            let units: BTreeSet<u32> =
                group.iter().map(|component| component.placement.unit).collect();
            units.len() == group.len()
        };
        if multi_unit {
            continue;
        }
        for component in group.iter().skip(1) {
            violations.push(ConnectivityViolation {
                rule_id: "duplicate_reference".to_string(),
                description: format!("Reference \"{reference}\" is used more than once"),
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

/// Resolve a pin's selected alternate function, if one is set.
fn effective_pin(pin: &Pin, component: &Component) -> (String, PinType) {
    if let Some(alternate_name) = component
        .pins
        .iter()
        .find(|placed| placed.number == pin.number && !placed.alternate.is_empty())
        .map(|placed| placed.alternate.as_str())
        && let Some(alternate) = pin.alternates.iter().find(|item| item.name == alternate_name)
    {
        return (alternate.name.clone(), alternate.electrical_type);
    }
    (pin.name.clone(), pin.electrical_type)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::component::{Component, ComponentPin, ComponentPlacement, ComponentProperty};
    use core::sheet::{
        Bus, BusAlias, BusEntry, DirectiveField, DirectiveLabel, Label, LabelPosition, LabelType,
        NoConnect, RuleArea, Sheet, Wire,
    };
    use core::symbol::{PinAlternate, PinPosition, PinType};
    use uuid::Uuid;

    fn test_pin(number: &str, name: &str, electrical_type: PinType, x: f64, y: f64) -> Pin {
        Pin {
            id: Uuid::new_v4(),
            number: number.to_string(),
            name: name.to_string(),
            electrical_type,
            position: PinPosition { x, y, angle: 0.0 },
            ..Pin::default()
        }
    }

    fn test_component(
        reference: &str,
        library_id: &str,
        x: f64,
        y: f64,
        pins: Vec<ComponentPin>,
        value: &str,
    ) -> Component {
        Component {
            id: Uuid::new_v4(),
            reference_designator: reference.to_string(),
            properties: vec![
                ComponentProperty { name: "Reference".to_string(), value: reference.to_string() },
                ComponentProperty { name: "Value".to_string(), value: value.to_string() },
            ],
            placement: ComponentPlacement {
                position: Point::new(x, y),
                rotation: 0.0,
                unit: 1,
                body_style: 1,
                mirror: None,
            },
            library_id: library_id.to_string(),
            pins,
            ..Component::default()
        }
    }

    fn test_label(name: &str, label_type: LabelType, x: f64, y: f64) -> Label {
        Label {
            id: Uuid::new_v4(),
            name: name.to_string(),
            label_type,
            position: LabelPosition { x, y, rotation: 0.0 },
            ..Label::default()
        }
    }

    #[test]
    fn local_labels_are_qualified_per_sheet_and_do_not_duplicate() {
        let root_id = Uuid::new_v4();
        let child_id = Uuid::new_v4();
        let r1 = test_component("R1", "Device:R", 0.0, 0.0, Vec::new(), "10k");
        let r2 = test_component("R2", "Device:R", 0.0, 0.0, Vec::new(), "10k");
        let symbol = Symbol {
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            pins: vec![test_pin("1", "~", PinType::Passive, 0.0, 0.0)],
            ..Symbol::default()
        };
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            children: vec![child_id],
            components: vec![r1.id],
            labels: vec![test_label("A", LabelType::Local, 0.0, 0.0)],
            ..Sheet::default()
        };
        let child = Sheet {
            id: child_id,
            name: "Sub".to_string(),
            parent: Some(root_id),
            components: vec![r2.id],
            labels: vec![test_label("A", LabelType::Local, 0.0, 0.0)],
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root, child],
            symbols: vec![symbol],
            components: vec![r1, r2],
            ..SchematicData::default()
        };

        let connectivity = derive_connectivity(&data);
        let names: Vec<&str> = connectivity.nets.iter().map(|net| net.name.as_str()).collect();
        assert_eq!(names, vec!["/A", "/Sub/A"]);
        assert_eq!(connectivity.nets[0].pins[0].reference, "R1");
        assert_eq!(connectivity.nets[1].pins[0].reference, "R2");
        let erc = crate::run_erc(&derive_netlist(&data));
        assert!(erc.violations.iter().all(|v| v.rule_id != "duplicate-net-name"));
    }

    #[test]
    fn global_label_name_beats_lexicographically_smaller_local_label() {
        let r1 = test_component("R1", "Device:R", 0.0, 0.0, Vec::new(), "10k");
        let symbol = Symbol {
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            pins: vec![test_pin("1", "~", PinType::Passive, 0.0, 0.0)],
            ..Symbol::default()
        };
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            components: vec![r1.id],
            labels: vec![
                test_label("ALOCAL", LabelType::Local, 0.0, 0.0),
                test_label("ZGLOBAL", LabelType::Global, 0.0, 0.0),
            ],
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root],
            symbols: vec![symbol],
            components: vec![r1],
            ..SchematicData::default()
        };

        let connectivity = derive_connectivity(&data);
        assert_eq!(connectivity.nets.len(), 1);
        assert_eq!(connectivity.nets[0].name, "ZGLOBAL");
    }

    #[test]
    fn hidden_power_pin_joins_global_net_and_power_symbols_are_not_netlist_components() {
        let mut hidden = test_pin("8", "VCC", PinType::Power, 2.54, 0.0);
        hidden.visible = false;
        let ic_symbol = Symbol {
            name: "Test:IC".to_string(),
            library: "Test".to_string(),
            pins: vec![test_pin("1", "IN", PinType::Input, 0.0, 0.0), hidden],
            ..Symbol::default()
        };
        let power_symbol = Symbol {
            name: "power:VCC".to_string(),
            library: "power".to_string(),
            power: true,
            pins: vec![test_pin("1", "VCC", PinType::Power, 0.0, 0.0)],
            ..Symbol::default()
        };
        let u1 = test_component("U1", "Test:IC", 0.0, 0.0, Vec::new(), "IC");
        let pwr = test_component("#PWR01", "power:VCC", 10.0, 0.0, Vec::new(), "VCC");
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            components: vec![u1.id, pwr.id],
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root],
            symbols: vec![ic_symbol, power_symbol],
            components: vec![u1, pwr],
            ..SchematicData::default()
        };

        let connectivity = derive_connectivity(&data);
        let vcc = connectivity.nets.iter().find(|net| net.name == "VCC").expect("VCC net");
        let pins: Vec<String> =
            vcc.pins.iter().map(|pin| format!("{}.{}", pin.reference, pin.pin_number)).collect();
        assert!(pins.contains(&"U1.8".to_string()), "VCC pins: {pins:?}");
        assert!(pins.contains(&"#PWR01.1".to_string()), "VCC pins: {pins:?}");

        let netlist = derive_netlist(&data);
        assert_eq!(netlist.symbols.len(), 1);
        assert_eq!(netlist.symbols[0].name, "U1");
        let document = crate::to_kicad_netlist(&netlist);
        assert!(document.contains("(ref \"U1\")"), "{document}");
        assert!(document.contains("(pin \"8\")"), "{document}");
        assert!(!document.contains("#PWR01"), "{document}");
    }

    #[test]
    fn kicad_export_includes_components_fields_libparts_libraries_and_nets() {
        let mut r1 = test_component("R1", "Device:R", 0.0, 0.0, Vec::new(), "10k");
        r1.properties.push(ComponentProperty {
            name: "Footprint".to_string(),
            value: "Resistor_SMD:R_0805".to_string(),
        });
        let symbol = Symbol {
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            properties: vec![
                ComponentProperty { name: "Reference".to_string(), value: "R".to_string() },
                ComponentProperty { name: "Value".to_string(), value: "R".to_string() },
                ComponentProperty {
                    name: "Description".to_string(),
                    value: "Resistor".to_string(),
                },
            ],
            pins: vec![test_pin("1", "~", PinType::Passive, 0.0, 0.0)],
            ..Symbol::default()
        };
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            components: vec![r1.id],
            labels: vec![test_label("SIG", LabelType::Local, 0.0, 0.0)],
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root],
            symbols: vec![symbol],
            components: vec![r1],
            ..SchematicData::default()
        };
        let export = export_kicad_netlist(&data);
        assert!(export.starts_with("(export (version \"E\")\n"), "{export}");
        assert!(export.contains("(design"), "{export}");
        assert!(export.contains("(ref \"R1\")"), "{export}");
        assert!(export.contains("(value \"10k\")"), "{export}");
        assert!(
            export.contains("(field (name \"Footprint\") \"Resistor_SMD:R_0805\")"),
            "{export}"
        );
        assert!(
            export.contains("(libsource (lib \"Device\") (part \"R\") (description \"Resistor\"))"),
            "{export}"
        );
        assert!(export.contains("(libpart"), "{export}");
        assert!(export.contains("(libraries"), "{export}");
        assert!(export.contains("(logical \"Device\")"), "{export}");
        assert!(export.contains("(name \"/SIG\")"), "{export}");
        assert!(export.contains("(pintype \"passive\")"), "{export}");
        assert!(export.ends_with(")\n"));
    }

    #[test]
    fn selected_alternate_pin_name_and_type_drive_erc() {
        let mut pin = test_pin("1", "GPIO", PinType::Input, 0.0, 0.0);
        pin.alternates =
            vec![PinAlternate { name: "ALT".to_string(), electrical_type: PinType::Output }];
        let symbol = Symbol {
            name: "Test:U".to_string(),
            library: "Test".to_string(),
            pins: vec![pin],
            ..Symbol::default()
        };
        let selected = vec![ComponentPin {
            number: "1".to_string(),
            uuid: None,
            alternate: "ALT".to_string(),
        }];
        let u1 = test_component("U1", "Test:U", 0.0, 0.0, selected.clone(), "U");
        let u2 = test_component("U2", "Test:U", 0.0, 0.0, selected, "U");
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            components: vec![u1.id, u2.id],
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root],
            symbols: vec![symbol],
            components: vec![u1, u2],
            ..SchematicData::default()
        };

        let connectivity = derive_connectivity(&data);
        assert_eq!(connectivity.nets.len(), 1);
        assert!(connectivity.nets[0].pins.iter().all(|pin| pin.pin_name == "ALT"));
        let result = run_connectivity_erc(&data);
        assert!(
            result.violations.iter().any(|violation| violation.rule_id == "pin_to_pin"),
            "expected output conflict from selected alternate: {:?}",
            result.violations
        );
    }

    #[test]
    fn erc_matches_kicad_pin_conflicts_drivers_and_connectivity_rules() {
        let resistor = Symbol {
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            pins: vec![
                test_pin("1", "~", PinType::Passive, 0.0, 0.0),
                test_pin("2", "~", PinType::Passive, 0.0, -2.54),
            ],
            ..Symbol::default()
        };
        let input = Symbol {
            name: "Test:IN".to_string(),
            library: "Test".to_string(),
            pins: vec![test_pin("1", "IN", PinType::Input, 0.0, 0.0)],
            ..Symbol::default()
        };
        let gnd = Symbol {
            name: "power:GND".to_string(),
            library: "power".to_string(),
            power: true,
            pins: vec![test_pin("1", "GND", PinType::Power, 0.0, 0.0)],
            ..Symbol::default()
        };
        let r1 = test_component("R1", "Device:R", 0.0, 0.0, Vec::new(), "10k");
        let u1 = test_component("U1", "Test:IN", 0.0, 0.0, Vec::new(), "IN");
        let r2 = test_component("R2", "Device:R", 30.0, 0.0, Vec::new(), "10k");
        let pwr = test_component("#PWR01", "power:GND", 20.0, 0.0, Vec::new(), "GND");
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            components: vec![r1.id, u1.id, r2.id, pwr.id],
            wires: vec![Wire {
                id: Uuid::new_v4(),
                points: vec![Point::new(0.0, 0.0), Point::new(10.16, 0.0)],
                ..Wire::default()
            }],
            labels: vec![
                test_label("A", LabelType::Local, 2.54, 0.0),
                test_label("B", LabelType::Global, 2.54, 0.0),
                test_label("C", LabelType::Local, 30.0, 0.0),
            ],
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root],
            symbols: vec![resistor, input, gnd],
            components: vec![r1, u1, r2, pwr],
            ..SchematicData::default()
        };

        let result = run_connectivity_erc(&data);
        let rules: Vec<&str> = result.violations.iter().map(|v| v.rule_id.as_str()).collect();
        assert!(
            result.violations.iter().all(|v| v.rule_id != "pin_not_driven"),
            "a passive pin drives an input pin: {:?}",
            result.violations
        );
        let multiple = result
            .violations
            .iter()
            .find(|v| v.rule_id == "multiple_net_names")
            .expect("multiple net names warning");
        assert_eq!(
            multiple.description,
            "Both B and A are attached to the same items; B will be used in the netlist"
        );
        let wire = result
            .violations
            .iter()
            .find(|v| v.rule_id == "unconnected_wire_endpoint")
            .expect("dangling wire warning");
        assert_eq!(wire.position, Some(Point::new(0.0, 0.0)));
        assert!(rules.contains(&"isolated_pin_label"), "{rules:?}");
        assert!(rules.contains(&"power_pin_not_driven"), "{rules:?}");
        assert!(result.violations.iter().any(|v| {
            v.rule_id == "pin_not_connected" && v.position == Some(Point::new(0.0, 2.54))
        }));
    }

    #[test]
    fn erc_reports_no_connect_flag_connected_and_dangling() {
        let resistor = Symbol {
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            pins: vec![
                test_pin("1", "~", PinType::Passive, 0.0, 0.0),
                test_pin("2", "~", PinType::Passive, 0.0, -2.54),
            ],
            ..Symbol::default()
        };
        let r1 = test_component("R1", "Device:R", 0.0, 0.0, Vec::new(), "10k");
        let r2 = test_component("R2", "Device:R", 5.08, 0.0, Vec::new(), "10k");
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            components: vec![r1.id, r2.id],
            wires: vec![Wire {
                id: Uuid::new_v4(),
                points: vec![Point::new(0.0, 0.0), Point::new(5.08, 0.0)],
                ..Wire::default()
            }],
            no_connects: vec![
                NoConnect {
                    id: Uuid::new_v4(),
                    position: Point::new(0.0, 0.0),
                    ..NoConnect::default()
                },
                NoConnect {
                    id: Uuid::new_v4(),
                    position: Point::new(5.08, 2.54),
                    ..NoConnect::default()
                },
                NoConnect {
                    id: Uuid::new_v4(),
                    position: Point::new(20.0, 20.0),
                    ..NoConnect::default()
                },
            ],
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root],
            symbols: vec![resistor],
            components: vec![r1, r2],
            ..SchematicData::default()
        };

        let result = run_connectivity_erc(&data);
        let connected =
            result.violations.iter().filter(|v| v.rule_id == "no_connect_connected").count();
        assert_eq!(connected, 1, "{:?}", result.violations);
        let dangling =
            result.violations.iter().filter(|v| v.rule_id == "no_connect_dangling").count();
        assert_eq!(dangling, 1, "{:?}", result.violations);
        let unconnected: Vec<Point> = result
            .violations
            .iter()
            .filter(|v| v.rule_id == "pin_not_connected")
            .filter_map(|v| v.position)
            .collect();
        assert_eq!(unconnected, vec![Point::new(0.0, 2.54)]);
    }

    #[test]
    fn erc_severity_overrides_ignore_and_rewrite_findings() {
        assert!(CONNECTIVITY_ERC_RULES.iter().any(|(id, severity)| {
            *id == "pin_not_connected" && *severity == ViolationSeverity::Error
        }));
        assert!(CONNECTIVITY_ERC_RULES.iter().any(|(id, severity)| {
            *id == "label_dangling" && *severity == ViolationSeverity::Error
        }));
        let result = ConnectivityErcResult {
            valid: true,
            violations: vec![
                ConnectivityViolation {
                    rule_id: "label_dangling".to_string(),
                    description: "Label not connected".to_string(),
                    severity: ViolationSeverity::Warning,
                    sheet_id: None,
                    position: None,
                },
                ConnectivityViolation {
                    rule_id: "similar_labels".to_string(),
                    description: "Labels are similar".to_string(),
                    severity: ViolationSeverity::Warning,
                    sheet_id: None,
                    position: None,
                },
            ],
        };
        let mut overrides: BTreeMap<String, Option<ViolationSeverity>> = BTreeMap::new();
        overrides.insert("label_dangling".to_string(), Some(ViolationSeverity::Error));
        overrides.insert("similar_labels".to_string(), None);
        let adjusted = apply_erc_severity_overrides(result, &overrides);
        assert!(!adjusted.valid);
        assert_eq!(adjusted.violations.len(), 1);
        assert_eq!(adjusted.violations[0].rule_id, "label_dangling");
        assert_eq!(adjusted.violations[0].severity, ViolationSeverity::Error);
    }

    #[test]
    fn erc_reports_name_value_grid_and_ground_rules() {
        let resistor = Symbol {
            name: "Device:R".to_string(),
            library: "Device".to_string(),
            pins: vec![test_pin("1", "~", PinType::Passive, 0.0, 0.0)],
            ..Symbol::default()
        };
        let ic = Symbol {
            name: "Test:IC".to_string(),
            library: "Test".to_string(),
            pins: vec![
                test_pin("1", "GND", PinType::PowerOut, 0.0, 0.0),
                test_pin("2", "GND", PinType::PowerOut, 0.0, -2.54),
            ],
            ..Symbol::default()
        };
        let gnd = Symbol {
            name: "power:GND".to_string(),
            library: "power".to_string(),
            power: true,
            pins: vec![test_pin("1", "GND", PinType::Power, 0.0, 0.0)],
            ..Symbol::default()
        };
        let mut r1 = test_component("R1", "Device:R", 0.0, 0.0, Vec::new(), "10k");
        r1.properties
            .push(ComponentProperty { name: "Note ".to_string(), value: "trim me".to_string() });
        let u1 = test_component("U1", "Test:IC", 20.32, 20.32, Vec::new(), "IC");
        let pwr = test_component("#PWR01", "power:GND", 45.72, 45.72, Vec::new(), "");
        let root_id = Uuid::new_v4();
        let mut root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            components: vec![r1.id, u1.id, pwr.id],
            wires: vec![
                Wire {
                    id: Uuid::new_v4(),
                    points: vec![Point::new(12.7, 12.7), Point::new(38.1, 12.7)],
                    ..Wire::default()
                },
                Wire {
                    id: Uuid::new_v4(),
                    points: vec![Point::new(25.4, 0.0), Point::new(25.4, 25.4)],
                    ..Wire::default()
                },
                Wire {
                    id: Uuid::new_v4(),
                    points: vec![Point::new(1.0, 1.0), Point::new(2.54, 1.27)],
                    ..Wire::default()
                },
            ],
            labels: vec![
                test_label("GND", LabelType::Local, 20.32, 20.32),
                test_label("VCC", LabelType::Global, 20.32, 22.86),
                test_label("VCC", LabelType::Local, 30.48, 30.48),
                test_label("vcc", LabelType::Global, 35.56, 35.56),
                test_label("   ", LabelType::Local, 40.64, 40.64),
                test_label("X", LabelType::Local, 25.4, 12.7),
            ],
            ..Sheet::default()
        };
        let child_a = Uuid::new_v4();
        let child_b = Uuid::new_v4();
        root.children = vec![child_a, child_b];
        let dup_a = Sheet {
            id: child_a,
            name: "Dup".to_string(),
            parent: Some(root_id),
            position: Point::new(0.0, 0.0),
            ..Sheet::default()
        };
        let dup_b = Sheet {
            id: child_b,
            name: "dup".to_string(),
            parent: Some(root_id),
            position: Point::new(10.16, 0.0),
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root, dup_a, dup_b],
            symbols: vec![resistor, ic, gnd],
            components: vec![r1, u1, pwr],
            ..SchematicData::default()
        };

        let result = run_connectivity_erc(&data);
        let rules: Vec<&str> = result.violations.iter().map(|v| v.rule_id.as_str()).collect();
        for expected in [
            "similar_labels",
            "same_local_global_label",
            "empty_label_name",
            "empty_power_value",
            "field_name_whitespace",
            "endpoint_off_grid",
            "label_multiple_wires",
            "ground_pin_not_ground",
            "duplicate_sheet_names",
        ] {
            assert!(rules.contains(&expected), "missing {expected}: {rules:?}");
        }
        assert!(result.violations.iter().any(|v| {
            v.rule_id == "field_name_whitespace" && v.description.contains("'Note '")
        }));
        assert!(result.violations.iter().any(|v| {
            v.rule_id == "endpoint_off_grid" && v.position == Some(Point::new(1.0, 1.0))
        }));
        assert!(result.violations.iter().any(|v| {
            v.rule_id == "label_multiple_wires" && v.position == Some(Point::new(25.4, 12.7))
        }));
        assert!(result.violations.iter().any(|v| {
            v.rule_id == "ground_pin_not_ground" && v.position == Some(Point::new(20.32, 22.86))
        }));
    }

    #[test]
    fn bus_labels_expand_vector_and_group_members() {
        assert_eq!(
            parse_bus_members("DATA[0..3]"),
            Some(vec!["DATA0", "DATA1", "DATA2", "DATA3"].into_iter().map(String::from).collect())
        );
        assert_eq!(
            parse_bus_members("D[2..0]"),
            Some(vec!["D2", "D1", "D0"].into_iter().map(String::from).collect())
        );
        assert_eq!(
            parse_bus_members("CTRL{EN RST}"),
            Some(vec!["CTRL.EN", "CTRL.RST"].into_iter().map(String::from).collect())
        );
        assert_eq!(
            parse_bus_members("{EN RST}"),
            Some(vec!["EN", "RST"].into_iter().map(String::from).collect())
        );
        assert_eq!(
            parse_bus_members("BUS{A[0..1] B}"),
            Some(vec!["BUS.A0", "BUS.A1", "BUS.B"].into_iter().map(String::from).collect())
        );
        assert_eq!(parse_bus_members("NET"), None);
        assert_eq!(parse_bus_members("DATA[a..b]"), None);
        assert_eq!(parse_bus_members("DATA[]"), None);
        assert_eq!(parse_bus_members("DATA[-1..2]"), None);
        assert_eq!(parse_bus_members("DATA[0..2000]"), None);
        assert_eq!(parse_bus_members("D_{[0..1]"), None);
        assert!(CONNECTIVITY_ERC_RULES.iter().any(|(id, severity)| {
            *id == "net_not_bus_member" && *severity == ViolationSeverity::Warning
        }));
        for rule in ["bus_definition_conflict", "bus_to_bus_conflict", "bus_to_net_conflict"] {
            assert!(
                CONNECTIVITY_ERC_RULES
                    .iter()
                    .any(|(id, severity)| { *id == rule && *severity == ViolationSeverity::Error })
            );
        }
    }

    #[test]
    fn bus_markup_and_alias_expansion_cover_nesting_and_cycles() {
        let members = |names: &[&str]| -> Option<Vec<String>> {
            Some(names.iter().map(|name| (*name).to_string()).collect())
        };
        assert_eq!(
            parse_bus_members("MEM{D_{[1..2]} ~{LATCH}}"),
            members(&["MEM.D1", "MEM.D2", "MEM.LATCH"])
        );
        assert_eq!(
            parse_bus_members("BUS{\"NET ONE\" ~{LATCH}}"),
            members(&["BUS.NET ONE", "BUS.LATCH"])
        );
        let mut aliases = BTreeMap::new();
        aliases.insert("USB".to_string(), vec!["DP".to_string(), "DM".to_string()]);
        aliases.insert("SERDES".to_string(), vec!["BOOT.SDA".to_string(), "BOOT{USB}".to_string()]);
        assert_eq!(parse_bus_members_with_aliases("{USB}", &aliases), members(&["DP", "DM"]));
        assert_eq!(
            parse_bus_members_with_aliases("USB1{USB}", &aliases),
            members(&["USB1.DP", "USB1.DM"])
        );
        assert_eq!(
            parse_bus_members_with_aliases("S0{SERDES}", &aliases),
            members(&["S0.BOOT.SDA", "S0.BOOT.DP", "S0.BOOT.DM"])
        );
        let mut cyclic = BTreeMap::new();
        cyclic.insert("A".to_string(), vec!["{B}".to_string()]);
        cyclic.insert("B".to_string(), vec!["{A}".to_string()]);
        assert_eq!(parse_bus_members_with_aliases("{A}", &cyclic), None);
    }

    fn bus_fixture(wire_label: &str) -> SchematicData {
        let root_id = Uuid::new_v4();
        let bus = Bus {
            id: Uuid::new_v4(),
            points: vec![Point::new(0.0, 0.0), Point::new(20.32, 0.0)],
            ..Bus::default()
        };
        let entry = BusEntry {
            id: Uuid::new_v4(),
            position: Point::new(5.08, 0.0),
            size: Point::new(2.54, 2.54),
            ..BusEntry::default()
        };
        let wire = Wire {
            id: Uuid::new_v4(),
            points: vec![Point::new(7.62, 2.54), Point::new(12.7, 2.54)],
            ..Wire::default()
        };
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            buses: vec![bus],
            bus_entries: vec![entry],
            wires: vec![wire],
            labels: vec![
                test_label("DATA[0..3]", LabelType::Local, 0.0, 0.0),
                test_label(wire_label, LabelType::Local, 12.7, 2.54),
            ],
            ..Sheet::default()
        };
        SchematicData { sheets: vec![root], ..SchematicData::default() }
    }

    #[test]
    fn bus_labels_do_not_create_signal_nets_or_dangling_errors() {
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            wires: vec![Wire {
                id: Uuid::new_v4(),
                points: vec![Point::new(0.0, 0.0), Point::new(10.16, 0.0)],
                ..Wire::default()
            }],
            labels: vec![test_label("DATA[0..3]", LabelType::Local, 0.0, 0.0)],
            ..Sheet::default()
        };
        let data = SchematicData { sheets: vec![root], ..SchematicData::default() };
        let connectivity = derive_connectivity(&data);
        assert!(
            connectivity
                .nets
                .iter()
                .all(|net| { net.label_ids.is_empty() && !net.name.contains("DATA[0..3]") })
        );
        let result = run_connectivity_erc(&data);
        assert!(result.violations.iter().all(|violation| {
            violation.rule_id != "label_dangling" && violation.rule_id != "isolated_pin_label"
        }));
    }

    #[test]
    fn wire_ending_at_bus_entry_with_matching_member_is_connected() {
        let data = bus_fixture("DATA2");
        let result = run_connectivity_erc(&data);
        let rules: Vec<&str> = result.violations.iter().map(|v| v.rule_id.as_str()).collect();
        assert!(!rules.contains(&"unconnected_wire_endpoint"), "{rules:?}");
        assert!(!rules.contains(&"net_not_bus_member"), "{rules:?}");
    }

    #[test]
    fn wire_label_must_be_member_of_attached_bus() {
        let data = bus_fixture("OTHER");
        let result = run_connectivity_erc(&data);
        assert!(result.violations.iter().any(|violation| {
            violation.rule_id == "net_not_bus_member"
                && violation.description.contains("'OTHER'")
                && violation.position == Some(Point::new(5.08, 0.0))
        }));
    }

    #[test]
    fn alias_bus_members_drive_erc_and_net_synthesis() {
        let mut data = bus_fixture("DM");
        data.sheets[0].labels[0].name = "{USB}".to_string();
        data.sheets[0].bus_aliases.push(BusAlias::new("USB", ["DP", "DM"]));
        let wire_label_id = data.sheets[0].labels[1].id;
        let connectivity = derive_connectivity(&data);
        assert!(connectivity.nets.iter().any(|net| net.label_ids.contains(&wire_label_id)));
        assert!(!connectivity.nets.iter().any(|net| net.name.contains("{USB}")));
        let result = run_connectivity_erc(&data);
        assert!(
            result.violations.iter().all(|v| v.rule_id != "net_not_bus_member"),
            "{:?}",
            result.violations
        );

        let mut wrong = bus_fixture("OTHER");
        wrong.sheets[0].labels[0].name = "{USB}".to_string();
        wrong.sheets[0].bus_aliases.push(BusAlias::new("USB", ["DP", "DM"]));
        let result = run_connectivity_erc(&wrong);
        assert!(
            result
                .violations
                .iter()
                .any(|v| v.rule_id == "net_not_bus_member"
                    && v.position == Some(Point::new(5.08, 0.0))),
            "{:?}",
            result.violations
        );
    }

    #[test]
    fn bus_definition_conflict_reports_only_different_alias_members() {
        let root_id = Uuid::new_v4();
        let child_id = Uuid::new_v4();
        let identical_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            bus_aliases: vec![BusAlias::new("USB", ["DP", "DM"])],
            ..Sheet::default()
        };
        let child = Sheet {
            id: child_id,
            name: "Sub".to_string(),
            parent: Some(root_id),
            bus_aliases: vec![BusAlias::new("USB", ["DP", "DM", "VBUS"])],
            ..Sheet::default()
        };
        let identical = Sheet {
            id: identical_id,
            name: "Other".to_string(),
            parent: Some(root_id),
            bus_aliases: vec![BusAlias::new("USB", ["DM", "DP"])],
            ..Sheet::default()
        };
        let data =
            SchematicData { sheets: vec![root, child, identical], ..SchematicData::default() };
        let result = run_connectivity_erc(&data);
        let conflicts: Vec<&ConnectivityViolation> =
            result.violations.iter().filter(|v| v.rule_id == "bus_definition_conflict").collect();
        assert_eq!(conflicts.len(), 1, "{:?}", result.violations);
        assert_eq!(conflicts[0].severity, ViolationSeverity::Error);
        assert_eq!(conflicts[0].sheet_id, Some(child_id));
        assert_eq!(conflicts[0].position, Some(Point::new(0.0, 0.0)));
        assert!(conflicts[0].description.contains("Root"));
        assert!(conflicts[0].description.contains("Sub"));
    }

    #[test]
    fn bus_to_net_conflict_reports_wrong_label_type_on_each_geometry() {
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            buses: vec![Bus {
                id: Uuid::new_v4(),
                points: vec![Point::new(0.0, 0.0), Point::new(10.16, 0.0)],
                ..Bus::default()
            }],
            wires: vec![Wire {
                id: Uuid::new_v4(),
                points: vec![Point::new(0.0, 5.08), Point::new(10.16, 5.08)],
                ..Wire::default()
            }],
            labels: vec![
                test_label("DATA[0..1]", LabelType::Local, 0.0, 0.0),
                test_label("DATA[0..1]", LabelType::Local, 2.54, 5.08),
                test_label("SIG", LabelType::Local, 5.08, 0.0),
            ],
            ..Sheet::default()
        };
        let data = SchematicData { sheets: vec![root], ..SchematicData::default() };
        let result = run_connectivity_erc(&data);
        let conflicts: Vec<&ConnectivityViolation> =
            result.violations.iter().filter(|v| v.rule_id == "bus_to_net_conflict").collect();
        assert_eq!(conflicts.len(), 2, "{:?}", result.violations);
        assert!(conflicts.iter().all(|v| v.severity == ViolationSeverity::Error));
        assert!(conflicts.iter().all(|v| v.sheet_id == Some(root_id)));
        let positions: BTreeSet<(u64, u64)> = conflicts
            .iter()
            .filter_map(|v| v.position)
            .map(|p| (p.x.to_bits(), p.y.to_bits()))
            .collect();
        assert!(positions.contains(&(2.54f64.to_bits(), 5.08f64.to_bits())));
        assert!(positions.contains(&(5.08f64.to_bits(), 0.0f64.to_bits())));
    }

    fn member_bus_sheet(
        id: Uuid,
        name: &str,
        parent: Option<Uuid>,
        bus_type: LabelType,
        wire_label: &str,
    ) -> Sheet {
        let bus = Bus {
            id: Uuid::new_v4(),
            points: vec![Point::new(0.0, 0.0), Point::new(20.0, 0.0)],
            ..Bus::default()
        };
        let entry = BusEntry {
            id: Uuid::new_v4(),
            position: Point::new(5.08, 0.0),
            size: Point::new(2.54, 2.54),
            ..BusEntry::default()
        };
        let wire = Wire {
            id: Uuid::new_v4(),
            points: vec![Point::new(7.62, 2.54), Point::new(15.24, 2.54)],
            ..Wire::default()
        };
        Sheet {
            id,
            name: name.to_string(),
            parent,
            buses: vec![bus],
            bus_entries: vec![entry],
            wires: vec![wire],
            labels: vec![
                test_label("DATA[0..1]", bus_type, 0.0, 0.0),
                test_label(wire_label, LabelType::Local, 15.24, 2.54),
            ],
            ..Sheet::default()
        }
    }

    #[test]
    fn global_bus_member_nets_merge_across_sheets_and_local_ones_stay_scoped() {
        let root_id = Uuid::new_v4();
        let child_id = Uuid::new_v4();
        let global_data = SchematicData {
            sheets: vec![
                member_bus_sheet(root_id, "Root", None, LabelType::Global, "DATA1"),
                member_bus_sheet(child_id, "Sub", Some(root_id), LabelType::Global, "DATA1"),
            ],
            ..SchematicData::default()
        };
        let connectivity = derive_connectivity(&global_data);
        let data1: Vec<&DerivedNet> =
            connectivity.nets.iter().filter(|net| net.name == "DATA1").collect();
        assert_eq!(data1.len(), 1, "{:?}", connectivity.nets);
        assert_eq!(data1[0].label_ids.len(), 2);
        assert!(!connectivity.nets.iter().any(|net| net.name.contains("DATA0")));

        let local_data = SchematicData {
            sheets: vec![
                member_bus_sheet(root_id, "Root", None, LabelType::Local, "DATA1"),
                member_bus_sheet(child_id, "Sub", Some(root_id), LabelType::Local, "DATA1"),
            ],
            ..SchematicData::default()
        };
        let connectivity = derive_connectivity(&local_data);
        let names: Vec<&str> = connectivity.nets.iter().map(|net| net.name.as_str()).collect();
        assert!(names.contains(&"/DATA1"), "{names:?}");
        assert!(names.contains(&"/Sub/DATA1"), "{names:?}");
        assert_eq!(connectivity.nets.len(), 2, "{names:?}");
        assert!(connectivity.nets.iter().all(|net| net.label_ids.len() == 1));
    }

    fn directive_label(position: Point, net_class: &str, component_class: &str) -> DirectiveLabel {
        let mut fields = Vec::new();
        if !net_class.is_empty() {
            fields.push(DirectiveField {
                name: "Net Class".to_string(),
                value: net_class.to_string(),
                preserved: Vec::new(),
            });
        }
        if !component_class.is_empty() {
            fields.push(DirectiveField {
                name: "Component Class".to_string(),
                value: component_class.to_string(),
                preserved: Vec::new(),
            });
        }
        DirectiveLabel { id: Uuid::new_v4(), position, fields, ..DirectiveLabel::default() }
    }

    fn area_covering(points: Vec<Point>) -> RuleArea {
        RuleArea { id: Uuid::new_v4(), points, ..RuleArea::default() }
    }

    #[test]
    fn directive_on_wire_assigns_net_class_and_erc_checks_definition_and_dangling() {
        let root_id = Uuid::new_v4();
        let wire = Wire {
            id: Uuid::new_v4(),
            points: vec![Point::new(0.0, 0.0), Point::new(10.16, 0.0)],
            ..Wire::default()
        };
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            wires: vec![wire],
            labels: vec![test_label("N1", LabelType::Local, 10.16, 0.0)],
            directive_labels: vec![
                directive_label(Point::new(5.08, 0.0), "HV", ""),
                directive_label(Point::new(50.8, 50.8), "HV", ""),
            ],
            ..Sheet::default()
        };
        let data = SchematicData { sheets: vec![root], ..SchematicData::default() };
        let connectivity = derive_connectivity(&data);
        assert_eq!(connectivity.nets.len(), 1);
        let assignments = derive_class_assignments(&data);
        assert_eq!(assignments.for_net(connectivity.nets[0].id), ["HV".to_string()]);
        assert!(assignments.component_classes.is_empty());

        let undefined = run_connectivity_erc(&data);
        let undefined_count = undefined
            .violations
            .iter()
            .filter(|violation| violation.rule_id == "undefined_netclass")
            .count();
        assert_eq!(undefined_count, 2, "{:?}", undefined.violations);
        assert!(undefined.violations.iter().all(|violation| {
            !(violation.rule_id == "label_dangling"
                && violation.position == Some(Point::new(5.08, 0.0)))
        }));
        assert!(undefined.violations.iter().any(|violation| {
            violation.rule_id == "label_dangling"
                && violation.position == Some(Point::new(50.8, 50.8))
                && violation.description == "Directive label is not connected"
        }));

        let defined = run_connectivity_erc_with_netclasses(&data, &["HV".to_string()]);
        let undefined_count = defined
            .violations
            .iter()
            .filter(|violation| violation.rule_id == "undefined_netclass")
            .count();
        assert_eq!(undefined_count, 0, "{:?}", defined.violations);
        assert!(defined.violations.iter().any(|violation| {
            violation.rule_id == "label_dangling"
                && violation.position == Some(Point::new(50.8, 50.8))
        }));
        assert!(CONNECTIVITY_ERC_RULES.iter().any(|(rule, severity)| {
            *rule == "undefined_netclass" && *severity == ViolationSeverity::Error
        }));
        assert_eq!(CONNECTIVITY_ERC_RULES.len(), 30);
    }

    #[test]
    fn rule_area_border_directives_apply_to_covered_nets_and_components() {
        let wire = Wire {
            id: Uuid::new_v4(),
            points: vec![Point::new(0.0, 0.0), Point::new(10.16, 0.0)],
            ..Wire::default()
        };
        let crossing = Wire {
            id: Uuid::new_v4(),
            points: vec![Point::new(-5.08, 5.08), Point::new(15.24, 5.08)],
            ..Wire::default()
        };
        let inside = test_component("R1", "Device:R", 5.08, 0.0, Vec::new(), "10k");
        let mut outside = test_component("R2", "Device:R", 30.48, 0.0, Vec::new(), "10k");
        outside.properties.push(ComponentProperty {
            name: "ComponentClass".to_string(),
            value: "PROP_CLASS".to_string(),
        });
        let wire_id = wire.id;
        let crossing_id = crossing.id;
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            components: vec![inside.id, outside.id],
            wires: vec![wire, crossing],
            rule_areas: vec![area_covering(vec![
                Point::new(-2.54, -2.54),
                Point::new(12.7, -2.54),
                Point::new(12.7, 7.62),
                Point::new(-2.54, 7.62),
            ])],
            directive_labels: vec![
                directive_label(Point::new(5.08, 7.62), "HV", "CLASS_1"),
                directive_label(Point::new(10.16, 7.62), "LV", ""),
            ],
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root],
            components: vec![inside.clone(), outside.clone()],
            ..SchematicData::default()
        };
        let connectivity = derive_connectivity(&data);
        let n1 = connectivity
            .nets
            .iter()
            .find(|net| net.wire_ids.contains(&wire_id))
            .expect("first wire net");
        let cross = connectivity
            .nets
            .iter()
            .find(|net| net.wire_ids.contains(&crossing_id))
            .expect("crossing wire net");
        let assignments = derive_class_assignments(&data);
        assert_eq!(assignments.for_net(n1.id), ["HV".to_string(), "LV".to_string()]);
        assert_eq!(assignments.for_net(cross.id), ["HV".to_string(), "LV".to_string()]);
        assert_eq!(assignments.for_component(inside.id), ["CLASS_1".to_string()]);
        assert_eq!(assignments.for_component(outside.id), ["PROP_CLASS".to_string()]);

        let result =
            run_connectivity_erc_with_netclasses(&data, &["HV".to_string(), "LV".to_string()]);
        assert!(
            result.violations.iter().all(|violation| violation.rule_id != "undefined_netclass"),
            "{:?}",
            result.violations
        );
        assert!(
            result.violations.iter().all(|violation| violation.rule_id != "label_dangling"),
            "{:?}",
            result.violations
        );
    }

    #[test]
    fn conflicting_bus_labels_report_multiple_net_names() {
        let root_id = Uuid::new_v4();
        let root = Sheet {
            id: root_id,
            name: "Root".to_string(),
            buses: vec![
                Bus {
                    id: Uuid::new_v4(),
                    points: vec![Point::new(0.0, 0.0), Point::new(10.16, 0.0)],
                    ..Bus::default()
                },
                Bus {
                    id: Uuid::new_v4(),
                    points: vec![Point::new(10.16, 0.0), Point::new(20.32, 0.0)],
                    ..Bus::default()
                },
            ],
            labels: vec![
                test_label("DATA[0..3]", LabelType::Local, 0.0, 0.0),
                test_label("ADDR[0..3]", LabelType::Local, 20.32, 0.0),
            ],
            ..Sheet::default()
        };
        let data = SchematicData { sheets: vec![root], ..SchematicData::default() };
        let result = run_connectivity_erc(&data);
        assert!(result.violations.iter().any(|violation| {
            violation.rule_id == "multiple_net_names"
                && violation.description.contains("DATA[0..3]")
                && violation.description.contains("ADDR[0..3]")
        }));
        assert!(result.violations.iter().any(|violation| {
            violation.rule_id == "bus_to_bus_conflict"
                && violation.severity == ViolationSeverity::Error
                && violation.description.contains("share no bus members")
        }));
        assert!(result.violations.iter().all(|v| v.rule_id != "label_dangling"));
    }

    #[test]
    fn pin_conflict_matrix_overrides_change_or_ignore_findings() {
        let symbol = Symbol {
            name: "Test:OUT".to_string(),
            library: "Test".to_string(),
            pins: vec![test_pin("1", "OUT", PinType::Output, 0.0, 0.0)],
            ..Symbol::default()
        };
        let u1 = test_component("U1", "Test:OUT", 0.0, 0.0, Vec::new(), "OUT");
        let u2 = test_component("U2", "Test:OUT", 0.0, 0.0, Vec::new(), "OUT");
        let root = Sheet {
            id: Uuid::new_v4(),
            name: "Root".to_string(),
            components: vec![u1.id, u2.id],
            ..Sheet::default()
        };
        let data = SchematicData {
            sheets: vec![root],
            symbols: vec![symbol],
            components: vec![u1, u2],
            ..SchematicData::default()
        };
        let default_result = run_connectivity_erc(&data);
        let default_conflict = default_result
            .violations
            .iter()
            .find(|violation| violation.rule_id == "pin_to_pin")
            .expect("default output conflict");
        assert_eq!(default_conflict.severity, ViolationSeverity::Error);

        let key = pin_conflict_key(PinType::Output, PinType::Output);
        assert_eq!(key, "Output|Output");
        assert_eq!(normalize_pin_conflict_key("Output|Output"), Some(key.clone()));
        assert_eq!(normalize_pin_conflict_key("Bogus|Input"), None);
        let warning = BTreeMap::from([(key.clone(), Some(ViolationSeverity::Warning))]);
        let result = run_connectivity_erc_with_options(&data, &[], &warning);
        let conflict = result
            .violations
            .iter()
            .find(|violation| violation.rule_id == "pin_to_pin")
            .expect("overridden output conflict");
        assert_eq!(conflict.severity, ViolationSeverity::Warning);
        let ignored = BTreeMap::from([(key, None)]);
        let result = run_connectivity_erc_with_options(&data, &[], &ignored);
        assert!(result.violations.iter().all(|violation| violation.rule_id != "pin_to_pin"));
    }
}
