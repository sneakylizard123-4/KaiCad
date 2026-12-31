//! Import and export for the supported subset of KiCad `.kicad_pcb` files.
//!
//! The importer maps board layers, named nets, Edge.Cuts outlines, footprints,
//! pad shapes, tracks, vias, copper arcs, zones, keepouts and board graphics into
//! [`pcb::PcbDesign`]. Constructs without a semantic model, including some setup
//! blocks, dimensions and footprint metadata, remain source-preserved. The
//! importer reports approximations instead of pretending the conversion is
//! lossless.
//!
//! The writer emits the modeled data plus preserved source nodes in a form KiCad
//! can open. Custom pad primitives still use their bounding rectangle for DRC.
//! Edge.Cuts arcs are sampled into the polygon outline, so exported outlines use
//! exact coordinates and no longer keep the original arc node.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use core::{Point, PreservedNode, SourceDocument};
use pcb::footprint::{FootprintText, Outline, OutlineShape, PadPosition, PadType};
use pcb::{
    BoardArc, BoardGraphic, BoardGraphicKind, BoardZone, Footprint, IslandRemoval, PcbDesign,
    PcbNet, Track, Via, ZoneFill, ZoneKeepout, sample_arc,
};
use uuid::Uuid;

use super::{ParseError, SExpr, parse_document, write_quoted};

/// A KaiCad footprint imported from a KiCad `.kicad_mod`, plus warnings.
#[derive(Debug, Clone)]
pub struct FootprintImport {
    /// Imported footprint. Its position is zero unless the file records one.
    pub footprint: Footprint,
    /// Deterministic messages describing data retained opaquely.
    pub warnings: Vec<String>,
}

/// A KaiCad board imported from a KiCad PCB, plus conversion warnings.
#[derive(Debug, Clone)]
pub struct PcbImport {
    /// Imported KaiCad board.
    pub design: PcbDesign,
    /// Deterministic messages describing constructs that were skipped or
    /// approximated. An empty list means the supported subset was complete.
    pub warnings: Vec<String>,
}

/// Parse `.kicad_pcb` source into a board and a list of conversion warnings.
///
/// This is the in-memory entry point; [`load_pcb`] reads a file. Unsupported
/// graphical or manufacturing constructs are skipped and reported, never
/// silently treated as supported. Malformed S-expressions and missing
/// structural data return [`ParseError`].
pub fn parse_pcb(input: &str) -> Result<PcbImport, ParseError> {
    let root = parse_document(input)?;
    let items =
        root.items().ok_or_else(|| ParseError::Syntax("expected a top-level list".to_string()))?;
    match items.first().and_then(SExpr::atom) {
        Some("kicad_pcb") => {}
        Some(other) => {
            return Err(ParseError::Unsupported(format!(
                "expected a kicad_pcb document, found '{other}'"
            )));
        }
        None => return Err(ParseError::Syntax("empty top-level list".to_string())),
    }

    let mut warnings = Warnings::default();
    let mut source = parse_source(&root);
    let (layers, stackup) = parse_layers(&root, &mut warnings)?;
    let layer_ids: BTreeMap<String, u16> =
        layers.iter().map(|layer| (layer.name.clone(), layer.id)).collect();
    let mut nets = NetTable::parse(&root, &mut warnings)?;
    let edge_layer = layer_ids.get("Edge.Cuts").copied();

    let mut design = PcbDesign {
        id: source.uuid.unwrap_or_else(|| Uuid::new_v5(&Uuid::NAMESPACE_OID, input.as_bytes())),
        outline: core::PcbOutline::default(),
        layers,
        stackup: core::Stackup { layers: stackup },
        nets: Vec::new(),
        ..PcbDesign::default()
    };

    let mut footprint_index = 0usize;
    for item in items.iter().skip(1) {
        match item.head() {
            Some("segment") => {
                design.tracks.push(parse_segment(item, &layer_ids, &mut nets, &mut warnings)?);
            }
            Some("arc") => {
                design.arcs.push(parse_board_arc(item, &layer_ids, &mut nets, &mut warnings)?);
            }
            Some("via") => {
                design.vias.push(parse_via(item, &layer_ids, &mut nets, &mut warnings)?);
            }
            Some("zone") => {
                design.zones.push(parse_zone(item, &layer_ids, &mut nets, &mut warnings)?);
            }
            Some("footprint") | Some("module") => {
                design.footprints.push(parse_footprint_node(
                    item,
                    &layer_ids,
                    &mut nets,
                    footprint_index,
                    &mut warnings,
                )?);
                footprint_index += 1;
            }
            Some("net" | "layers" | "version" | "generator" | "uuid") => {}
            Some("gr_line" | "gr_rect" | "gr_poly" | "gr_arc") if is_edge_cuts(item) => {}
            Some("gr_line" | "gr_rect" | "gr_circle" | "gr_arc" | "gr_poly" | "gr_text") => {
                design.graphics.push(parse_graphic(item, &layer_ids, &mut warnings)?);
            }
            Some(head) => {
                if let Some(node) = preserved_node(item) {
                    warnings.preserved(head);
                    source.preserved.push(node);
                }
            }
            None => {}
        }
    }

    design.outline = parse_outline(&root, &design.footprints, edge_layer, &mut warnings)?;
    design.nets = nets.into_nets();
    design.ensure_footprint_ids();
    design.source = Some(source);
    if design.outline.points.len() >= 3 && !design.outline.is_closed() {
        warnings.note("Edge.Cuts geometry did not form a closed outline");
    }

    Ok(PcbImport { design, warnings: warnings.finish() })
}

/// Read and parse a `.kicad_pcb` file.
pub fn load_pcb(path: impl AsRef<std::path::Path>) -> Result<PcbImport, ParseError> {
    let path = path.as_ref();
    let document = std::fs::read_to_string(path)?;
    parse_pcb(&document)
}

/// Serialize a board as a KiCad `.kicad_pcb` document.
///
/// The output contains the supported subset only. It is intended to open in
/// KiCad and to preserve KaiCad's board geometry and net assignment, not to
/// reproduce unavailable zones, graphics, models or DRC setup.
pub fn write_pcb(design: &PcbDesign) -> Result<String, ParseError> {
    let exporter = Exporter::new(design)?;
    Ok(exporter.render(design))
}

/// Write a board to `path`, creating parent directories as needed.
pub fn save_pcb(design: &PcbDesign, path: impl AsRef<std::path::Path>) -> Result<(), ParseError> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, write_pcb(design)?)?;
    Ok(())
}

/// Parse a standalone KiCad `.kicad_mod` footprint.
pub fn parse_footprint(input: &str) -> Result<FootprintImport, ParseError> {
    let root = parse_document(input)?;
    match root.head() {
        Some("footprint" | "module") => {}
        Some(other) => {
            return Err(ParseError::Unsupported(format!(
                "expected a footprint document, found '{other}'"
            )));
        }
        None => return Err(ParseError::Syntax("empty top-level list".to_string())),
    }
    let mut warnings = Warnings::default();
    let mut nets = NetTable::default();
    let footprint = parse_footprint_node(&root, &BTreeMap::new(), &mut nets, 0, &mut warnings)?;
    Ok(FootprintImport { footprint, warnings: warnings.finish() })
}

/// Read and parse a standalone `.kicad_mod` file.
pub fn load_footprint(path: impl AsRef<std::path::Path>) -> Result<FootprintImport, ParseError> {
    let path = path.as_ref();
    let document = std::fs::read_to_string(path)?;
    parse_footprint(&document)
}

/// Serialize a footprint as a KiCad `.kicad_mod` document.
///
/// Placement (`at`) is omitted because a footprint library entry is not placed
/// on a board. Nets are omitted for the same reason.
pub fn write_footprint(footprint: &Footprint) -> Result<String, ParseError> {
    if !footprint.position.x.is_finite() || !footprint.position.y.is_finite() {
        return Err(ParseError::Unsupported("footprint position must be finite".to_string()));
    }
    let layer = if footprint.layer.is_empty() { "F.Cu" } else { &footprint.layer };
    let (mask, paste, silk) = if layer.starts_with('B') {
        ("B.Mask", "B.Paste", "B.SilkS")
    } else {
        ("F.Mask", "F.Paste", "F.SilkS")
    };
    let mut output = String::new();
    let _ = writeln!(
        output,
        "(footprint {} (version 20240108) (generator \"kaicad\")",
        quote(&footprint.name)
    );
    let _ = writeln!(output, "  (layer {})", quote(layer));
    if !footprint.path.is_empty() {
        let _ = writeln!(output, "  (path {})", quote(&footprint.path));
    }
    for node in &footprint.preserved {
        if !matches!(
            node.head.as_str(),
            "layer" | "at" | "pad" | "version" | "generator" | "uuid" | "path"
        ) {
            if let Some(rewritten) = footprint_field_rewritten_node(
                node,
                &footprint.reference_designator,
                &footprint.value,
            ) {
                write_node(&mut output, &rewritten, 2);
            } else {
                write_node(&mut output, &node.source, 2);
            }
        }
    }
    for graphic in &footprint.graphics {
        let layer = canonical_layer_name(graphic.layer).ok_or_else(|| {
            ParseError::Unsupported(format!(
                "footprint graphic references unsupported layer {}",
                graphic.layer
            ))
        })?;
        write_footprint_graphic(&mut output, graphic, &layer, 2);
    }
    if !preserved_has_field(&footprint.preserved, "Reference", "reference") {
        let _ = writeln!(
            output,
            "  (property \"Reference\" {} (at 0 0 0) (layer {}))",
            quote(&footprint.reference_designator),
            quote(silk)
        );
    }
    if !footprint.value.is_empty() && !preserved_has_field(&footprint.preserved, "Value", "value") {
        let _ = writeln!(
            output,
            "  (property \"Value\" {} (at 0 0 0) (layer {}))",
            quote(&footprint.value),
            quote(silk)
        );
    }
    let uuid = if footprint.id.is_nil() {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("kicad-export-footprint|{}|{}", footprint.name, footprint.reference_designator)
                .as_bytes(),
        )
    } else {
        footprint.id
    };
    let _ = writeln!(output, "  (uuid {})", quote(&uuid.to_string()));
    for (pad_index, pad) in footprint.pad_positions.iter().enumerate() {
        let pad_number =
            if pad.number.is_empty() { (pad_index + 1).to_string() } else { pad.number.clone() };
        let kind = if pad.kind.is_empty() {
            match pad.pad_type {
                PadType::ThroughHole => "thru_hole",
                PadType::SurfaceMount | PadType::Tented => "smd",
            }
        } else {
            &pad.kind
        };
        let shape = match pad.shape.as_str() {
            "rect" | "roundrect" | "oval" | "circle" | "trapezoid" | "custom" => pad.shape.as_str(),
            _ => "rect",
        };
        let layers = if has_head(&pad.preserved, "layers") {
            String::new()
        } else {
            match pad.pad_type {
                PadType::ThroughHole => " (layers \"*.Cu\" \"*.Mask\")".to_string(),
                PadType::SurfaceMount => {
                    format!(" (layers {} {} {})", quote(layer), quote(paste), quote(mask))
                }
                PadType::Tented => format!(" (layers {})", quote(layer)),
            }
        };
        let drill = if has_head(&pad.preserved, "drill") {
            String::new()
        } else if pad.pad_type == PadType::ThroughHole {
            format!(" (drill {})", number(pad.width.min(pad.height) / 2.0))
        } else {
            String::new()
        };
        let _ = write!(
            output,
            "  (pad {} {kind} {shape} (at {} {} {}) (size {} {}){drill}{layers}",
            quote(&pad_number),
            number(pad.x),
            number(pad.y),
            number(pad.rotation),
            number(pad.width),
            number(pad.height)
        );
        if shape == "roundrect" {
            let _ = write!(
                output,
                " (roundrect_rratio {})",
                number(pad.roundrect_ratio.unwrap_or(0.25))
            );
        }
        if shape == "trapezoid" {
            if let Some(delta) = pad.trapezoid_delta {
                let _ = write!(output, " (rect_delta {} {})", number(delta.x), number(delta.y));
            }
        }
        for node in &pad.preserved {
            write_node_inline(&mut output, &node.source);
        }
        output.push_str(")\n");
    }
    output.push_str(")\n");
    Ok(output)
}

/// Write a standalone footprint to `path`, creating parent directories.
pub fn save_footprint(
    footprint: &Footprint,
    path: impl AsRef<std::path::Path>,
) -> Result<(), ParseError> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, write_footprint(footprint)?)?;
    Ok(())
}

#[derive(Default)]
struct Warnings {
    preserved: BTreeMap<String, usize>,
    notes: BTreeSet<String>,
}

impl Warnings {
    fn preserved(&mut self, construct: &str) {
        *self.preserved.entry(construct.to_string()).or_default() += 1;
    }

    fn note(&mut self, message: impl Into<String>) {
        self.notes.insert(message.into());
    }

    fn finish(self) -> Vec<String> {
        let mut messages: Vec<String> = self
            .preserved
            .into_iter()
            .map(|(construct, count)| {
                format!("preserved {count} unsupported '{construct}' construct(s) for export")
            })
            .collect();
        messages.extend(self.notes);
        messages
    }
}

fn parse_source(root: &SExpr) -> SourceDocument {
    SourceDocument {
        format: "kicad_pcb".to_string(),
        version: child_atom(root, "version"),
        generator: child_atom(root, "generator"),
        uuid: parse_uuid(root),
        preserved: Vec::new(),
    }
}

fn child_atom(node: &SExpr, child: &str) -> Option<String> {
    node.child(child)?.get(1)?.atom().map(str::to_string)
}

fn preserved_node(node: &SExpr) -> Option<PreservedNode> {
    Some(PreservedNode { head: node.head()?.to_string(), source: node.to_source() })
}

/// Replace the semantic reference or value inside a preserved `property` or
/// `fp_text` node while keeping its other source fields and formatting.
fn footprint_field_rewritten_node(
    node: &PreservedNode,
    reference: &str,
    value: &str,
) -> Option<String> {
    let (target, replacement) = match node.head.as_str() {
        "property" => match node_field_name(node)?.as_str() {
            "Reference" => ("Reference", reference),
            "Value" => ("Value", value),
            _ => return None,
        },
        "fp_text" => match node_field_name(node)?.as_str() {
            "reference" => ("reference", reference),
            "value" => ("value", value),
            _ => return None,
        },
        _ => return None,
    };
    let mut expression = parse_document(&node.source).ok()?;
    let SExpr::List(items) = &mut expression else {
        return None;
    };
    if items.first()?.atom()? != node.head || items.get(1)?.atom()? != target {
        return None;
    }
    *items.get_mut(2)? = SExpr::Quoted(replacement.to_string());
    Some(expression.to_source())
}

fn node_field_name(node: &PreservedNode) -> Option<String> {
    let expression = parse_document(&node.source).ok()?;
    expression.items()?.get(1)?.atom().map(str::to_string)
}

fn preserved_has_field(nodes: &[PreservedNode], property: &str, fp_text: &str) -> bool {
    nodes.iter().any(|node| {
        let target = match node.head.as_str() {
            "property" => property,
            "fp_text" => fp_text,
            _ => return false,
        };
        node_field_name(node).as_deref() == Some(target)
    })
}

/// Named `(property "Name" "Value" ...)` fields stored on a board
/// footprint, in source order.
///
/// `Reference` and `Value` are modelled on [`Footprint`] and are skipped.
/// These fields remain preserved for export; this helper reads their names
/// and values for tools that compare or annotate footprint fields.
pub fn footprint_property_fields(footprint: &Footprint) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    for node in &footprint.preserved {
        if node.head != "property" {
            continue;
        }
        let Ok(expression) = parse_document(&node.source) else {
            continue;
        };
        let Some(items) = expression.items() else {
            continue;
        };
        let Some(name) = items.get(1).and_then(SExpr::atom) else {
            continue;
        };
        if matches!(name, "Reference" | "Value") {
            continue;
        }
        let Some(value) = items.get(2).and_then(SExpr::atom) else {
            continue;
        };
        fields.push((name.to_string(), value.to_string()));
    }
    fields
}

fn parse_layers(
    root: &SExpr,
    warnings: &mut Warnings,
) -> Result<(Vec<core::PcbLayer>, Vec<u16>), ParseError> {
    let table = root
        .child("layers")
        .ok_or_else(|| ParseError::Unsupported("board has no layers table".to_string()))?;
    let mut layers = Vec::new();
    let mut used_names = BTreeSet::new();
    let mut used_ids = BTreeSet::new();

    for (index, entry) in table.iter().skip(1).enumerate() {
        let items = entry
            .items()
            .ok_or_else(|| ParseError::Syntax("layer entry must be a list".to_string()))?;
        let Some(name) = items.get(1).and_then(SExpr::atom) else {
            warnings.note("skipped a layer table entry without a name");
            continue;
        };
        let parsed_id = items.first().and_then(SExpr::atom).and_then(|id| id.parse::<u16>().ok());
        let id = canonical_layer_id(name)
            .or(parsed_id)
            .unwrap_or_else(|| 1000u16.saturating_add(index as u16));
        if !used_names.insert(name.to_string()) || !used_ids.insert(id) {
            warnings.note(format!("skipped duplicate layer entry '{name}'"));
            continue;
        }
        layers.push(core::PcbLayer::new(id, name, layer_kind(name)));
    }

    if layers.is_empty() {
        return Err(ParseError::Unsupported("board has no usable layers".to_string()));
    }

    let stackup = layers.iter().filter(|layer| layer.is_copper()).map(|layer| layer.id).collect();
    Ok((layers, stackup))
}

fn parse_outline(
    root: &SExpr,
    footprints: &[Footprint],
    edge_layer: Option<u16>,
    warnings: &mut Warnings,
) -> Result<core::PcbOutline, ParseError> {
    let Some(edge_layer) = edge_layer else {
        return Ok(core::PcbOutline::default());
    };
    let items = root.items().unwrap_or_default();
    let mut segments = Vec::new();

    for item in items {
        if !is_edge_cuts(item) {
            continue;
        }
        match item.head() {
            Some("gr_line") => {
                segments.push((parse_point(item, "start")?, parse_point(item, "end")?));
            }
            Some("gr_rect") => {
                let start = parse_point(item, "start")?;
                let end = parse_point(item, "end")?;
                segments.push((start, Point::new(end.x, start.y)));
                segments.push((Point::new(end.x, start.y), end));
                segments.push((end, Point::new(start.x, end.y)));
                segments.push((Point::new(start.x, end.y), start));
            }
            Some("gr_poly") => {
                let points = parse_polygon(item)?;
                for pair in points.windows(2) {
                    segments.push((pair[0], pair[1]));
                }
                if let (Some(first), Some(last)) = (points.first(), points.last()) {
                    segments.push((*last, *first));
                }
            }
            Some("arc" | "gr_arc") => {
                let start = parse_point(item, "start")?;
                let mid = parse_point(item, "mid")?;
                let end = parse_point(item, "end")?;
                let sampled = sample_outline_arc(start, mid, end);
                for pair in sampled.windows(2) {
                    segments.push((pair[0], pair[1]));
                }
            }
            _ => {}
        }
    }
    // KiCad builds one edge graph from board Edge.Cuts and the Edge.Cuts
    // shapes inside footprints. Open footprint edges can bridge gaps in the
    // board outline; closed loops act as cutouts.
    for footprint in footprints {
        segments.extend(footprint_edge_segments(footprint, edge_layer));
    }

    if segments.is_empty() {
        return Ok(core::PcbOutline::default());
    }

    let mut used = vec![false; segments.len()];
    let mut chains: Vec<(Vec<Point>, bool)> = Vec::new();
    for start in 0..segments.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut points = vec![segments[start].0, segments[start].1];
        let mut closed = false;
        loop {
            if points.len() >= 3
                && same_point(points[0], *points.last().unwrap_or(&Point::default()))
            {
                points.pop();
                closed = true;
                break;
            }
            let current = *points.last().unwrap_or(&Point::default());
            let next = segments.iter().enumerate().find_map(|(index, (start, end))| {
                if used[index] {
                    return None;
                }
                if same_point(*start, current) {
                    Some((index, *end))
                } else if same_point(*end, current) {
                    Some((index, *start))
                } else {
                    None
                }
            });
            match next {
                Some((index, point)) => {
                    used[index] = true;
                    points.push(point);
                }
                None => break,
            }
        }
        if points.len() >= 2 {
            chains.push((points, closed));
        }
    }

    if chains.is_empty() {
        return Ok(core::PcbOutline::default());
    }
    let area = |points: &[Point]| {
        let doubled: f64 = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(start, end)| start.x * end.y - end.x * start.y)
            .sum();
        doubled.abs() / 2.0
    };
    let mut best = 0usize;
    for index in 1..chains.len() {
        if area(&chains[index].0) > area(&chains[best].0) {
            best = index;
        }
    }
    let (points, closed) = chains[best].clone();
    if chains.len() > 1 {
        warnings.note("skipped additional Edge.Cuts loops; imported the largest chain");
    }
    if !closed {
        warnings.note("Edge.Cuts outline is not closed; imported its open chain");
    }

    Ok(core::PcbOutline::new(points))
}

/// Sample a board-edge arc finely enough that DRC clearance distances are
/// accurate within KiCad's 0.5 µm tolerance. KiCad stores true arc shapes;
/// KaiCad stores a polygon, so the chord error must stay well below 0.25 µm.
fn sample_outline_arc(start: Point, mid: Point, end: Point) -> Vec<Point> {
    const TOLERANCE: f64 = 0.0002;
    const MAX_SEGMENTS: usize = 512;
    let area =
        ((mid.x - start.x) * (end.y - start.y) - (mid.y - start.y) * (end.x - start.x)).abs();
    let chord_mid = start.distance_to(&mid);
    let chord_end = mid.distance_to(&end);
    let chord_start = start.distance_to(&end);
    let mut segments = 16;
    if area > 1e-12 && chord_mid.is_finite() && chord_end.is_finite() && chord_start.is_finite() {
        let radius = chord_mid * chord_end * chord_start / (2.0 * area);
        let denominator = 2.0
            * (start.x * (mid.y - end.y) + mid.x * (end.y - start.y) + end.x * (start.y - mid.y));
        if denominator.abs() > 1e-12 && radius.is_finite() && radius > 0.0 {
            let square = |point: Point| point.x * point.x + point.y * point.y;
            let center = Point::new(
                (square(start) * (mid.y - end.y)
                    + square(mid) * (end.y - start.y)
                    + square(end) * (start.y - mid.y))
                    / denominator,
                (square(start) * (end.x - mid.x)
                    + square(mid) * (start.x - end.x)
                    + square(end) * (mid.x - start.x))
                    / denominator,
            );
            let angle = |point: Point| (point.y - center.y).atan2(point.x - center.x);
            let full = std::f64::consts::TAU;
            let normalize = |value: f64| ((value % full) + full) % full;
            let start_angle = angle(start);
            let counter_clockwise = normalize(angle(end) - start_angle);
            let sweep = if normalize(angle(mid) - start_angle) <= counter_clockwise {
                counter_clockwise
            } else {
                full - counter_clockwise
            };
            let needed = sweep * (radius / (8.0 * TOLERANCE)).sqrt();
            if needed.is_finite() && needed > 0.0 {
                segments = segments.max((needed.ceil() as usize).min(MAX_SEGMENTS));
            }
        }
    }
    sample_arc(start, mid, end, segments)
}

fn is_edge_cuts(node: &SExpr) -> bool {
    node.child("layer")
        .and_then(|layer| layer.get(1))
        .and_then(SExpr::atom)
        .is_some_and(|layer| layer == "Edge.Cuts")
}

/// Edge.Cuts shapes of one footprint, transformed to board coordinates.
///
/// This uses the same placement transform as pads and rendering. KiCad mixes
/// footprint edges with board edges before it chains the board outline, so
/// callers use this for both outline import and duplicate-free export.
fn footprint_edge_segments(footprint: &Footprint, edge_layer: u16) -> Vec<(Point, Point)> {
    let mut segments = Vec::new();
    let place = |point: Point| {
        let (offset_x, offset_y) = pcb::rotate_board_xy(point.x, point.y, footprint.rotation);
        Point::new(footprint.position.x + offset_x, footprint.position.y + offset_y)
    };
    for graphic in footprint.graphics.iter().filter(|graphic| graphic.layer == edge_layer) {
        match &graphic.kind {
            BoardGraphicKind::Line { start, end } => {
                segments.push((place(*start), place(*end)));
            }
            BoardGraphicKind::Rectangle { start, end } => {
                let corners =
                    [*start, Point::new(end.x, start.y), *end, Point::new(start.x, end.y)];
                for index in 0..corners.len() {
                    segments.push((place(corners[index]), place(corners[(index + 1) % 4])));
                }
            }
            BoardGraphicKind::Circle { center, end } => {
                let radius = center.distance_to(end);
                if radius.is_finite() && radius > 0.0 {
                    let count = 32usize;
                    let points: Vec<Point> = (0..count)
                        .map(|index| {
                            let angle = std::f64::consts::TAU * index as f64 / count as f64;
                            place(Point::new(
                                center.x + radius * angle.cos(),
                                center.y + radius * angle.sin(),
                            ))
                        })
                        .collect();
                    for index in 0..count {
                        segments.push((points[index], points[(index + 1) % count]));
                    }
                }
            }
            BoardGraphicKind::Arc { start, mid, end } => {
                let sampled: Vec<Point> =
                    sample_outline_arc(*start, *mid, *end).into_iter().map(place).collect();
                for pair in sampled.windows(2) {
                    segments.push((pair[0], pair[1]));
                }
            }
            BoardGraphicKind::Polygon { points } => {
                let placed: Vec<Point> = points.iter().copied().map(place).collect();
                for pair in placed.windows(2) {
                    segments.push((pair[0], pair[1]));
                }
                if let (Some(first), Some(last)) = (placed.first(), placed.last()) {
                    segments.push((*last, *first));
                }
            }
            BoardGraphicKind::Text { .. } => {}
        }
    }
    segments
}

fn parse_polygon(node: &SExpr) -> Result<Vec<Point>, ParseError> {
    let points = node
        .child("pts")
        .ok_or_else(|| ParseError::Syntax("gr_poly is missing its points".to_string()))?;
    parse_points_node(points)
}

fn parse_points_node(points: &[SExpr]) -> Result<Vec<Point>, ParseError> {
    let mut result = Vec::new();
    for point in points.iter().skip(1) {
        if point.head() != Some("xy") {
            continue;
        }
        let items = point.items().unwrap_or_default();
        result
            .push(Point::new(number_at(items, 1, "polygon x")?, number_at(items, 2, "polygon y")?));
    }
    Ok(result)
}

/// First KiCad file version that identifies nets by name instead of code.
const NAME_ONLY_NET_VERSION: u32 = 20260206;

fn uses_name_only_nets(version: Option<&str>) -> bool {
    version
        .and_then(|version| version.parse::<u32>().ok())
        .is_some_and(|version| version >= NAME_ONLY_NET_VERSION)
}

#[derive(Default)]
struct NetTable {
    by_code: BTreeMap<u32, Uuid>,
    by_id: BTreeMap<Uuid, String>,
    name_only: bool,
}

impl NetTable {
    fn parse(root: &SExpr, warnings: &mut Warnings) -> Result<Self, ParseError> {
        let name_only = uses_name_only_nets(child_atom(root, "version").as_deref());
        let mut table = Self { name_only, ..Self::default() };
        for item in root.items().unwrap_or_default() {
            if item.head() != Some("net") {
                continue;
            }
            let items = item.items().unwrap_or_default();
            let code = items
                .get(1)
                .and_then(SExpr::atom)
                .ok_or_else(|| ParseError::Syntax("net is missing its code".to_string()))?
                .parse::<u32>()
                .map_err(|_| ParseError::Syntax("net code must be an integer".to_string()))?;
            let name = items.get(2).and_then(SExpr::atom).unwrap_or_default();
            if code == 0 || name.is_empty() {
                continue;
            }
            let id = net_id(name);
            if let Some(existing) = table.by_code.insert(code, id) {
                if existing != id {
                    warnings.note(format!(
                        "net code {code} was declared more than once; kept the last name"
                    ));
                }
            }
            table.by_id.entry(id).or_insert_with(|| name.to_string());
        }
        Ok(table)
    }

    fn resolve(
        &mut self,
        node: &SExpr,
        warnings: &mut Warnings,
    ) -> Result<Option<Uuid>, ParseError> {
        let Some(net) = node.child("net") else {
            return Ok(None);
        };
        let reference = net.get(1).and_then(SExpr::atom).ok_or_else(|| {
            ParseError::Syntax("net reference is missing its code or name".to_string())
        })?;

        if !self.name_only {
            if let Ok(code) = reference.parse::<u32>() {
                if code == 0 {
                    return Ok(None);
                }
                if let Some(id) = self.by_code.get(&code) {
                    return Ok(Some(*id));
                }
                let name = net.get(2).and_then(SExpr::atom).unwrap_or_default();
                if name.is_empty() {
                    warnings.note(format!("skipped undefined net code {code}"));
                    return Ok(None);
                }
                let id = net_id(name);
                self.by_code.insert(code, id);
                self.by_id.entry(id).or_insert_with(|| name.to_string());
                warnings.note(format!("recovered undeclared net {code} '{name}' from a reference"));
                return Ok(Some(id));
            }
        }

        if reference.is_empty() {
            return Ok(None);
        }
        let id = net_id(reference);
        self.by_id.entry(id).or_insert_with(|| reference.to_string());
        Ok(Some(id))
    }

    fn into_nets(self) -> Vec<PcbNet> {
        self.by_id.into_iter().map(|(id, name)| PcbNet { id, name }).collect()
    }
}

fn parse_segment(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    nets: &mut NetTable,
    warnings: &mut Warnings,
) -> Result<Track, ParseError> {
    let layer = resolve_layer(node, layers)?;
    let start = parse_point(node, "start")?;
    let end = parse_point(node, "end")?;
    let width = number_in_child(node, "width")?;
    if !width.is_finite() || width <= 0.0 {
        return Err(ParseError::Unsupported(
            "segment width must be finite and positive".to_string(),
        ));
    }
    let net_id = nets.resolve(node, warnings)?.unwrap_or_default();
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!(
                "kicad-segment|{}|{}|{}|{}|{}|{}",
                start.x, start.y, end.x, end.y, width, net_id
            )
            .as_bytes(),
        )
    });
    Ok(Track { id, net_id, layer, width, path: vec![start, end] })
}

fn parse_via(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    nets: &mut NetTable,
    warnings: &mut Warnings,
) -> Result<Via, ParseError> {
    let position = parse_point(node, "at")?;
    let diameter = number_in_child(node, "size")?;
    let drill = number_in_child(node, "drill")?;
    if !diameter.is_finite() || diameter <= 0.0 || !drill.is_finite() || drill <= 0.0 {
        return Err(ParseError::Unsupported(
            "via size and drill must be finite and positive".to_string(),
        ));
    }
    let layer_names = node
        .child("layers")
        .ok_or_else(|| ParseError::Syntax("via is missing its layer span".to_string()))?;
    let start_name = layer_names
        .get(1)
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax("via is missing its start layer".to_string()))?;
    let end_name = layer_names
        .get(2)
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax("via is missing its end layer".to_string()))?;
    let layer_start = *layers.get(start_name).ok_or_else(|| {
        ParseError::Unsupported(format!("via references undeclared layer '{start_name}'"))
    })?;
    let layer_end = *layers.get(end_name).ok_or_else(|| {
        ParseError::Unsupported(format!("via references undeclared layer '{end_name}'"))
    })?;
    let net_id = nets.resolve(node, warnings)?;
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!(
                "kicad-via|{}|{}|{}|{}|{}|{}|{}",
                position.x,
                position.y,
                diameter,
                drill,
                layer_start,
                layer_end,
                net_id.map(|id| id.to_string()).unwrap_or_default()
            )
            .as_bytes(),
        )
    });
    Ok(Via { id, net_id, position, layer_start, layer_end, diameter, drill })
}

fn parse_board_arc(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    nets: &mut NetTable,
    warnings: &mut Warnings,
) -> Result<BoardArc, ParseError> {
    let layer = resolve_layer(node, layers)?;
    let start = parse_point(node, "start")?;
    let mid = parse_point(node, "mid")?;
    let end = parse_point(node, "end")?;
    let width = child_number(node, "width")
        .or_else(|| node.child("stroke").and_then(|stroke| nested_number(stroke, "width")))
        .unwrap_or(0.25);
    let net_id = nets.resolve(node, warnings)?.unwrap_or_default();
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!(
                "kicad-board-arc|{}|{}|{}|{}|{}|{}|{}|{}",
                start.x, start.y, mid.x, mid.y, end.x, end.y, layer, width
            )
            .as_bytes(),
        )
    });
    let preserved = preserved_children(
        node,
        &["start", "mid", "end", "width", "stroke", "layer", "net", "uuid"],
    );
    Ok(BoardArc { id, net_id, layer, width, start, mid, end, preserved })
}

fn parse_zone(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    nets: &mut NetTable,
    warnings: &mut Warnings,
) -> Result<BoardZone, ParseError> {
    let net_id = nets.resolve(node, warnings)?;
    let zone_layers = parse_zone_layers(node, layers, warnings)?;
    let mut polygons = Vec::new();
    for polygon in
        node.items().unwrap_or_default().iter().filter(|item| item.head() == Some("polygon"))
    {
        let points = parse_polygon(polygon)?;
        if points.len() >= 3 {
            polygons.push(points);
        } else {
            warnings.note("skipped a zone polygon with fewer than three points");
        }
    }

    let mut fills = Vec::new();
    for fill in
        node.items().unwrap_or_default().iter().filter(|item| item.head() == Some("filled_polygon"))
    {
        let fill_layer = fill
            .child("layer")
            .and_then(|layer| layer.get(1))
            .and_then(SExpr::atom)
            .and_then(|name| layers.get(name).copied());
        let points = parse_polygon(fill)?;
        if points.len() >= 3 {
            fills.push(ZoneFill {
                layer: fill_layer,
                points,
                island: fill.child("island").is_some(),
            });
        }
    }

    let keepout = node.child("keepout").map(parse_zone_keepout);
    let name = child_atom(node, "name").unwrap_or_default();
    let priority = child_atom(node, "priority")
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or_default();
    let mut thermal_gap = None;
    let mut thermal_bridge_width = None;
    let mut island_removal = IslandRemoval::Never;
    let mut fill_preserved = Vec::new();
    if let Some(fill_node) = node.child("fill") {
        thermal_gap = nested_number(fill_node, "thermal_gap").filter(|value| *value > 0.0);
        thermal_bridge_width =
            nested_number(fill_node, "thermal_bridge_width").filter(|value| *value > 0.0);
        if let Some(mode) = nested_number(fill_node, "island_removal_mode") {
            match mode as i64 {
                0 => island_removal = IslandRemoval::Always,
                1 => island_removal = IslandRemoval::Never,
                2 => {
                    let area_min = nested_number(fill_node, "island_area_min")
                        .filter(|value| *value > 0.0)
                        .unwrap_or(5.0);
                    island_removal = IslandRemoval::BelowArea { area_min };
                }
                _ => warnings.note(format!("unknown zone island removal mode {mode}")),
            }
        }
        let mut excluded = vec!["thermal_gap", "thermal_bridge_width", "island_removal_mode"];
        if matches!(island_removal, IslandRemoval::BelowArea { .. }) {
            excluded.push("island_area_min");
        }
        fill_preserved = fill_node
            .iter()
            .filter(|child| child.head().is_none_or(|head| !excluded.contains(&head)))
            .filter_map(preserved_node)
            .collect();
    }
    let id = parse_uuid(node).unwrap_or_else(|| {
        let mut seed = String::from("kicad-zone");
        for layer in &zone_layers {
            let _ = write!(seed, "|{layer}");
        }
        for polygon in &polygons {
            for point in polygon {
                let _ = write!(seed, "|{}|{}", point.x, point.y);
            }
        }
        Uuid::new_v5(&Uuid::NAMESPACE_OID, seed.as_bytes())
    });
    let preserved = preserved_children(
        node,
        &[
            "net",
            "net_name",
            "layer",
            "layers",
            "uuid",
            "polygon",
            "filled_polygon",
            "keepout",
            "name",
            "priority",
            "fill",
        ],
    );
    Ok(BoardZone {
        id,
        net_id,
        layers: zone_layers,
        polygons,
        fills,
        keepout,
        name,
        priority,
        thermal_gap,
        thermal_bridge_width,
        island_removal,
        preserved,
        fill_preserved,
    })
}

fn parse_zone_layers(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    warnings: &mut Warnings,
) -> Result<Vec<u16>, ParseError> {
    let mut ids = Vec::new();
    let mut names = Vec::new();
    if let Some(layer) = node.child("layer") {
        if let Some(name) = layer.get(1).and_then(SExpr::atom) {
            names.push(name);
        }
    }
    if let Some(layer_list) = node.child("layers") {
        for value in layer_list.iter().skip(1) {
            if let Some(name) = value.atom() {
                names.push(name);
            }
        }
    }
    for name in names {
        if let Some(id) = layers.get(name) {
            if !ids.contains(id) {
                ids.push(*id);
            }
        } else {
            warnings.note(format!("zone references undeclared layer '{name}'"));
        }
    }
    if ids.is_empty() {
        return Err(ParseError::Syntax("zone is missing a layer".to_string()));
    }
    Ok(ids)
}

fn parse_zone_keepout(items: &[SExpr]) -> ZoneKeepout {
    let mut keepout = ZoneKeepout::default();
    for item in items.iter().skip(1) {
        let disallowed = item
            .items()
            .unwrap_or_default()
            .get(1)
            .and_then(SExpr::atom)
            .is_some_and(|value| value == "not_allowed");
        match item.head() {
            Some("tracks") => keepout.tracks = disallowed,
            Some("vias") => keepout.vias = disallowed,
            Some("pads") => keepout.pads = disallowed,
            Some("copperpour") => keepout.copper_pour = disallowed,
            Some("footprints") => keepout.footprints = disallowed,
            _ => {}
        }
    }
    keepout
}

fn parse_graphic(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    _warnings: &mut Warnings,
) -> Result<BoardGraphic, ParseError> {
    let head = node.head().unwrap_or_default();
    let is_text = head == "gr_text";
    let layer = resolve_layer(node, layers)?;
    let width = child_number(node, "width")
        .or_else(|| node.child("stroke").and_then(|stroke| nested_number(stroke, "width")))
        .or_else(|| if is_text { font_effects_thickness(node) } else { None })
        .unwrap_or_default();
    let fill = fill_mode(node).unwrap_or_default();
    let text_size = if is_text {
        font_effects_size(node).filter(|value| *value > 0.0).unwrap_or(1.27)
    } else {
        1.27
    };
    let text_polygons = if is_text { render_cache_polygons(node) } else { Vec::new() };
    let kind = match head {
        "gr_line" | "fp_line" => BoardGraphicKind::Line {
            start: parse_point(node, "start")?,
            end: parse_point(node, "end")?,
        },
        "gr_rect" | "fp_rect" => BoardGraphicKind::Rectangle {
            start: parse_point(node, "start")?,
            end: parse_point(node, "end")?,
        },
        "gr_circle" | "fp_circle" => BoardGraphicKind::Circle {
            center: parse_point(node, "center")?,
            end: parse_point(node, "end")?,
        },
        "gr_arc" | "fp_arc" => BoardGraphicKind::Arc {
            start: parse_point(node, "start")?,
            mid: parse_point(node, "mid")?,
            end: parse_point(node, "end")?,
        },
        "gr_poly" | "fp_poly" => BoardGraphicKind::Polygon { points: parse_polygon(node)? },
        "gr_text" => {
            let text = node
                .items()
                .and_then(|items| items.get(1))
                .and_then(SExpr::atom)
                .unwrap_or_default()
                .to_string();
            let (position, rotation) = parse_at(node)?;
            BoardGraphicKind::Text { text, position, rotation }
        }
        other => {
            return Err(ParseError::Unsupported(format!("unsupported board graphic '{other}'")));
        }
    };
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("kicad-board-graphic|{head}|{layer}|{}|{}", width, fill).as_bytes(),
        )
    });
    let preserved = preserved_children(
        node,
        &["start", "end", "mid", "center", "pts", "at", "layer", "uuid", "stroke", "width", "fill"],
    );
    Ok(BoardGraphic { id, kind, layer, width, fill, text_size, text_polygons, preserved })
}

/// Glyph outline polygons from a KiCad `render_cache` node, in the node's
/// coordinate space.
fn render_cache_polygons(node: &SExpr) -> Vec<Vec<Point>> {
    node.child("render_cache")
        .map(|cache| {
            cache
                .iter()
                .filter(|item| item.head() == Some("polygon"))
                .flat_map(|polygon| {
                    polygon
                        .items()
                        .unwrap_or_default()
                        .iter()
                        .filter(|item| item.head() == Some("pts"))
                        .filter_map(|pts| parse_points_node(pts.items()?).ok())
                })
                .filter(|points| points.len() >= 3)
                .collect()
        })
        .unwrap_or_default()
}

fn font_effects_size(node: &SExpr) -> Option<f64> {
    let effects = node.child("effects")?;
    let font = nested_items(effects, "font")?;
    let size = nested_items(font, "size")?;
    size.get(1)?.atom()?.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn font_effects_thickness(node: &SExpr) -> Option<f64> {
    let effects = node.child("effects")?;
    let font = nested_items(effects, "font")?;
    nested_number(font, "thickness")
}

fn child_number(node: &SExpr, child: &str) -> Option<f64> {
    node.child(child)?.get(1)?.atom()?.parse::<f64>().ok()
}

fn fill_mode(node: &SExpr) -> Option<String> {
    let fill = node.child("fill")?;
    if let Some(mode) = fill.get(1).and_then(SExpr::atom) {
        return Some(mode.to_string());
    }
    nested_value(fill, "type").map(str::to_string)
}

fn nested_number(items: &[SExpr], head: &str) -> Option<f64> {
    nested_value(items, head)?.parse::<f64>().ok()
}

fn nested_value<'a>(items: &'a [SExpr], head: &str) -> Option<&'a str> {
    items.iter().find(|item| item.head() == Some(head))?.items()?.get(1)?.atom()
}

fn preserved_children(node: &SExpr, excluded: &[&str]) -> Vec<PreservedNode> {
    node.items()
        .unwrap_or_default()
        .iter()
        .filter(|child| child.head().is_none_or(|head| !excluded.contains(&head)))
        .filter_map(preserved_node)
        .collect()
}

fn parse_footprint_node(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    nets: &mut NetTable,
    index: usize,
    warnings: &mut Warnings,
) -> Result<Footprint, ParseError> {
    let name = node
        .items()
        .and_then(|items| items.get(1))
        .and_then(SExpr::atom)
        .unwrap_or("Footprint")
        .to_string();
    let (position, angle) =
        if node.child("at").is_some() { parse_at(node)? } else { (Point::default(), 0.0) };
    let layer = child_atom(node, "layer").unwrap_or_else(|| "F.Cu".to_string());
    let reference =
        footprint_field(node, "Reference", "reference").unwrap_or_else(|| format!("FP{index}"));
    let value = footprint_field(node, "Value", "value").unwrap_or_default();
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!(
                "kicad-footprint|{}|{}|{}|{}|{}|{}|{}",
                name,
                reference,
                index,
                position.x.to_bits(),
                position.y.to_bits(),
                angle.to_bits(),
                layer
            )
            .as_bytes(),
        )
    });

    let mut preserved = Vec::new();
    let mut graphics = Vec::new();
    let mut reference_text = None;
    let mut value_text = None;
    let mut path = String::new();
    for child in node.items().unwrap_or_default() {
        match child.head() {
            Some("layer" | "at" | "pad" | "uuid") => {}
            Some("path") => {
                path = child
                    .items()
                    .and_then(|items| items.get(1))
                    .and_then(SExpr::atom)
                    .unwrap_or_default()
                    .to_string();
            }
            Some("fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly") => {
                graphics.push(parse_graphic(child, layers, warnings)?);
            }
            Some(head) => {
                if matches!(head, "property" | "fp_text") {
                    let field = child
                        .items()
                        .and_then(|items| items.get(1))
                        .and_then(SExpr::atom)
                        .map(str::to_ascii_lowercase);
                    if matches!(field.as_deref(), Some("reference" | "value")) {
                        if let Some(text) = parse_footprint_text(child, layers, position, angle) {
                            if field.as_deref() == Some("reference") {
                                reference_text = Some(text);
                            } else {
                                value_text = Some(text);
                            }
                        }
                    } else if head == "fp_text"
                        && field.as_deref() == Some("user")
                        && let Some(graphic) = parse_footprint_user_text(
                            child, layers, &reference, &value, position, angle,
                        )
                    {
                        graphics.push(graphic);
                    }
                }
                if let Some(node) = preserved_node(child) {
                    preserved.push(node);
                    // KiCad footprint fields and standard metadata are kept
                    // verbatim for export. They are not conversion warnings.
                    if !is_standard_footprint_metadata(head) {
                        warnings.note(format!(
                            "preserved '{head}' metadata on footprint '{name}' for export"
                        ));
                    }
                }
            }
            None => {}
        }
    }

    let mut pads = Vec::new();
    for pad in node.items().unwrap_or_default().iter().filter(|item| item.head() == Some("pad")) {
        pads.push(parse_pad(pad, layers, nets, &name, warnings)?);
    }

    let outline = footprint_outline(&pads);
    Ok(Footprint {
        id,
        name,
        reference_designator: reference,
        value,
        position,
        rotation: angle,
        layer,
        pad_positions: pads,
        outline,
        graphics,
        reference_text,
        value_text,
        path,
        preserved,
    })
}

fn is_standard_footprint_metadata(head: &str) -> bool {
    matches!(
        head,
        "property"
            | "fp_text"
            | "descr"
            | "tags"
            | "path"
            | "sheetname"
            | "sheetfile"
            | "units"
            | "attr"
            | "duplicate_pad_numbers_are_jumpers"
            | "net_tie_pad_groups"
            | "zone_connect"
            | "thermal_gap"
            | "thermal_bridge_width"
            | "solder_mask_margin"
            | "solder_paste_margin"
            | "solder_paste_margin_ratio"
            | "clearance"
            | "embedded_fonts"
            | "private_layers"
            | "component_classes"
            | "model"
            | "models"
            | "autoplace_cost90"
            | "autoplace_cost180"
            | "board_only"
            | "board_outline"
            | "allow_missing_courtyard"
            | "allow_soldermask_bridges"
    )
}

fn parse_footprint_text(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    origin: Point,
    footprint_rotation: f64,
) -> Option<FootprintText> {
    let (position, rotation) = parse_at(node).ok()?;
    let layer_name = node.child("layer")?.get(1)?.atom()?;
    let layer = layers.get(layer_name).copied().or_else(|| canonical_layer_id(layer_name))?;
    let hidden = footprint_text_hidden(node);
    let size = node
        .child("effects")
        .and_then(|effects| nested_items(effects, "font"))
        .and_then(|font| nested_items(font, "size"))
        .and_then(|size| size.get(1))
        .and_then(SExpr::atom)
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(1.27);
    let thickness = font_effects_thickness(node).filter(|value| *value > 0.0).unwrap_or(0.0);
    let text_polygons =
        footprint_local_polygons(render_cache_polygons(node), origin, footprint_rotation);
    Some(FootprintText { position, rotation, size, thickness, text_polygons, layer, hidden })
}

fn footprint_text_hidden(node: &SExpr) -> bool {
    node.items().unwrap_or_default().iter().any(|item| {
        item.atom() == Some("hide")
            || (item.head() == Some("hide")
                && item.items().and_then(|items| items.get(1)).and_then(SExpr::atom) != Some("no"))
    }) || node.child("effects").is_some_and(holds_hide_atom)
}

/// Parse a visible `fp_text user` item as a footprint-local text graphic.
///
/// The source item stays in `Footprint::preserved` for export. Its
/// `render_cache` polygons use board coordinates, so they are converted to
/// footprint-local coordinates like footprint graphics.
fn parse_footprint_user_text(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    reference: &str,
    value: &str,
    origin: Point,
    footprint_rotation: f64,
) -> Option<BoardGraphic> {
    if footprint_text_hidden(node) {
        return None;
    }
    let (position, rotation) = parse_at(node).ok()?;
    let layer_name = node.child("layer")?.get(1)?.atom()?;
    let layer = layers.get(layer_name).copied().or_else(|| canonical_layer_id(layer_name))?;
    let text = node
        .items()
        .and_then(|items| items.get(2))
        .and_then(SExpr::atom)?
        .replace("${REFERENCE}", reference)
        .replace("${VALUE}", value);
    let width = font_effects_thickness(node).filter(|value| *value > 0.0).unwrap_or(0.0);
    let text_size = font_effects_size(node).filter(|value| *value > 0.0).unwrap_or(1.27);
    let text_polygons =
        footprint_local_polygons(render_cache_polygons(node), origin, footprint_rotation);
    let id = parse_uuid(node).unwrap_or_else(|| {
        Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("kicad-footprint-text|{layer}|{text}|{}", position.x + position.y).as_bytes(),
        )
    });
    let preserved = preserved_children(node, &["at", "layer", "uuid", "effects", "render_cache"]);
    Some(BoardGraphic {
        id,
        kind: BoardGraphicKind::Text { text, position, rotation },
        layer,
        width,
        fill: String::new(),
        text_size,
        text_polygons,
        preserved,
    })
}

fn footprint_local_polygons(
    polygons: Vec<Vec<Point>>,
    origin: Point,
    rotation: f64,
) -> Vec<Vec<Point>> {
    polygons
        .into_iter()
        .map(|polygon| {
            polygon
                .into_iter()
                .map(|point| {
                    let (x, y) =
                        pcb::rotate_board_xy(point.x - origin.x, point.y - origin.y, -rotation);
                    Point::new(x, y)
                })
                .collect()
        })
        .collect()
}

fn nested_items<'a>(items: &'a [SExpr], head: &str) -> Option<&'a [SExpr]> {
    items.iter().find(|item| item.head() == Some(head))?.items()
}

fn holds_hide_atom(items: &[SExpr]) -> bool {
    items
        .iter()
        .any(|item| item.atom() == Some("hide") || item.items().is_some_and(holds_hide_atom))
}

fn parse_pad(
    node: &SExpr,
    layers: &BTreeMap<String, u16>,
    nets: &mut NetTable,
    footprint_name: &str,
    warnings: &mut Warnings,
) -> Result<PadPosition, ParseError> {
    let items = node.items().unwrap_or_default();
    let number = items.get(1).and_then(SExpr::atom).unwrap_or_default();
    let kind = items.get(2).and_then(SExpr::atom).unwrap_or("smd");
    let shape = items.get(3).and_then(SExpr::atom).unwrap_or("rect");
    if matches!(shape, "custom")
        || !matches!(shape, "rect" | "roundrect" | "oval" | "circle" | "trapezoid")
    {
        warnings.note(format!(
            "kept {shape} pad '{number}' on '{footprint_name}' but DRC uses its bounding rectangle"
        ));
    }
    let pad_type = match kind {
        "smd" => PadType::SurfaceMount,
        "thru_hole" | "np_thru_hole" | "connect" => PadType::ThroughHole,
        other => {
            warnings.note(format!(
                "treated unknown pad type '{other}' on '{footprint_name}' as through-hole"
            ));
            PadType::ThroughHole
        }
    };

    let (local, pad_angle) = parse_at(node)?;
    let size = node
        .child("size")
        .ok_or_else(|| ParseError::Syntax(format!("pad '{number}' is missing its size")))?;
    let width = number_at(size, 1, "pad width")?;
    let height = number_at(size, 2, "pad height")?;
    let drill = node.child("drill").and_then(|drill| {
        drill
            .iter()
            .skip(1)
            .filter_map(SExpr::atom)
            .find_map(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0)
    });
    let net_id = nets.resolve(node, warnings)?;
    let roundrect_ratio = node
        .child("roundrect_rratio")
        .and_then(|ratio| ratio.get(1))
        .and_then(SExpr::atom)
        .and_then(|ratio| ratio.parse::<f64>().ok());
    let trapezoid_delta = node.child("rect_delta").map(|delta| {
        Ok::<Point, ParseError>(Point::new(
            number_at(delta, 1, "pad delta x")?,
            number_at(delta, 2, "pad delta y")?,
        ))
    });
    let trapezoid_delta = trapezoid_delta.transpose()?;
    let flag = |name: &str| {
        node.child(name).is_some_and(|child| child.get(1).and_then(SExpr::atom) != Some("no"))
    };
    let remove_unused_layers = flag("remove_unused_layers");
    let keep_end_layers = flag("keep_end_layers");
    let zone_layer_connections = node
        .child("zone_layer_connections")
        .map(|child| {
            child
                .iter()
                .skip(1)
                .filter_map(SExpr::atom)
                .filter_map(|name| layers.get(name).copied().or_else(|| canonical_layer_id(name)))
                .collect()
        })
        .unwrap_or_default();
    let mut preserved = Vec::new();
    for child in node.items().unwrap_or_default() {
        if matches!(child.head(), Some("at" | "size" | "net" | "roundrect_rratio" | "rect_delta")) {
            continue;
        }
        if let Some(node) = preserved_node(child) {
            preserved.push(node);
        }
    }
    Ok(PadPosition {
        number: number.to_string(),
        x: local.x,
        y: local.y,
        pad_type,
        width,
        height,
        rotation: pad_angle,
        net_id,
        shape: shape.to_string(),
        kind: kind.to_string(),
        roundrect_ratio,
        trapezoid_delta,
        drill,
        remove_unused_layers,
        keep_end_layers,
        zone_layer_connections,
        preserved,
    })
}

fn footprint_field(node: &SExpr, property: &str, fp_text: &str) -> Option<String> {
    for item in node.items().unwrap_or_default() {
        match item.head() {
            Some("property") => {
                let items = item.items().unwrap_or_default();
                if items.get(1).and_then(SExpr::atom) == Some(property) {
                    if let Some(value) = items.get(2).and_then(SExpr::atom) {
                        return Some(value.to_string());
                    }
                }
            }
            Some("fp_text") => {
                let items = item.items().unwrap_or_default();
                if items.get(1).and_then(SExpr::atom) == Some(fp_text) {
                    if let Some(value) = items.get(2).and_then(SExpr::atom) {
                        return Some(value.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn footprint_outline(pads: &[PadPosition]) -> Outline {
    let mut min = Point::new(-0.5, -0.5);
    let mut max = Point::new(0.5, 0.5);
    if let Some(first) = pads.first() {
        let extents = pad_extent(first);
        min = Point::new(first.x - extents.0, first.y - extents.1);
        max = Point::new(first.x + extents.0, first.y + extents.1);
        for pad in pads.iter().skip(1) {
            let extents = pad_extent(pad);
            min.x = min.x.min(pad.x - extents.0);
            min.y = min.y.min(pad.y - extents.1);
            max.x = max.x.max(pad.x + extents.0);
            max.y = max.y.max(pad.y + extents.1);
        }
    }
    Outline {
        shape: OutlineShape::rectangle(
            min.x - 0.25,
            min.y - 0.25,
            max.x - min.x + 0.5,
            max.y - min.y + 0.5,
        ),
        copper: false,
    }
}

fn pad_extent(pad: &PadPosition) -> (f64, f64) {
    let (sin, cos) = pad.rotation.to_radians().sin_cos();
    (
        (pad.width / 2.0 * cos).abs() + (pad.height / 2.0 * sin).abs(),
        (pad.width / 2.0 * sin).abs() + (pad.height / 2.0 * cos).abs(),
    )
}

struct Exporter {
    layers: BTreeMap<u16, String>,
    layer_names: BTreeMap<u16, String>,
    net_codes: BTreeMap<Uuid, u32>,
    nets: Vec<(u32, Uuid, String)>,
    name_only_nets: bool,
}

impl Exporter {
    fn new(design: &PcbDesign) -> Result<Self, ParseError> {
        let mut layers = BTreeMap::new();
        let mut layer_names = BTreeMap::new();
        for layer in &design.layers {
            let id = canonical_layer_id(&layer.name).ok_or_else(|| {
                ParseError::Unsupported(format!(
                    "cannot write KiCad layer with non-standard name '{}'",
                    layer.name
                ))
            })?;
            if let Some(existing) = layers.insert(id, layer.name.clone()) {
                if existing != layer.name {
                    return Err(ParseError::Unsupported(format!(
                        "layers '{}' and '{}' map to KiCad layer id {id}",
                        existing, layer.name
                    )));
                }
            }
            if let Some(existing) = layer_names.insert(layer.id, layer.name.clone()) {
                if existing != layer.name {
                    return Err(ParseError::Unsupported(format!(
                        "duplicate internal layer id {} for '{}' and '{}'",
                        layer.id, existing, layer.name
                    )));
                }
            }
        }

        if !design.outline.points.is_empty() {
            if design
                .outline
                .points
                .iter()
                .any(|point| !point.x.is_finite() || !point.y.is_finite())
            {
                return Err(ParseError::Unsupported(
                    "board outline contains a non-finite coordinate".to_string(),
                ));
            }
            layers.entry(44).or_insert_with(|| "Edge.Cuts".to_string());
        }
        if !design.footprints.is_empty() {
            layers.entry(37).or_insert_with(|| "F.SilkS".to_string());
        }
        if layers.values().all(|name| !name.ends_with(".Cu")) {
            layers.insert(0, "F.Cu".to_string());
            layers.insert(31, "B.Cu".to_string());
        }
        // Hand-built boards use their own sequential layer ids while KiCad's
        // layer table ids are fixed (F.Cu=0, B.Cu=31, In1.Cu=1, ...). Keep an
        // internal-id-to-name map so track and via output uses the right copper.
        for track in &design.tracks {
            if let std::collections::btree_map::Entry::Vacant(entry) =
                layer_names.entry(track.layer)
            {
                if let Some(name) = layers.get(&track.layer) {
                    entry.insert(name.clone());
                }
            }
        }
        for via in &design.vias {
            for layer in [via.layer_start, via.layer_end] {
                if let std::collections::btree_map::Entry::Vacant(entry) = layer_names.entry(layer)
                {
                    if let Some(name) = layers.get(&layer) {
                        entry.insert(name.clone());
                    }
                }
            }
        }
        for arc in &design.arcs {
            if let std::collections::btree_map::Entry::Vacant(entry) = layer_names.entry(arc.layer)
            {
                if let Some(name) = layers.get(&arc.layer) {
                    entry.insert(name.clone());
                }
            }
        }
        for zone in &design.zones {
            for layer in &zone.layers {
                if let std::collections::btree_map::Entry::Vacant(entry) = layer_names.entry(*layer)
                {
                    if let Some(name) = layers.get(layer) {
                        entry.insert(name.clone());
                    }
                }
            }
        }
        for graphic in &design.graphics {
            ensure_export_layer(&mut layers, &mut layer_names, graphic.layer);
        }
        for footprint in &design.footprints {
            for graphic in &footprint.graphics {
                ensure_export_layer(&mut layers, &mut layer_names, graphic.layer);
            }
            for text in [footprint.reference_text.as_ref(), footprint.value_text.as_ref()]
                .into_iter()
                .flatten()
            {
                ensure_export_layer(&mut layers, &mut layer_names, text.layer);
            }
        }

        let top_copper = design
            .copper_layer_ids()
            .first()
            .and_then(|id| layer_names.get(id))
            .cloned()
            .unwrap_or_else(|| "F.Cu".to_string());
        if design.footprints.iter().any(|footprint| !footprint.pad_positions.is_empty()) {
            layers.entry(0).or_insert_with(|| top_copper.clone());
        }

        for track in &design.tracks {
            if !layer_names.contains_key(&track.layer) {
                return Err(ParseError::Unsupported(format!(
                    "track references layer id {} which is not in the board layer table",
                    track.layer
                )));
            }
            if track.path.len() < 2 {
                return Err(ParseError::Unsupported(
                    "track must have at least two path points".to_string(),
                ));
            }
            if !track.width.is_finite() || track.width <= 0.0 {
                return Err(ParseError::Unsupported(
                    "track width must be finite and positive".to_string(),
                ));
            }
            if track.path.iter().any(|point| !point.x.is_finite() || !point.y.is_finite()) {
                return Err(ParseError::Unsupported(
                    "track path contains a non-finite coordinate".to_string(),
                ));
            }
        }
        for via in &design.vias {
            if !layer_names.contains_key(&via.layer_start)
                || !layer_names.contains_key(&via.layer_end)
            {
                return Err(ParseError::Unsupported(format!(
                    "via references undeclared layer {}..{}",
                    via.layer_start, via.layer_end
                )));
            }
            if !via.position.x.is_finite()
                || !via.position.y.is_finite()
                || !via.diameter.is_finite()
                || via.diameter <= 0.0
                || !via.drill.is_finite()
                || via.drill <= 0.0
            {
                return Err(ParseError::Unsupported(
                    "via position, size and drill must be finite and positive".to_string(),
                ));
            }
        }
        for arc in &design.arcs {
            if !layer_names.contains_key(&arc.layer) {
                return Err(ParseError::Unsupported(format!(
                    "copper arc references undeclared layer {}",
                    arc.layer
                )));
            }
            if !arc.width.is_finite()
                || arc.width <= 0.0
                || [arc.start, arc.mid, arc.end]
                    .iter()
                    .any(|point| !point.x.is_finite() || !point.y.is_finite())
            {
                return Err(ParseError::Unsupported(
                    "copper arc geometry must be finite and its width positive".to_string(),
                ));
            }
        }
        for zone in &design.zones {
            if zone.layers.is_empty()
                || zone.layers.iter().any(|layer| !layer_names.contains_key(layer))
            {
                return Err(ParseError::Unsupported(format!(
                    "zone {} references a layer outside the board",
                    zone.id
                )));
            }
            let invalid = zone
                .polygons
                .iter()
                .chain(zone.fills.iter().map(|fill| &fill.points))
                .flatten()
                .any(|point| !point.x.is_finite() || !point.y.is_finite());
            if invalid {
                return Err(ParseError::Unsupported(format!(
                    "zone {} contains a non-finite coordinate",
                    zone.id
                )));
            }
        }
        for graphic in &design.graphics {
            if !layer_names.contains_key(&graphic.layer) {
                return Err(ParseError::Unsupported(format!(
                    "board graphic references undeclared layer {}",
                    graphic.layer
                )));
            }
            if !graphic.width.is_finite() {
                return Err(ParseError::Unsupported(
                    "board graphic width must be finite".to_string(),
                ));
            }
        }
        for footprint in &design.footprints {
            if !footprint.position.x.is_finite() || !footprint.position.y.is_finite() {
                return Err(ParseError::Unsupported(
                    "footprint position must be finite".to_string(),
                ));
            }
            for pad in &footprint.pad_positions {
                if !pad.x.is_finite()
                    || !pad.y.is_finite()
                    || !pad.width.is_finite()
                    || pad.width <= 0.0
                    || !pad.height.is_finite()
                    || pad.height <= 0.0
                    || !pad.rotation.is_finite()
                {
                    return Err(ParseError::Unsupported(format!(
                        "pad on '{}' has invalid geometry",
                        footprint.reference_designator
                    )));
                }
            }
            for graphic in &footprint.graphics {
                if !layer_names.contains_key(&graphic.layer) {
                    return Err(ParseError::Unsupported(format!(
                        "footprint graphic references undeclared layer {}",
                        graphic.layer
                    )));
                }
                if !graphic.width.is_finite() {
                    return Err(ParseError::Unsupported(
                        "footprint graphic width must be finite".to_string(),
                    ));
                }
            }
            for (field, text) in
                [("Reference", &footprint.reference_text), ("Value", &footprint.value_text)]
            {
                if let Some(text) = text {
                    if !layer_names.contains_key(&text.layer) {
                        return Err(ParseError::Unsupported(format!(
                            "footprint {field} text references undeclared layer {}",
                            text.layer
                        )));
                    }
                    if !text.position.x.is_finite()
                        || !text.position.y.is_finite()
                        || !text.rotation.is_finite()
                        || !text.size.is_finite()
                        || text.size <= 0.0
                    {
                        return Err(ParseError::Unsupported(format!(
                            "footprint {field} text has invalid geometry"
                        )));
                    }
                }
            }
        }

        let mut names = design.nets.clone();
        names.sort_by_key(|net| net.id);
        let mut seen_ids = BTreeSet::new();
        let mut seen_names = BTreeSet::new();
        let mut nets = vec![(0, Uuid::nil(), String::new())];
        let mut net_codes = BTreeMap::new();
        for net in names {
            if net.id.is_nil() {
                continue;
            }
            if !seen_ids.insert(net.id) {
                return Err(ParseError::Unsupported(format!("duplicate PCB net id {}", net.id)));
            }
            if net.name.is_empty() {
                return Err(ParseError::Unsupported(format!(
                    "PCB net {} has an empty name",
                    net.id
                )));
            }
            if !seen_names.insert(net.name.clone()) {
                return Err(ParseError::Unsupported(format!(
                    "duplicate PCB net name '{}'",
                    net.name
                )));
            }
            let code = u32::try_from(nets.len()).map_err(|_| {
                ParseError::Unsupported("too many PCB nets for a KiCad net table".to_string())
            })?;
            net_codes.insert(net.id, code);
            nets.push((code, net.id, net.name));
        }

        let mut used: BTreeSet<Uuid> = BTreeSet::new();
        for track in &design.tracks {
            if !track.net_id.is_nil() {
                used.insert(track.net_id);
            }
        }
        for via in &design.vias {
            if let Some(id) = via.net_id {
                if !id.is_nil() {
                    used.insert(id);
                }
            }
        }
        for arc in &design.arcs {
            if !arc.net_id.is_nil() {
                used.insert(arc.net_id);
            }
        }
        for zone in &design.zones {
            if let Some(id) = zone.net_id {
                if !id.is_nil() {
                    used.insert(id);
                }
            }
        }
        for footprint in &design.footprints {
            for pad in &footprint.pad_positions {
                if let Some(id) = pad.net_id {
                    if !id.is_nil() {
                        used.insert(id);
                    }
                }
            }
        }
        for id in used {
            if net_codes.contains_key(&id) {
                continue;
            }
            let mut name = format!("Net-{}", &id.simple().to_string()[..8]);
            let mut suffix = 2;
            while seen_names.contains(&name) {
                name = format!("Net-{}-{suffix}", &id.simple().to_string()[..8]);
                suffix += 1;
            }
            seen_names.insert(name.clone());
            let code = u32::try_from(nets.len()).map_err(|_| {
                ParseError::Unsupported("too many PCB nets for a KiCad net table".to_string())
            })?;
            net_codes.insert(id, code);
            nets.push((code, id, name));
        }

        Ok(Self {
            layers,
            layer_names,
            net_codes,
            nets,
            name_only_nets: uses_name_only_nets(
                design.source.as_ref().and_then(|source| source.version.as_deref()),
            ),
        })
    }

    fn net_name(&self, id: Uuid) -> Option<&str> {
        self.nets.iter().find(|(_, net_id, _)| *net_id == id).map(|(_, _, name)| name.as_str())
    }

    fn net_reference(&self, id: Uuid) -> Option<String> {
        if id.is_nil() {
            return None;
        }
        let name = self.net_name(id)?;
        if self.name_only_nets {
            return Some(quote(name));
        }
        let code = *self.net_codes.get(&id)?;
        (code != 0).then(|| format!("{code} {}", quote(name)))
    }

    fn render(&self, design: &PcbDesign) -> String {
        let source = design.source.as_ref();
        let version = source.and_then(|source| source.version.as_deref()).unwrap_or("20240108");
        let generator = source.and_then(|source| source.generator.as_deref()).unwrap_or("kaicad");
        let mut output = String::new();
        let _ = write!(output, "(kicad_pcb (version {version}) (generator ");
        write_quoted(&mut output, generator);
        output.push_str(")\n");

        let preserved = source.map(|source| source.preserved.as_slice()).unwrap_or_default();
        for head in ["general", "paper", "title_block"] {
            write_preserved(&mut output, preserved, head, 2);
        }
        if !has_head(preserved, "general") {
            output.push_str("  (general (thickness 1.6))\n");
        }
        if !has_head(preserved, "paper") {
            output.push_str("  (paper \"A4\")\n");
        }
        // KiCad has no board-level uuid token. Emitting one makes the file fail
        // to open with "Unknown token 'uuid'" in KiCad's board parser.
        output.push_str("  (layers\n");
        for (id, name) in &self.layers {
            let _ = writeln!(output, "    ({id} {} {})", quote(name), layer_type(name));
        }
        output.push_str("  )\n");
        for head in ["setup", "property"] {
            write_preserved(&mut output, preserved, head, 2);
        }
        if !self.name_only_nets {
            for (code, _, name) in &self.nets {
                let _ = writeln!(output, "  (net {code} {})", quote(name));
            }
        }

        self.write_outline(&mut output, design);
        self.write_footprints(&mut output, design);
        self.write_tracks(&mut output, design);
        self.write_arcs(&mut output, design);
        self.write_vias(&mut output, design);
        self.write_zones(&mut output, design);
        self.write_graphics(&mut output, design);
        for node in preserved {
            if !matches!(
                node.head.as_str(),
                "general" | "paper" | "title_block" | "setup" | "property" | "uuid"
            ) {
                write_node(&mut output, &node.source, 2);
            }
        }
        output.push_str(")\n");
        output
    }

    fn write_outline(&self, output: &mut String, design: &PcbDesign) {
        let points = &design.outline.points;
        if points.len() < 3 {
            return;
        }
        let edge_layer = 44u16;
        let footprint_segments: Vec<(Point, Point)> = design
            .footprints
            .iter()
            .flat_map(|footprint| footprint_edge_segments(footprint, edge_layer))
            .collect();
        for (index, start) in points.iter().enumerate() {
            let end = &points[(index + 1) % points.len()];
            if start == end {
                continue;
            }
            // Footprint Edge.Cuts shapes are written with the footprints. Do
            // not write the same edge twice as a board-level gr_line.
            if footprint_segments.iter().any(|(first, second)| {
                (same_point(*first, *start) && same_point(*second, *end))
                    || (same_point(*first, *end) && same_point(*second, *start))
            }) {
                continue;
            }
            let uuid = Uuid::new_v5(
                &Uuid::NAMESPACE_OID,
                format!("kicad-export-edge|{index}|{}|{}|{}|{}", start.x, start.y, end.x, end.y)
                    .as_bytes(),
            );
            let _ = writeln!(
                output,
                "  (gr_line (start {} {}) (end {} {}) (stroke (width 0.05) (type solid)) (layer \"Edge.Cuts\") (uuid {}))",
                number(start.x),
                number(start.y),
                number(end.x),
                number(end.y),
                quote(&uuid.to_string())
            );
        }
    }

    fn write_footprints(&self, output: &mut String, design: &PcbDesign) {
        for (index, footprint) in design.footprints.iter().enumerate() {
            let layer = if footprint.layer.is_empty() { "F.Cu" } else { &footprint.layer };
            let (mask, paste, silk) = if layer.starts_with('B') {
                ("B.Mask", "B.Paste", "B.SilkS")
            } else {
                ("F.Mask", "F.Paste", "F.SilkS")
            };
            let uuid = if footprint.id.is_nil() {
                Uuid::new_v5(
                    &Uuid::NAMESPACE_OID,
                    format!(
                        "kicad-export-footprint|{}|{}|{}|{}|{}",
                        footprint.name,
                        footprint.reference_designator,
                        footprint.position.x,
                        footprint.position.y,
                        index
                    )
                    .as_bytes(),
                )
            } else {
                footprint.id
            };
            let _ = write!(
                output,
                "  (footprint {} (layer {}) (uuid {})",
                quote(&footprint.name),
                quote(layer),
                quote(&uuid.to_string())
            );
            output.push('\n');
            let _ = writeln!(
                output,
                "    (at {} {} {})",
                number(footprint.position.x),
                number(footprint.position.y),
                number(footprint.rotation)
            );
            if !footprint.path.is_empty() {
                let _ = writeln!(output, "    (path {})", quote(&footprint.path));
            }
            for node in &footprint.preserved {
                if node.head != "uuid" && node.head != "path" {
                    if let Some(rewritten) = footprint_field_rewritten_node(
                        node,
                        &footprint.reference_designator,
                        &footprint.value,
                    ) {
                        write_node(output, &rewritten, 4);
                    } else {
                        write_node(output, &node.source, 4);
                    }
                }
            }
            if !preserved_has_field(&footprint.preserved, "Reference", "reference") {
                let _ = writeln!(
                    output,
                    "    (property \"Reference\" {} (at 0 0 0) (layer {}))",
                    quote(&footprint.reference_designator),
                    quote(silk)
                );
            }
            if !footprint.value.is_empty()
                && !preserved_has_field(&footprint.preserved, "Value", "value")
            {
                let _ = writeln!(
                    output,
                    "    (property \"Value\" {} (at 0 0 0) (layer {}))",
                    quote(&footprint.value),
                    quote(silk)
                );
            }
            for graphic in &footprint.graphics {
                if let Some(layer) = self.layer_names.get(&graphic.layer) {
                    write_footprint_graphic(output, graphic, layer, 4);
                }
            }
            for (pad_index, pad) in footprint.pad_positions.iter().enumerate() {
                let pad_number = if pad.number.is_empty() {
                    (pad_index + 1).to_string()
                } else {
                    pad.number.clone()
                };
                let kind = if pad.kind.is_empty() {
                    match pad.pad_type {
                        PadType::ThroughHole => "thru_hole",
                        PadType::SurfaceMount | PadType::Tented => "smd",
                    }
                } else {
                    &pad.kind
                };
                let shape = match pad.shape.as_str() {
                    "rect" | "roundrect" | "oval" | "circle" | "trapezoid" | "custom" => {
                        pad.shape.as_str()
                    }
                    _ => "rect",
                };
                let layers = if has_head(&pad.preserved, "layers") {
                    String::new()
                } else {
                    match pad.pad_type {
                        PadType::ThroughHole => " (layers \"*.Cu\" \"*.Mask\")".to_string(),
                        PadType::SurfaceMount => {
                            format!(" (layers {} {} {})", quote(layer), quote(paste), quote(mask))
                        }
                        PadType::Tented => format!(" (layers {})", quote(layer)),
                    }
                };
                let drill = if has_head(&pad.preserved, "drill") {
                    String::new()
                } else if pad.pad_type == PadType::ThroughHole {
                    format!(" (drill {})", number(pad.width.min(pad.height) / 2.0))
                } else {
                    String::new()
                };
                let net = pad
                    .net_id
                    .and_then(|id| self.net_reference(id))
                    .map(|reference| format!(" (net {reference})"))
                    .unwrap_or_default();
                let _ = write!(
                    output,
                    "    (pad {} {kind} {shape} (at {} {} {}) (size {} {}){drill}{layers}{net}",
                    quote(&pad_number),
                    number(pad.x),
                    number(pad.y),
                    number(pad.rotation),
                    number(pad.width),
                    number(pad.height)
                );
                if shape == "roundrect" {
                    let _ = write!(
                        output,
                        " (roundrect_rratio {})",
                        number(pad.roundrect_ratio.unwrap_or(0.25))
                    );
                }
                if shape == "trapezoid" {
                    if let Some(delta) = pad.trapezoid_delta {
                        let _ =
                            write!(output, " (rect_delta {} {})", number(delta.x), number(delta.y));
                    }
                }
                for node in &pad.preserved {
                    write_node_inline(output, &node.source);
                }
                output.push_str(")\n");
            }
            output.push_str("  )\n");
        }
    }

    fn write_tracks(&self, output: &mut String, design: &PcbDesign) {
        for (index, track) in design.tracks.iter().enumerate() {
            let Some(layer) = self.layer_names.get(&track.layer) else {
                continue;
            };
            for (segment_index, pair) in track.path.windows(2).enumerate() {
                let uuid = if track.id.is_nil() {
                    Uuid::new_v5(
                        &Uuid::NAMESPACE_OID,
                        format!(
                            "kicad-export-segment|{}|{}|{}|{}|{}|{}|{}",
                            index,
                            segment_index,
                            track.layer,
                            track.width,
                            pair[0].x,
                            pair[0].y,
                            pair[1].x
                        )
                        .as_bytes(),
                    )
                } else {
                    Uuid::new_v5(
                        &Uuid::NAMESPACE_OID,
                        format!("kicad-export-segment|{}|{segment_index}", track.id).as_bytes(),
                    )
                };
                let net = if self.name_only_nets {
                    self.net_reference(track.net_id)
                        .map(|reference| format!(" (net {reference})"))
                        .unwrap_or_default()
                } else {
                    format!(" (net {})", self.net_codes.get(&track.net_id).copied().unwrap_or(0))
                };
                let _ = writeln!(
                    output,
                    "  (segment (start {} {}) (end {} {}) (width {}) (layer {}){net} (uuid {}))",
                    number(pair[0].x),
                    number(pair[0].y),
                    number(pair[1].x),
                    number(pair[1].y),
                    number(track.width),
                    quote(layer),
                    quote(&uuid.to_string())
                );
            }
        }
    }

    fn write_arcs(&self, output: &mut String, design: &PcbDesign) {
        for arc in &design.arcs {
            let Some(layer) = self.layer_names.get(&arc.layer) else {
                continue;
            };
            let net = if self.name_only_nets {
                self.net_reference(arc.net_id)
                    .map(|reference| format!(" (net {reference})"))
                    .unwrap_or_default()
            } else {
                format!(" (net {})", self.net_codes.get(&arc.net_id).copied().unwrap_or(0))
            };
            let _ = writeln!(
                output,
                "  (arc (start {} {}) (mid {} {}) (end {} {}) (width {}) (layer {}){net} (uuid {})",
                number(arc.start.x),
                number(arc.start.y),
                number(arc.mid.x),
                number(arc.mid.y),
                number(arc.end.x),
                number(arc.end.y),
                number(arc.width),
                quote(layer),
                quote(&arc.id.to_string())
            );
            for node in &arc.preserved {
                write_node(output, &node.source, 2);
            }
            output.push_str("  )\n");
        }
    }

    fn write_zones(&self, output: &mut String, design: &PcbDesign) {
        for zone in &design.zones {
            let layer_names: Vec<&str> = zone
                .layers
                .iter()
                .filter_map(|layer| self.layer_names.get(layer).map(String::as_str))
                .collect();
            if layer_names.is_empty() {
                continue;
            }
            let _ = write!(output, "  (zone");
            if let Some(net_id) = zone.net_id {
                if self.name_only_nets {
                    if let Some(name) = self.net_name(net_id) {
                        let _ = write!(output, " (net {})", quote(name));
                    }
                } else if let Some(code) = self.net_codes.get(&net_id) {
                    let _ = write!(output, " (net {code})");
                    if let Some(name) = self.net_name(net_id) {
                        let _ = write!(output, " (net_name {})", quote(name));
                    }
                }
            }
            if layer_names.len() == 1 {
                let _ = write!(output, " (layer {})", quote(layer_names[0]));
            } else {
                output.push_str(" (layers");
                for name in &layer_names {
                    let _ = write!(output, " {}", quote(name));
                }
                output.push(')');
            }
            let _ = writeln!(output, " (uuid {})", quote(&zone.id.to_string()));
            if !zone.name.is_empty() {
                let _ = writeln!(output, "    (name {})", quote(&zone.name));
            }
            if zone.priority != 0 {
                let _ = writeln!(output, "    (priority {})", zone.priority);
            }
            if let Some(keepout) = &zone.keepout {
                output.push_str("    (keepout");
                for (name, disallowed) in [
                    ("tracks", keepout.tracks),
                    ("vias", keepout.vias),
                    ("pads", keepout.pads),
                    ("copperpour", keepout.copper_pour),
                    ("footprints", keepout.footprints),
                ] {
                    if disallowed {
                        let _ = write!(output, " ({name} not_allowed)");
                    }
                }
                output.push_str(")\n");
            }
            let has_fill_settings = zone.thermal_gap.is_some()
                || zone.thermal_bridge_width.is_some()
                || zone.island_removal != IslandRemoval::Never
                || !zone.fill_preserved.is_empty();
            if has_fill_settings {
                output.push_str("    (fill yes");
                if let Some(gap) = zone.thermal_gap {
                    let _ = write!(output, " (thermal_gap {})", number(gap));
                }
                if let Some(width) = zone.thermal_bridge_width {
                    let _ = write!(output, " (thermal_bridge_width {})", number(width));
                }
                match zone.island_removal {
                    IslandRemoval::Always => output.push_str(" (island_removal_mode 0)"),
                    IslandRemoval::Never => {}
                    IslandRemoval::BelowArea { area_min } => {
                        let _ = write!(
                            output,
                            " (island_removal_mode 2) (island_area_min {})",
                            number(area_min)
                        );
                    }
                }
                for node in &zone.fill_preserved {
                    write_node(output, &node.source, 6);
                }
                output.push_str(")\n");
            }
            for node in &zone.preserved {
                write_node(output, &node.source, 4);
            }
            for polygon in &zone.polygons {
                output.push_str("    (polygon (pts");
                for point in polygon {
                    let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
                }
                output.push_str("))\n");
            }
            for fill in &zone.fills {
                output.push_str("    (filled_polygon");
                if let Some(layer) = fill.layer.and_then(|layer| self.layer_names.get(&layer)) {
                    let _ = write!(output, " (layer {})", quote(layer));
                }
                if fill.island {
                    output.push_str(" (island)");
                }
                output.push_str(" (pts");
                for point in &fill.points {
                    let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
                }
                output.push_str("))\n");
            }
            output.push_str("  )\n");
        }
    }

    fn write_graphics(&self, output: &mut String, design: &PcbDesign) {
        for graphic in &design.graphics {
            let Some(layer) = self.layer_names.get(&graphic.layer) else {
                continue;
            };
            if let BoardGraphicKind::Text { text, position, rotation } = &graphic.kind {
                let _ = writeln!(
                    output,
                    "  (gr_text {} (at {} {} {}) (layer {}) (uuid {})",
                    quote(text),
                    number(position.x),
                    number(position.y),
                    number(*rotation),
                    quote(layer),
                    quote(&graphic.id.to_string())
                );
                for node in &graphic.preserved {
                    write_node(output, &node.source, 4);
                }
                if !has_head(&graphic.preserved, "effects") {
                    let size = if graphic.text_size.is_finite() && graphic.text_size > 0.0 {
                        graphic.text_size
                    } else {
                        1.27
                    };
                    let thickness = if graphic.width.is_finite() && graphic.width > 0.0 {
                        graphic.width
                    } else {
                        size / 8.0
                    };
                    let _ = writeln!(
                        output,
                        "    (effects (font (size {} {}) (thickness {})))",
                        number(size),
                        number(size),
                        number(thickness)
                    );
                }
                output.push_str("  )\n");
                continue;
            }
            let head = match &graphic.kind {
                BoardGraphicKind::Line { .. } => "gr_line",
                BoardGraphicKind::Rectangle { .. } => "gr_rect",
                BoardGraphicKind::Circle { .. } => "gr_circle",
                BoardGraphicKind::Arc { .. } => "gr_arc",
                BoardGraphicKind::Polygon { .. } => "gr_poly",
                BoardGraphicKind::Text { .. } => unreachable!(),
            };
            let _ = write!(output, "  ({head}");
            match &graphic.kind {
                BoardGraphicKind::Line { start, end }
                | BoardGraphicKind::Rectangle { start, end } => {
                    let _ = write!(
                        output,
                        " (start {} {}) (end {} {})",
                        number(start.x),
                        number(start.y),
                        number(end.x),
                        number(end.y)
                    );
                }
                BoardGraphicKind::Circle { center, end } => {
                    let _ = write!(
                        output,
                        " (center {} {}) (end {} {})",
                        number(center.x),
                        number(center.y),
                        number(end.x),
                        number(end.y)
                    );
                }
                BoardGraphicKind::Arc { start, mid, end } => {
                    let _ = write!(
                        output,
                        " (start {} {}) (mid {} {}) (end {} {})",
                        number(start.x),
                        number(start.y),
                        number(mid.x),
                        number(mid.y),
                        number(end.x),
                        number(end.y)
                    );
                }
                BoardGraphicKind::Polygon { points } => {
                    output.push_str(" (pts");
                    for point in points {
                        let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
                    }
                    output.push(')');
                }
                BoardGraphicKind::Text { .. } => unreachable!(),
            }
            let _ = write!(output, " (stroke (width {}) (type default))", number(graphic.width));
            if !graphic.fill.is_empty() {
                let _ = write!(output, " (fill {})", graphic.fill);
            }
            let _ = writeln!(
                output,
                " (layer {}) (uuid {})",
                quote(layer),
                quote(&graphic.id.to_string())
            );
            for node in &graphic.preserved {
                write_node(output, &node.source, 4);
            }
            output.push_str("  )\n");
        }
    }

    fn write_vias(&self, output: &mut String, design: &PcbDesign) {
        for (index, via) in design.vias.iter().enumerate() {
            let (Some(start), Some(end)) =
                (self.layer_names.get(&via.layer_start), self.layer_names.get(&via.layer_end))
            else {
                continue;
            };
            let uuid = if via.id.is_nil() {
                Uuid::new_v5(
                    &Uuid::NAMESPACE_OID,
                    format!("kicad-export-via|{index}|{}|{}", via.position.x, via.position.y)
                        .as_bytes(),
                )
            } else {
                via.id
            };
            let net = if self.name_only_nets {
                via.net_id
                    .and_then(|id| self.net_reference(id))
                    .map(|reference| format!(" (net {reference})"))
                    .unwrap_or_default()
            } else {
                format!(
                    " (net {})",
                    via.net_id.and_then(|id| self.net_codes.get(&id).copied()).unwrap_or(0)
                )
            };
            let _ = writeln!(
                output,
                "  (via (at {} {}) (size {}) (drill {}) (layers {} {}){net} (uuid {}))",
                number(via.position.x),
                number(via.position.y),
                number(via.diameter),
                number(via.drill),
                quote(start),
                quote(end),
                quote(&uuid.to_string())
            );
        }
    }
}

fn has_head(nodes: &[PreservedNode], head: &str) -> bool {
    nodes.iter().any(|node| node.head == head)
}

fn write_preserved(output: &mut String, nodes: &[PreservedNode], head: &str, indent: usize) {
    for node in nodes.iter().filter(|node| node.head == head) {
        write_node(output, &node.source, indent);
    }
}

fn write_node(output: &mut String, source: &str, indent: usize) {
    for _ in 0..indent {
        output.push(' ');
    }
    output.push_str(source);
    output.push('\n');
}

fn write_node_inline(output: &mut String, source: &str) {
    output.push(' ');
    output.push_str(source);
}

fn write_footprint_graphic(
    output: &mut String,
    graphic: &BoardGraphic,
    layer: &str,
    indent: usize,
) {
    let head = match &graphic.kind {
        BoardGraphicKind::Line { .. } => "fp_line",
        BoardGraphicKind::Rectangle { .. } => "fp_rect",
        BoardGraphicKind::Circle { .. } => "fp_circle",
        BoardGraphicKind::Arc { .. } => "fp_arc",
        BoardGraphicKind::Polygon { .. } => "fp_poly",
        BoardGraphicKind::Text { .. } => return,
    };
    let pad = " ".repeat(indent);
    let _ = write!(output, "{pad}({head}");
    match &graphic.kind {
        BoardGraphicKind::Line { start, end } | BoardGraphicKind::Rectangle { start, end } => {
            let _ = write!(
                output,
                " (start {} {}) (end {} {})",
                number(start.x),
                number(start.y),
                number(end.x),
                number(end.y)
            );
        }
        BoardGraphicKind::Circle { center, end } => {
            let _ = write!(
                output,
                " (center {} {}) (end {} {})",
                number(center.x),
                number(center.y),
                number(end.x),
                number(end.y)
            );
        }
        BoardGraphicKind::Arc { start, mid, end } => {
            let _ = write!(
                output,
                " (start {} {}) (mid {} {}) (end {} {})",
                number(start.x),
                number(start.y),
                number(mid.x),
                number(mid.y),
                number(end.x),
                number(end.y)
            );
        }
        BoardGraphicKind::Polygon { points } => {
            output.push_str(" (pts");
            for point in points {
                let _ = write!(output, " (xy {} {})", number(point.x), number(point.y));
            }
            output.push(')');
        }
        BoardGraphicKind::Text { .. } => unreachable!(),
    }
    let _ = write!(output, " (stroke (width {}) (type solid))", number(graphic.width));
    if !graphic.fill.is_empty() {
        let _ = write!(output, " (fill {})", graphic.fill);
    }
    let _ = writeln!(output, " (layer {}) (uuid {})", quote(layer), quote(&graphic.id.to_string()));
    for node in &graphic.preserved {
        write_node(output, &node.source, indent + 2);
    }
    let _ = writeln!(output, "{pad})");
}

fn parse_at(node: &SExpr) -> Result<(Point, f64), ParseError> {
    let at = node
        .child("at")
        .ok_or_else(|| ParseError::Syntax("object is missing its position".to_string()))?;
    let x = number_at(at, 1, "x")?;
    let y = number_at(at, 2, "y")?;
    let angle = match at.get(3).and_then(SExpr::atom) {
        Some(value) => value
            .parse::<f64>()
            .map_err(|_| ParseError::Syntax(format!("invalid angle '{value}'")))?,
        None => 0.0,
    };
    Ok((Point::new(x, y), angle))
}

fn parse_point(node: &SExpr, child: &str) -> Result<Point, ParseError> {
    let at = node
        .child(child)
        .ok_or_else(|| ParseError::Syntax(format!("object is missing '{child}'")))?;
    Ok(Point::new(number_at(at, 1, "x")?, number_at(at, 2, "y")?))
}

fn parse_uuid(node: &SExpr) -> Option<Uuid> {
    node.child("uuid")
        .and_then(|uuid| uuid.get(1))
        .and_then(SExpr::atom)
        .and_then(|value| Uuid::parse_str(value).ok())
}

fn resolve_layer(node: &SExpr, layers: &BTreeMap<String, u16>) -> Result<u16, ParseError> {
    let name = node
        .child("layer")
        .and_then(|layer| layer.get(1))
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax("object is missing its layer".to_string()))?;
    layers.get(name).copied().or_else(|| canonical_layer_id(name)).ok_or_else(|| {
        ParseError::Unsupported(format!("object references undeclared layer '{name}'"))
    })
}

fn canonical_layer_name(id: u16) -> Option<String> {
    if (1..=30).contains(&id) {
        return Some(format!("In{id}.Cu"));
    }
    let name = match id {
        0 => "F.Cu",
        31 => "B.Cu",
        32 => "B.Adhes",
        33 => "F.Adhes",
        34 => "B.Paste",
        35 => "F.Paste",
        36 => "B.SilkS",
        37 => "F.SilkS",
        38 => "B.Mask",
        39 => "F.Mask",
        40 => "Dwgs.User",
        41 => "Cmts.User",
        42 => "Eco1.User",
        43 => "Eco2.User",
        44 => "Edge.Cuts",
        45 => "Margin",
        46 => "B.CrtYd",
        47 => "F.CrtYd",
        48 => "B.Fab",
        49 => "F.Fab",
        _ => return None,
    };
    Some(name.to_string())
}

/// Add a layer referenced by a footprint graphic or text to the export maps.
fn ensure_export_layer(
    layers: &mut BTreeMap<u16, String>,
    layer_names: &mut BTreeMap<u16, String>,
    id: u16,
) {
    if layer_names.contains_key(&id) {
        return;
    }
    if let Some(name) = layers.get(&id).cloned().or_else(|| canonical_layer_name(id)) {
        if canonical_layer_id(&name) == Some(id) {
            layers.entry(id).or_insert_with(|| name.clone());
        }
        layer_names.insert(id, name);
    }
}

fn number_in_child(node: &SExpr, child: &str) -> Result<f64, ParseError> {
    let values = node
        .child(child)
        .ok_or_else(|| ParseError::Syntax(format!("object is missing '{child}'")))?;
    number_at(values, 1, child)
}

fn number_at(items: &[SExpr], index: usize, field: &str) -> Result<f64, ParseError> {
    let value = items
        .get(index)
        .and_then(SExpr::atom)
        .ok_or_else(|| ParseError::Syntax(format!("{field} is missing")))?;
    let parsed = value
        .parse::<f64>()
        .map_err(|_| ParseError::Syntax(format!("invalid {field} '{value}'")))?;
    if !parsed.is_finite() {
        return Err(ParseError::Unsupported(format!("{field} must be finite")));
    }
    Ok(parsed)
}

fn same_point(left: Point, right: Point) -> bool {
    (left.x - right.x).abs() <= 1e-9 && (left.y - right.y).abs() <= 1e-9
}

fn net_id(name: &str) -> Uuid {
    Uuid::new_v5(&Uuid::NAMESPACE_OID, format!("kicad-pcb-net|{name}").as_bytes())
}

fn canonical_layer_id(name: &str) -> Option<u16> {
    if let Some(inner) = name.strip_prefix("In").and_then(|name| name.strip_suffix(".Cu")) {
        if let Ok(number) = inner.parse::<u16>() {
            if (1..=30).contains(&number) {
                return Some(number);
            }
        }
    }
    if let Some(inner) = name.strip_prefix("User.") {
        if let Ok(number) = inner.parse::<u16>() {
            if (1..=9).contains(&number) {
                // KiCad accepts arbitrary unique ids for user layers. Keeping
                // these above the fixed layer range avoids collisions with
                // legacy standard-layer ids in older board files.
                return Some(1000 + number);
            }
        }
    }
    Some(match name {
        "F.Cu" => 0,
        "B.Cu" => 31,
        "B.Adhes" => 32,
        "F.Adhes" => 33,
        "B.Paste" => 34,
        "F.Paste" => 35,
        "B.SilkS" => 36,
        "F.SilkS" => 37,
        "B.Mask" => 38,
        "F.Mask" => 39,
        "Dwgs.User" => 40,
        "Cmts.User" => 41,
        "Eco1.User" => 42,
        "Eco2.User" => 43,
        "Edge.Cuts" => 44,
        "Margin" => 45,
        "B.CrtYd" => 46,
        "F.CrtYd" => 47,
        "B.Fab" => 48,
        "F.Fab" => 49,
        _ => return None,
    })
}

fn layer_type(name: &str) -> &'static str {
    if name.ends_with(".Cu") { "signal" } else { "user" }
}

fn layer_kind(name: &str) -> core::LayerKind {
    if name.ends_with(".Cu") {
        core::LayerKind::Copper
    } else if name.contains("SilkS") {
        core::LayerKind::SilkScreen
    } else if name.contains("Mask") {
        core::LayerKind::SolderMask
    } else {
        core::LayerKind::Mechanical
    }
}

fn number(value: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    value.to_string()
}

fn quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::{load_pcb, parse_footprint, parse_pcb, save_pcb, write_footprint, write_pcb};
    use pcb::{IslandRemoval, PcbDesign, PcbNet, Track};
    use uuid::Uuid;

    const LEGACY_ROOT_UUID: &str = "33333333-3333-3333-3333-333333333333";
    const FIXTURE: &str = r#"
(kicad_pcb (version 20240108) (generator pcbnew)
  (uuid "33333333-3333-3333-3333-333333333333")
  (layers
    (0 "F.Cu" signal)
    (31 "B.Cu" signal)
    (37 "F.SilkS" user)
    (44 "Edge.Cuts" user)
  )
  (net 0 "")
  (net 1 "GND")
  (net 2 "VBUS")
  (gr_line (start 0 0) (end 20 0) (layer "Edge.Cuts") (width 0.05))
  (gr_line (start 20 0) (end 20 10) (layer "Edge.Cuts") (width 0.05))
  (gr_line (start 20 10) (end 0 10) (layer "Edge.Cuts") (width 0.05))
  (gr_line (start 0 10) (end 0 0) (layer "Edge.Cuts") (width 0.05))
  (footprint "Package_SO:SOIC-8" (layer "F.Cu") (at 6 5 90)
    (property "Reference" "U1" (at 0 0 0) (layer "F.SilkS"))
    (pad "1" smd roundrect (at 1 0 0) (size 1 0.6) (layers "F.Cu" "F.Paste" "F.Mask") (net 1 "GND"))
    (pad "2" thru_hole circle (at -1 0 0) (size 1.2 1.2) (drill 0.6) (layers "*.Cu" "*.Mask") (net 2 "VBUS"))
  )
  (segment (start 6 3) (end 10 3) (width 0.25) (layer "F.Cu") (net 1 "GND") (uuid "11111111-1111-1111-1111-111111111111"))
  (via (at 10 3) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1 "GND") (uuid "22222222-2222-2222-2222-222222222222"))
)
"#;

    fn sample_design() -> PcbDesign {
        let gnd = Uuid::from_u128(1);
        let p3v3 = Uuid::from_u128(2);
        PcbDesign {
            id: Uuid::from_u128(99),
            outline: core::PcbOutline::rectangle(20.0, 10.0),
            layers: vec![
                core::PcbLayer::new(0, "F.Cu", core::LayerKind::Copper),
                core::PcbLayer::new(31, "B.Cu", core::LayerKind::Copper),
            ],
            stackup: core::Stackup { layers: vec![0, 31] },
            nets: vec![
                PcbNet { id: gnd, name: "GND".to_string() },
                PcbNet { id: p3v3, name: "3V3".to_string() },
            ],
            footprints: vec![pcb::Footprint {
                name: "R_0603".to_string(),
                reference_designator: "R1".to_string(),
                position: core::Point::new(4.0, 5.0),
                pad_positions: vec![
                    pcb::PadPosition {
                        number: "1".to_string(),
                        x: -0.8,
                        y: 0.0,
                        pad_type: pcb::PadType::SurfaceMount,
                        width: 1.4,
                        height: 0.8,
                        net_id: Some(gnd),
                        ..pcb::PadPosition::default()
                    },
                    pcb::PadPosition {
                        number: "2".to_string(),
                        x: 0.8,
                        y: 0.0,
                        pad_type: pcb::PadType::SurfaceMount,
                        width: 1.4,
                        height: 0.8,
                        net_id: Some(p3v3),
                        ..pcb::PadPosition::default()
                    },
                ],
                ..pcb::Footprint::default()
            }],
            tracks: vec![Track {
                id: Uuid::from_u128(4),
                net_id: gnd,
                layer: 0,
                width: 0.25,
                path: vec![core::Point::new(3.2, 5.0), core::Point::new(1.0, 5.0)],
            }],
            vias: vec![pcb::Via {
                id: Uuid::from_u128(5),
                net_id: Some(gnd),
                position: core::Point::new(1.0, 5.0),
                layer_start: 0,
                layer_end: 31,
                diameter: 0.6,
                drill: 0.3,
            }],
            ..PcbDesign::default()
        }
    }

    #[test]
    fn imports_outline_footprint_track_via_and_names() {
        let imported = parse_pcb(FIXTURE).expect("fixture imports");

        assert_eq!(imported.design.outline.points.len(), 4);
        assert_eq!(imported.design.tracks.len(), 1);
        assert_eq!(imported.design.vias.len(), 1);
        assert_eq!(imported.design.footprints.len(), 1);
        assert_eq!(imported.design.nets.len(), 2);
        assert_eq!(imported.design.id.to_string(), LEGACY_ROOT_UUID);
        assert!(imported.warnings.is_empty(), "unexpected warnings: {:?}", imported.warnings);
        assert!(!imported.warnings.iter().any(|warning| warning.contains("bounding rectangle")));

        let footprint = &imported.design.footprints[0];
        assert_eq!(footprint.reference_designator, "U1");
        assert_eq!(footprint.pad_positions.len(), 2);
        assert_eq!(footprint.pad_positions[0].number, "1");
        assert_eq!(footprint.pad_positions[0].net_id, Some(super::net_id("GND")));
        assert_eq!(footprint.pad_positions[1].pad_type, pcb::PadType::ThroughHole);
        assert_eq!(imported.design.net_name(super::net_id("GND")), Some("GND"));
        assert_eq!(
            imported.design.tracks[0].id,
            Uuid::from_u128(0x11111111111111111111111111111111)
        );
        assert_eq!(imported.design.vias[0].layer_end, 31);
    }

    #[test]
    fn importer_rotates_footprint_pads_and_reports_unsupported_data() {
        let document = FIXTURE.replace(
            "  (footprint",
            "  (zone (net 1) (net_name \"GND\") (layer \"F.Cu\") (filled_polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))\n  (footprint",
        );
        let imported = parse_pcb(&document).expect("fixture imports");

        let footprint = &imported.design.footprints[0];
        assert!((footprint.pad_positions[0].x - 1.0).abs() < 1e-9);
        assert!((footprint.pad_positions[0].y - 0.0).abs() < 1e-9);
        assert_eq!(footprint.rotation, 90.0);
        assert_eq!(footprint.pad_positions[0].rotation, 0.0);
        assert_eq!(imported.design.zones.len(), 1);
        assert!(imported.design.zones[0].filled_polygons(0).next().is_some());
        assert!(!imported.warnings.iter().any(|warning| warning.contains("zone")));
    }

    #[test]
    fn zone_fill_thermal_island_and_unknown_fill_children_round_trip() {
        let document = FIXTURE.replace(
            "  (footprint",
            "  (zone (net 1) (net_name \"GND\") (layer \"F.Cu\")\n    (fill yes (thermal_gap 0.75) (thermal_bridge_width 0.5) (island_removal_mode 2) (island_area_min 12.5) (keep_custom yes))\n    (polygon (pts (xy 2 2) (xy 18 2) (xy 18 18) (xy 2 18))))\n  (footprint",
        );
        let imported = parse_pcb(&document).expect("fixture imports");
        let zone = &imported.design.zones[0];
        assert_eq!(zone.thermal_gap, Some(0.75));
        assert_eq!(zone.thermal_bridge_width, Some(0.5));
        assert_eq!(zone.island_removal, IslandRemoval::BelowArea { area_min: 12.5 });
        assert_eq!(zone.fill_preserved.len(), 1);
        assert!(zone.fill_preserved[0].source.contains("keep_custom"));

        let exported = write_pcb(&imported.design).expect("board exports");
        assert!(exported.contains(
            "(fill yes (thermal_gap 0.75) (thermal_bridge_width 0.5) (island_removal_mode 2) (island_area_min 12.5)"
        ));
        assert!(exported.contains("(keep_custom yes)"));
        let restored = parse_pcb(&exported).expect("exported board reimports");
        assert_eq!(restored.design.zones[0].thermal_gap, Some(0.75));
        assert_eq!(restored.design.zones[0].thermal_bridge_width, Some(0.5));
        assert_eq!(
            restored.design.zones[0].island_removal,
            IslandRemoval::BelowArea { area_min: 12.5 }
        );
        assert_eq!(restored.design.zones[0].fill_preserved.len(), 1);
    }

    #[test]
    fn write_then_parse_round_trips_supported_board() {
        let legacy = parse_pcb(FIXTURE).expect("legacy board imports");
        let repaired = write_pcb(&legacy.design).expect("legacy board rewrites");
        assert!(!repaired.lines().any(|line| line.starts_with("  (uuid ")));

        let design = sample_design();
        let document = write_pcb(&design).expect("design writes");

        assert!(document.starts_with("(kicad_pcb"));
        assert!(!document.lines().any(|line| line.starts_with("  (uuid ")));
        assert!(document.contains("(footprint \"R_0603\" (layer \"F.Cu\") (uuid \""));
        assert!(document.contains("(net 1 \"GND\")"));
        assert!(document.contains("(net 2 \"3V3\")"));
        assert!(document.contains("(pad \"1\" smd rect"));
        assert!(document.contains("(net 1 \"GND\")") && document.contains("(net 2 \"3V3\")"));
        assert!(document.contains("(stroke (width 0.05) (type solid))"));
        let restored = parse_pcb(&document).expect("written board parses").design;

        assert_eq!(restored.outline.points, design.outline.points);
        assert_eq!(restored.net_name(restored.tracks[0].net_id), Some("GND"));
        assert_eq!(
            restored.net_name(restored.footprints[0].pad_positions[1].net_id.expect("pad net")),
            Some("3V3")
        );
        assert_eq!(restored.footprints.len(), 1);
        assert_eq!(restored.footprints[0].reference_designator, "R1");
        assert_eq!(restored.footprints[0].pad_positions.len(), 2);
        assert_eq!(restored.footprints[0].pad_positions[0].number, "1");
        assert_eq!(restored.footprints[0].pad_positions[1].number, "2");
        assert_eq!(restored.tracks.len(), 1);
        assert_eq!(restored.vias.len(), 1);
        assert_eq!(restored.vias[0].layer_end, 31);
    }

    #[test]
    fn writer_generates_names_for_unnamed_used_nets() {
        let mut design = sample_design();
        design.nets.clear();
        let document = write_pcb(&design).expect("design writes");

        assert!(document.contains("Net-"));
        let restored = parse_pcb(&document).expect("written board parses").design;
        assert_eq!(restored.nets.len(), 2);
        assert!(restored.nets.iter().all(|net| net.name.starts_with("Net-")));
    }

    #[test]
    fn write_rejects_nonstandard_layer_names() {
        let mut design = sample_design();
        design.layers[0].name = "TopCopper".to_string();

        let error = write_pcb(&design).expect_err("unknown layer must fail");
        assert!(error.to_string().contains("non-standard name"));
    }

    #[test]
    fn graphic_fill_syntax_and_user_layers_round_trip() {
        let document = FIXTURE
            .replace(
                "    (37 \"F.SilkS\" user)\n",
                "    (37 \"F.SilkS\" user)\n    (51 \"User.7\" user)\n",
            )
            .replace(
                "  (gr_line (start 0 0)",
                "  (gr_rect (start 2 2) (end 4 4) (stroke (width 0.1) (type solid)) (fill no) (layer \"User.7\") (uuid \"77777777-7777-7777-7777-777777777777\"))\n  (gr_line (start 0 0)",
            );
        let imported = parse_pcb(&document).expect("fixture with user layer imports");
        assert_eq!(imported.design.graphics.len(), 1);

        let exported = write_pcb(&imported.design).expect("user layer exports");
        assert!(exported.contains("(1007 \"User.7\" user)"));
        assert!(exported.contains("(fill no)"));
        let restored = parse_pcb(&exported).expect("exported user layer reimports");
        assert_eq!(restored.design.graphics.len(), 1);
    }

    #[test]
    fn writer_maps_sequential_internal_layer_ids_to_kicad_names() {
        let mut design = sample_design();
        design.layers = vec![
            core::PcbLayer::new(0, "F.Cu", core::LayerKind::Copper),
            core::PcbLayer::new(1, "B.Cu", core::LayerKind::Copper),
        ];
        design.stackup = core::Stackup { layers: vec![0, 1] };
        design.tracks[0].layer = 1;
        design.vias[0].layer_end = 1;

        let document = write_pcb(&design).expect("sequential layer ids write");
        assert!(document.contains("(layer \"B.Cu\")"));
        assert!(document.contains("(layers \"F.Cu\" \"B.Cu\")"));

        let restored = parse_pcb(&document).expect("written board parses").design;
        assert!(!restored.id.is_nil());
        assert_eq!(restored.tracks[0].layer, 31);
        assert_eq!(restored.vias[0].layer_end, 31);
    }

    #[test]
    fn malformed_and_wrong_root_documents_are_errors() {
        assert!(parse_pcb("(kicad_pcb (layers)").is_err());
        assert!(parse_pcb("(not_a_board)").is_err());
        assert!(parse_pcb("(kicad_pcb)").is_err());
    }

    #[test]
    fn missing_layers_and_bad_segment_width_are_reported() {
        let no_layers = "(kicad_pcb)";
        assert!(parse_pcb(no_layers).is_err());

        let bad_width = FIXTURE.replace("(width 0.25)", "(width 0)");
        let error = parse_pcb(&bad_width).expect_err("zero width must fail");
        assert!(error.to_string().contains("positive"));
    }

    #[test]
    fn open_outline_is_reported_and_still_imported() {
        let document = FIXTURE
            .replace("  (gr_line (start 0 10) (end 0 0) (layer \"Edge.Cuts\") (width 0.05))\n", "");
        let imported = parse_pcb(&document).expect("open outline imports");

        assert!(imported.design.outline.points.len() >= 3);
        assert!(imported.warnings.iter().any(|warning| warning.contains("not closed")));
    }

    #[test]
    fn edge_cuts_arcs_are_sampled_into_the_outline_and_round_trip() {
        const ROUNDED: &str = r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (layers
    (0 "F.Cu" signal)
    (44 "Edge.Cuts" user)
  )
  (gr_line (start 2 0) (end 8 0) (stroke (width 0.05) (type default)) (layer "Edge.Cuts"))
  (gr_arc (start 8 0) (mid 9 1) (end 8 2) (stroke (width 0.05) (type default)) (layer "Edge.Cuts"))
  (gr_line (start 8 2) (end 2 2) (stroke (width 0.05) (type default)) (layer "Edge.Cuts"))
  (gr_line (start 2 2) (end 2 0) (stroke (width 0.05) (type default)) (layer "Edge.Cuts"))
)"#;
        let imported = parse_pcb(ROUNDED).expect("rounded outline imports");
        assert!(imported.design.outline.points.len() > 4);
        assert!(imported.design.outline.is_closed());
        assert!(imported.design.outline.points.iter().any(|point| point.x > 8.5));
        assert!(!imported.warnings.iter().any(|warning| warning.contains("arc")));
        assert!(
            !imported.design.source.as_ref().expect("source").contains("gr_arc"),
            "sampled arc should not also be preserved"
        );

        let document = write_pcb(&imported.design).expect("rounded outline exports");
        let restored = parse_pcb(&document).expect("exported rounded outline reimports");
        assert_eq!(restored.design.outline.points, imported.design.outline.points);
    }

    #[test]
    fn footprint_edge_cuts_close_the_board_outline_and_are_not_written_twice() {
        const BRIDGED: &str = r#"(kicad_pcb (version 20240108) (generator pcbnew)
  (layers
    (0 "F.Cu" signal)
    (37 "F.SilkS" user)
    (44 "Edge.Cuts" user)
  )
  (gr_line (start 0 0) (end 10 0) (layer "Edge.Cuts"))
  (gr_line (start 20 0) (end 20 10) (layer "Edge.Cuts"))
  (gr_line (start 20 10) (end 0 10) (layer "Edge.Cuts"))
  (gr_line (start 0 10) (end 0 0) (layer "Edge.Cuts"))
  (footprint "Connector:Edge" (layer "F.Cu") (at 15 0)
    (fp_line (start -5 0) (end 5 0) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))
    (pad "1" smd rect (at 0 2) (size 1 1) (layers "F.Cu")))
)"#;
        let imported = parse_pcb(BRIDGED).expect("bridged outline imports");
        assert!(imported.design.outline.is_closed());
        assert!(
            !imported.warnings.iter().any(|warning| warning.contains("not closed")),
            "footprint edge should close the outline: {:?}",
            imported.warnings
        );
        assert!(
            imported.design.outline.points.iter().any(|point| point.x == 10.0 && point.y == 0.0),
            "outline did not include the footprint edge"
        );

        let document = write_pcb(&imported.design).expect("bridged outline exports");
        // The outline has five edges. Four are board gr_lines and the top
        // gap is the original footprint Edge.Cuts line, written once.
        assert_eq!(document.matches("(layer \"Edge.Cuts\")").count(), 5, "{document}");
        assert_eq!(document.matches("(fp_line").count(), 1, "{document}");
        let restored = parse_pcb(&document).expect("exported bridged outline parses");
        assert!(restored.design.outline.is_closed());
        assert!(
            !restored.warnings.iter().any(|warning| warning.contains("not closed")),
            "exported outline is open: {:?}",
            restored.warnings
        );
    }

    #[test]
    fn file_helpers_round_trip_and_create_parent_directories() {
        let directory =
            std::env::temp_dir().join(format!("kaicad-kicad-pcb-test-{}", Uuid::new_v4()));
        let path = directory.join("nested/board.kicad_pcb");
        let design = sample_design();

        save_pcb(&design, &path).expect("save board");
        let loaded = load_pcb(&path).expect("load board");
        assert_eq!(loaded.design.tracks.len(), 1);
        assert_eq!(loaded.design.nets.len(), 2);

        std::fs::remove_dir_all(directory).expect("clean temp directory");
    }

    #[test]
    fn imports_and_writes_kicad10_name_only_nets() {
        const KICAD10: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew")
  (layers
    (0 "F.Cu" signal)
    (31 "B.Cu" signal)
    (37 "F.SilkS" user)
  )
  (footprint "Test:Part" (layer "F.Cu") (at 5 5)
    (property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1)
      (layers "F.Cu" "F.Paste" "F.Mask") (net "GND")))
  (segment (start 5 5) (end 10 5) (width 0.25) (layer "F.Cu") (net "GND")
    (uuid "33333333-3333-3333-3333-333333333333"))
  (via (at 10 5) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND")
    (uuid "44444444-4444-4444-4444-444444444444"))
)"#;

        let imported = parse_pcb(KICAD10).expect("KiCad 10 board imports");
        let gnd = super::net_id("GND");
        assert_eq!(imported.design.nets.len(), 1);
        assert_eq!(imported.design.net_name(gnd), Some("GND"));
        assert_eq!(imported.design.footprints[0].pad_positions[0].net_id, Some(gnd));
        assert_eq!(imported.design.tracks[0].net_id, gnd);
        assert_eq!(imported.design.vias[0].net_id, Some(gnd));

        let document = write_pcb(&imported.design).expect("KiCad 10 board writes");
        assert!(document.contains("(version 20260206)"));
        assert!(!document.contains("(net 0 \"\")"));
        assert!(!document.contains("(net 1 \"GND\")"));
        assert!(document.contains("(pad \"1\" smd rect"));
        assert_eq!(document.matches("(net \"GND\")").count(), 3);

        let restored = parse_pcb(&document).expect("written KiCad 10 board parses").design;
        assert_eq!(restored.nets.len(), 1);
        assert_eq!(restored.net_name(restored.tracks[0].net_id), Some("GND"));
        assert_eq!(restored.footprints[0].pad_positions[0].net_id, Some(gnd));
        assert_eq!(restored.vias[0].net_id, Some(gnd));

        let numeric_name = parse_pcb(&KICAD10.replace("\"GND\"", "\"1\""))
            .expect("numeric net name is not a code");
        assert_eq!(numeric_name.design.nets[0].name, "1");
    }

    #[test]
    fn footprint_link_path_round_trips_without_duplication() {
        const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test")
          (general (thickness 1.6))
          (paper "A4")
          (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user))
          (setup (pad_to_mask_clearance 0))
          (net 0 "")
          (footprint "Test:Part" (layer "F.Cu") (at 5 5) (path "/11111111-1111-1111-1111-111111111111/22222222-2222-2222-2222-222222222222")
            (property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS"))
            (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")))
        )"#;
        let imported = parse_pcb(BOARD).expect("board with footprint path parses");
        let path = "/11111111-1111-1111-1111-111111111111/22222222-2222-2222-2222-222222222222";
        assert_eq!(imported.design.footprints[0].path, path);
        assert!(
            !imported.design.footprints[0].preserved.iter().any(|node| node.head == "path"),
            "path is modelled, not preserved"
        );
        let document = write_pcb(&imported.design).expect("board writes");
        assert_eq!(document.matches("(path \"/11111111").count(), 1);
        let restored = parse_pcb(&document).expect("written board parses").design;
        assert_eq!(restored.footprints[0].path, path);
    }

    #[test]
    fn footprint_property_fields_reads_named_properties() {
        const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test")
          (general (thickness 1.6))
          (paper "A4")
          (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user))
          (setup (pad_to_mask_clearance 0))
          (net 0 "")
          (footprint "Test:Part" (layer "F.Cu") (at 5 5)
            (property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS"))
            (property "Value" "10k" (at 0 2 0) (layer "F.Fab"))
            (property "MPN" "ABC-123" (at 0 0 0) (layer "F.Fab"))
            (property "Datasheet" "https://example.com" (at 0 0 0) (layer "F.Fab"))
            (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")))
        )"#;
        let imported = parse_pcb(BOARD).expect("board with footprint fields parses");
        let fields = super::footprint_property_fields(&imported.design.footprints[0]);
        assert_eq!(
            fields,
            vec![
                ("MPN".to_string(), "ABC-123".to_string()),
                ("Datasheet".to_string(), "https://example.com".to_string()),
            ]
        );
    }

    #[test]
    fn standalone_footprint_round_trip_preserves_shapes_and_graphics() {
        const MOD: &str = r#"(footprint "R_0603" (version 20240108) (generator pcbnew)
          (layer "F.Cu")
          (fp_line (start -1 0) (end 1 0) (stroke (width 0.1) (type solid)) (layer "F.SilkS"))
          (pad "1" smd roundrect (at -0.8 0) (size 1.4 0.8) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.2))
          (pad "2" thru_hole circle (at 0.8 0) (size 1.2 1.2) (drill 0.6) (layers "*.Cu" "*.Mask"))
        )"#;

        let imported = parse_footprint(MOD).expect("footprint parses");
        assert_eq!(imported.footprint.layer, "F.Cu");
        assert_eq!(imported.footprint.pad_positions[0].shape, "roundrect");
        assert_eq!(imported.footprint.pad_positions[1].kind, "thru_hole");
        assert!(
            imported
                .footprint
                .graphics
                .iter()
                .any(|graphic| matches!(graphic.kind, pcb::BoardGraphicKind::Line { .. }))
        );
        assert!(!imported.footprint.preserved.iter().any(|node| node.head == "fp_line"));

        let document = write_footprint(&imported.footprint).expect("footprint writes");
        assert!(document.starts_with("(footprint \"R_0603\""));
        assert!(document.contains("(fp_line"));
        assert!(document.contains("smd roundrect"));
        assert!(document.contains("(roundrect_rratio 0.2)"));

        let restored = parse_footprint(&document).expect("written footprint parses");
        assert_eq!(restored.footprint.pad_positions.len(), 2);
        assert_eq!(restored.footprint.pad_positions[0].shape, "roundrect");
    }

    #[test]
    fn footprint_uuid_is_semantic_preserved_and_written_once() {
        const MOD: &str = r#"(footprint "R_0603" (version 20240108) (generator pcbnew)
          (layer "F.Cu")
          (uuid "10000000-0000-0000-0000-000000000008")
          (pad "1" smd rect (at 0 0 0) (size 1 1) (layers "F.Cu"))
        )"#;
        let expected = Uuid::parse_str("10000000-0000-0000-0000-000000000008").expect("uuid");
        let imported = parse_footprint(MOD).expect("footprint parses");
        assert_eq!(imported.footprint.id, expected);
        assert!(!imported.footprint.preserved.iter().any(|node| node.head == "uuid"));

        let document = write_footprint(&imported.footprint).expect("footprint writes");
        assert_eq!(document.matches("(uuid ").count(), 1, "unexpected uuid nodes: {document}");
        assert!(document.contains("(uuid \"10000000-0000-0000-0000-000000000008\")"));
        let restored = parse_footprint(&document).expect("written footprint parses");
        assert_eq!(restored.footprint.id, expected);

        let without_uuid = MOD.replace("  (uuid \"10000000-0000-0000-0000-000000000008\")\n", "");
        let first = parse_footprint(&without_uuid).expect("id-less footprint parses");
        let second = parse_footprint(&without_uuid).expect("id-less footprint parses again");
        assert!(!first.footprint.id.is_nil());
        assert_eq!(first.footprint.id, second.footprint.id);
    }

    #[test]
    fn board_footprint_uuid_is_preserved_through_board_round_trip() {
        let imported = parse_pcb(FIXTURE).expect("fixture imports");
        let id = imported.design.footprints[0].id;
        assert!(!id.is_nil());
        assert!(!imported.design.footprints[0].preserved.iter().any(|node| node.head == "uuid"));

        let document = write_pcb(&imported.design).expect("board writes");
        assert!(document.contains(&format!("(uuid \"{id}\")")));
        let restored = parse_pcb(&document).expect("board reparses");
        assert_eq!(restored.design.footprints[0].id, id);
    }

    #[test]
    fn rewritten_reference_survives_footprint_and_board_round_trips() {
        const MOD: &str = r#"(footprint "R_0603" (version 20240108) (generator pcbnew)
          (layer "F.Cu")
          (property "Reference" "REF**" (at 0 -2 0) (layer "F.SilkS"))
          (fp_line (start -1 0) (end 1 0) (stroke (width 0.1) (type solid)) (layer "F.SilkS"))
          (pad "1" smd rect (at 0 0 0) (size 1 1) (layers "F.Cu"))
        )"#;
        let mut footprint = parse_footprint(MOD).expect("footprint parses").footprint;
        footprint.reference_designator = "R7".to_string();
        let document = write_footprint(&footprint).expect("footprint writes");
        assert!(
            document.contains("(property \"Reference\" \"R7\" (at 0 -2 0) (layer \"F.SilkS\"))"),
            "{document}"
        );
        assert!(!document.contains("REF**"));
        let restored = parse_footprint(&document).expect("footprint reparses").footprint;
        assert_eq!(restored.reference_designator, "R7");
        assert!(
            restored
                .graphics
                .iter()
                .any(|graphic| matches!(graphic.kind, pcb::BoardGraphicKind::Line { .. }))
        );

        let board_source = format!(
            "(kicad_pcb (version 20240108) (generator \"pcbnew\")\n  (layers\n    (0 \"F.Cu\" signal)\n    (31 \"B.Cu\" signal)\n    (37 \"F.SilkS\" user)\n  )\n  {MOD}\n)"
        );
        let mut board = parse_pcb(&board_source).expect("board parses").design;
        board.footprints[0].reference_designator = "R8".to_string();
        let document = write_pcb(&board).expect("board writes");
        assert!(
            document.contains("(property \"Reference\" \"R8\" (at 0 -2 0) (layer \"F.SilkS\"))"),
            "{document}"
        );
        assert!(!document.contains("REF**"));
        let restored = parse_pcb(&document).expect("board reparses").design;
        assert_eq!(restored.footprints[0].reference_designator, "R8");
        assert!(
            restored.footprints[0]
                .graphics
                .iter()
                .any(|graphic| matches!(graphic.kind, pcb::BoardGraphicKind::Line { .. }))
        );
    }

    #[test]
    fn rewritten_value_survives_footprint_and_board_round_trips() {
        const MOD: &str = r#"(footprint "R_0603" (version 20240108) (generator pcbnew)
          (layer "F.Cu")
          (property "Reference" "R1" (at 0 -2 0) (layer "F.SilkS"))
          (property "Value" "10k" (at 0 2 0) (layer "F.Fab"))
          (fp_text value "10k" (at 0 2 0) (layer "F.Fab") hide)
          (pad "1" smd rect (at 0 0 0) (size 1 1) (layers "F.Cu"))
        )"#;
        let mut footprint = parse_footprint(MOD).expect("footprint parses").footprint;
        assert_eq!(footprint.value, "10k");
        footprint.value = "22k".to_string();
        let document = write_footprint(&footprint).expect("footprint writes");
        assert!(
            document.contains("(property \"Value\" \"22k\" (at 0 2 0) (layer \"F.Fab\"))"),
            "{document}"
        );
        assert!(document.contains("(fp_text value \"22k\""), "{document}");
        assert!(!document.contains("\"10k\""), "{document}");
        let restored = parse_footprint(&document).expect("footprint reparses").footprint;
        assert_eq!(restored.value, "22k");

        let legacy = r#"(footprint "R_0603" (version 20240108) (generator pcbnew)
          (layer "F.Cu")
          (fp_text value "4.7k" (at 0 2 0) (layer "F.Fab"))
          (pad "1" smd rect (at 0 0 0) (size 1 1) (layers "F.Cu"))
        )"#;
        let parsed = parse_footprint(legacy).expect("legacy fp_text value parses").footprint;
        assert_eq!(parsed.value, "4.7k");
        let rewritten = write_footprint(&parsed).expect("legacy footprint writes");
        assert_eq!(rewritten.matches("(fp_text value").count(), 1, "{rewritten}");

        let board_source = format!(
            "(kicad_pcb (version 20240108) (generator \"pcbnew\")\n  (layers\n    (0 \"F.Cu\" signal)\n    (31 \"B.Cu\" signal)\n    (37 \"F.SilkS\" user)\n  )\n  {MOD}\n)"
        );
        let mut board = parse_pcb(&board_source).expect("board parses").design;
        board.footprints[0].value = "33k".to_string();
        let document = write_pcb(&board).expect("board writes");
        assert!(document.contains("(property \"Value\" \"33k\""), "{document}");
        assert!(!document.contains("\"10k\""), "{document}");
        let restored = parse_pcb(&document).expect("board reparses").design;
        assert_eq!(restored.footprints[0].value, "33k");
    }

    #[test]
    fn footprint_graphics_and_field_text_round_trip() {
        const MOD: &str = r#"(footprint "R_0603" (version 20240108) (generator pcbnew)
          (layer "F.Cu")
          (property "Reference" "R1" (at 0 -2 90) (layer "F.SilkS") (effects (font (size 1.5 1.5))))
          (property "Value" "10k" (at 0 2 0) (layer "F.Fab") (effects (font (size 1.27 1.27)) hide))
          (fp_line (start -1 0) (end 1 0) (stroke (width 0.1) (type solid)) (layer "F.SilkS"))
          (fp_circle (center 0 0) (end 0.5 0) (stroke (width 0.15) (type solid)) (layer "F.SilkS"))
          (pad "1" smd rect (at 0 0 0) (size 1 1) (layers "F.Cu"))
        )"#;
        let footprint = parse_footprint(MOD).expect("footprint parses").footprint;
        assert_eq!(footprint.graphics.len(), 2);
        assert!(footprint.preserved.iter().all(|node| !node.head.starts_with("fp_")));
        let reference = footprint.reference_text.as_ref().expect("reference text");
        assert_eq!(reference.position, core::Point::new(0.0, -2.0));
        assert_eq!(reference.rotation, 90.0);
        assert_eq!(reference.size, 1.5);
        assert_eq!(reference.layer, 37);
        assert!(!reference.hidden);
        let value = footprint.value_text.as_ref().expect("value text");
        assert_eq!(value.layer, 49);
        assert!(value.hidden);

        let document = write_footprint(&footprint).expect("footprint writes");
        assert_eq!(document.matches("(fp_line").count(), 1, "{document}");
        assert_eq!(document.matches("(fp_circle").count(), 1, "{document}");
        assert!(
            document.contains("(property \"Reference\" \"R1\" (at 0 -2 90) (layer \"F.SilkS\")"),
            "{document}"
        );
        let restored = parse_footprint(&document).expect("footprint reparses").footprint;
        assert_eq!(restored.graphics.len(), 2);
        assert_eq!(restored.reference_text, footprint.reference_text);
        assert_eq!(restored.value_text, footprint.value_text);
    }

    #[test]
    fn footprint_user_text_and_outline_fields_are_parsed_for_rendering() {
        const MOD: &str = r#"(footprint "R_0603" (version 20260101) (generator pcbnew)
          (layer "F.Cu")
          (at 10 20 90)
          (property "Reference" "R7" (at 0 -2 0) (layer "F.SilkS")
            (effects (font (face "Mono") (size 1.5 1.5) (thickness 0.2)))
            (render_cache "R7" 0 (polygon (pts (xy 9 18) (xy 11 18) (xy 11 20)))))
          (fp_text user "${REFERENCE}" (at 1 2 0) (layer "F.Fab") (uuid "00000000-0000-0000-0000-000000000123")
            (effects (font (size 1 1) (thickness 0.15)))
            (render_cache "R7" 0 (polygon (pts (xy 11 21) (xy 12 21) (xy 12 22)))))
          (fp_text user "hidden" (at 0 0 0) (layer "F.SilkS") hide)
          (pad "1" smd rect (at 0 0 0) (size 1 1) (layers "F.Cu"))
        )"#;
        let footprint = parse_footprint(MOD).expect("footprint parses").footprint;
        let reference = footprint.reference_text.as_ref().expect("reference text");
        assert_eq!(reference.size, 1.5);
        assert_eq!(reference.thickness, 0.2);
        assert_eq!(reference.text_polygons.len(), 1);
        let close = |point: core::Point, x: f64, y: f64| {
            (point.x - x).abs() < 1e-9 && (point.y - y).abs() < 1e-9
        };
        assert!(close(reference.text_polygons[0][0], 2.0, -1.0));
        assert!(close(reference.text_polygons[0][2], 0.0, 1.0));

        assert_eq!(footprint.graphics.len(), 1, "hidden user text stays out of graphics");
        let user = &footprint.graphics[0];
        match &user.kind {
            pcb::BoardGraphicKind::Text { text, position, rotation } => {
                assert_eq!(text, "R7");
                assert_eq!(*position, core::Point::new(1.0, 2.0));
                assert_eq!(*rotation, 0.0);
            }
            other => panic!("expected user text, got {other:?}"),
        }
        assert_eq!(user.layer, 49);
        assert_eq!(user.text_size, 1.0);
        assert_eq!(user.width, 0.15);
        assert_eq!(user.text_polygons.len(), 1);
        assert!(close(user.text_polygons[0][0], -1.0, 1.0));
        assert!(close(user.text_polygons[0][2], -2.0, 2.0));

        let document = write_footprint(&footprint).expect("footprint writes");
        assert_eq!(document.matches("(fp_text user").count(), 2, "{document}");
        assert!(document.contains("(render_cache \"R7\""), "{document}");
        let restored = parse_footprint(&document).expect("footprint reparses").footprint;
        assert_eq!(restored.graphics.len(), 1);
        assert!(
            restored.reference_text.as_ref().is_some_and(|text| !text.text_polygons.is_empty())
        );
    }
}
