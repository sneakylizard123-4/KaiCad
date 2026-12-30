//! Vector plotting of the active schematic sheet to SVG and PDF.
//!
//! The plotter works without a window or display server. It reads the same
//! schematic model the canvas draws and emits a shared scene of lines, shapes
//! and text in page millimetres. SVG and PDF are serialized from that scene.

use std::fmt::Write as _;

use core::component::Component;
use core::geometry::{Point, Point as CorePoint};
use core::sheet::{LabelType, SheetGraphic};
use core::symbol::SymbolGraphic;
use uuid::Uuid;

use crate::schematic::{
    COMPONENT_HEIGHT, COMPONENT_WIDTH, SchematicDocument, arc_polyline, resolve_schematic_symbol,
    symbol_graphic_applies, symbol_pin_applies,
};

const WIRE_COLOR: [u8; 3] = [0, 132, 0];
const BUS_COLOR: [u8; 3] = [0, 0, 132];
const OUTLINE_COLOR: [u8; 3] = [132, 0, 0];
const SHEET_COLOR: [u8; 3] = [132, 0, 0];
const NOTE_COLOR: [u8; 3] = [0, 0, 132];
const LABEL_COLOR: [u8; 3] = [0, 0, 0];
const BODY_FILL: [u8; 3] = [255, 255, 194];
const FILL_TINT: [u8; 3] = [225, 225, 245];
const DASH_COLOR: [u8; 3] = [128, 128, 128];
const WIRE_WIDTH_MM: f64 = 0.1524;
const BUS_WIDTH_MM: f64 = 0.4064;
const PIN_WIDTH_MM: f64 = 0.1524;
const NOTE_WIDTH_MM: f64 = 0.1524;
const FRAME_WIDTH_MM: f64 = 0.15;

/// Supported vector plot formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlotFormat {
    Svg,
    Pdf,
    PostScript,
    Hpgl,
}

impl PlotFormat {
    pub(crate) const ALL: [Self; 4] = [Self::Svg, Self::Pdf, Self::PostScript, Self::Hpgl];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Svg => "SVG",
            Self::Pdf => "PDF",
            Self::PostScript => "PostScript",
            Self::Hpgl => "HPGL",
        }
    }

    pub(crate) const fn extension(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Pdf => "pdf",
            Self::PostScript => "ps",
            Self::Hpgl => "hpgl",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Horizontal {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Vertical {
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone)]
enum PlotItem {
    Line {
        a: (f64, f64),
        b: (f64, f64),
        width: f64,
        color: [u8; 3],
        dash: bool,
    },
    Polyline {
        points: Vec<(f64, f64)>,
        width: f64,
        color: [u8; 3],
        dash: bool,
        fill: Option<[u8; 3]>,
    },
    Rect {
        min: (f64, f64),
        max: (f64, f64),
        width: f64,
        color: [u8; 3],
        fill: Option<[u8; 3]>,
        dash: bool,
    },
    Circle {
        center: (f64, f64),
        radius: f64,
        width: f64,
        color: [u8; 3],
        fill: Option<[u8; 3]>,
    },
    Text {
        position: (f64, f64),
        text: String,
        size: f64,
        color: [u8; 3],
        angle: f64,
        horizontal: Horizontal,
        vertical: Vertical,
        italic: bool,
        bold: bool,
    },
    /// Embedded PNG image; only SVG can embed the bitmap bytes.
    Image {
        position: (f64, f64),
        size: (f64, f64),
        rotation: f64,
        data: String,
    },
}

#[derive(Debug, Clone)]
struct PlotScene {
    width: f64,
    height: f64,
    items: Vec<PlotItem>,
}

impl PlotScene {
    fn new(width: f64, height: f64) -> Self {
        Self { width, height, items: Vec::new() }
    }

    fn line(&mut self, a: (f64, f64), b: (f64, f64), width: f64, color: [u8; 3], dash: bool) {
        self.items.push(PlotItem::Line { a, b, width, color, dash });
    }

    fn polyline(
        &mut self,
        points: Vec<(f64, f64)>,
        width: f64,
        color: [u8; 3],
        dash: bool,
        fill: Option<[u8; 3]>,
    ) {
        if points.len() < 2 {
            return;
        }
        self.items.push(PlotItem::Polyline { points, width, color, dash, fill });
    }

    fn rect(
        &mut self,
        a: (f64, f64),
        b: (f64, f64),
        width: f64,
        color: [u8; 3],
        fill: Option<[u8; 3]>,
        dash: bool,
    ) {
        self.items.push(PlotItem::Rect {
            min: (a.0.min(b.0), a.1.min(b.1)),
            max: (a.0.max(b.0), a.1.max(b.1)),
            width,
            color,
            fill,
            dash,
        });
    }

    fn circle(
        &mut self,
        center: (f64, f64),
        radius: f64,
        width: f64,
        color: [u8; 3],
        fill: Option<[u8; 3]>,
    ) {
        if radius <= 0.0 {
            return;
        }
        self.items.push(PlotItem::Circle { center, radius, width, color, fill });
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        position: (f64, f64),
        text: impl Into<String>,
        size: f64,
        color: [u8; 3],
        angle: f64,
        horizontal: Horizontal,
        vertical: Vertical,
    ) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        self.items.push(PlotItem::Text {
            position,
            text,
            size,
            color,
            angle,
            horizontal,
            vertical,
            italic: false,
            bold: false,
        });
    }
}

fn pt(point: Point) -> (f64, f64) {
    (point.x, point.y)
}

fn mapped(point: Point) -> (f64, f64) {
    (point.x, point.y)
}

fn arc_points(start: CorePoint, mid: CorePoint, end: CorePoint) -> Vec<(f64, f64)> {
    arc_polyline(start, mid, end).into_iter().map(pt).collect()
}

fn bezier_points(points: &[Point]) -> Vec<(f64, f64)> {
    if points.len() != 4 {
        return points.iter().map(|point| pt(*point)).collect();
    }
    (0..=32)
        .map(|index| {
            let t = index as f64 / 32.0;
            let one_minus = 1.0 - t;
            let weights = [
                one_minus * one_minus * one_minus,
                3.0 * one_minus * one_minus * t,
                3.0 * one_minus * t * t,
                t * t * t,
            ];
            let mut x = 0.0;
            let mut y = 0.0;
            for (control, weight) in points.iter().zip(weights) {
                x += control.x * weight;
                y += control.y * weight;
            }
            (x, y)
        })
        .collect()
}

/// Build the vector scene for the active sheet of `document`.
fn build_scene(document: &SchematicDocument) -> PlotScene {
    build_scene_for(document, document.active_sheet_id())
}

fn build_scene_for(document: &SchematicDocument, sheet_id: Option<Uuid>) -> PlotScene {
    let (page_width, page_height) = document.page_size_mm();
    let mut scene = PlotScene::new(page_width, page_height);
    let data = document.data();
    let Some(active_sheet_id) = sheet_id else {
        draw_frame(&mut scene);
        return scene;
    };
    draw_frame(&mut scene);
    let title_block = document.title_block();
    if !title_block.title.is_empty() {
        scene.text(
            (page_width - 120.0, page_height - 12.0),
            title_block.title.clone(),
            2.0,
            OUTLINE_COLOR,
            0.0,
            Horizontal::Left,
            Vertical::Middle,
        );
    }

    // Child sheet symbols placed on the active sheet.
    for sheet in data
        .sheets
        .iter()
        .filter(|sheet| sheet.parent.is_some() && sheet.parent == Some(active_sheet_id))
    {
        let width = sheet.size.x.max(10.0);
        let height = sheet.size.y.max(7.5);
        let top_left = (sheet.position.x, sheet.position.y);
        let bottom_right = (sheet.position.x + width, sheet.position.y + height);
        scene.rect(top_left, bottom_right, FRAME_WIDTH_MM, SHEET_COLOR, Some(FILL_TINT), false);
        scene.text(
            (sheet.position.x + 0.8, sheet.position.y + 1.4),
            sheet.name.clone(),
            1.27,
            LABEL_COLOR,
            0.0,
            Horizontal::Left,
            Vertical::Middle,
        );
        if !sheet.file_name.is_empty() {
            scene.text(
                (sheet.position.x + 0.8, sheet.position.y + height - 1.0),
                sheet.file_name.clone(),
                1.27,
                LABEL_COLOR,
                0.0,
                Horizontal::Left,
                Vertical::Middle,
            );
        }
        for pin in &sheet.pins {
            let print = 2.54_f64.min(width.min(height) / 2.0);
            let radians = pin.rotation.to_radians();
            let outward = (radians.cos(), -radians.sin());
            let inward = (-outward.0, -outward.1);
            let perpendicular = (-outward.1, outward.0);
            let size = pin.font_size.max(0.1);
            let half = size / 2.0;
            let at = |along_in: f64, along_perp: f64| {
                (
                    pin.position.x + inward.0 * along_in + perpendicular.0 * along_perp,
                    pin.position.y + inward.1 * along_in + perpendicular.1 * along_perp,
                )
            };
            let _ = print;
            let points = match pin.electrical_type {
                core::symbol::PinType::Input => {
                    vec![
                        at(size, 0.0),
                        at(half, half),
                        at(0.0, half),
                        at(0.0, -half),
                        at(half, -half),
                    ]
                }
                core::symbol::PinType::Output => {
                    vec![
                        at(0.0, 0.0),
                        at(half, half),
                        at(size, half),
                        at(size, -half),
                        at(half, -half),
                    ]
                }
                core::symbol::PinType::Bidirectional | core::symbol::PinType::TriState => {
                    vec![at(0.0, 0.0), at(half, half), at(size, 0.0), at(half, -half)]
                }
                _ => vec![at(0.0, -half), at(0.0, half), at(size, half), at(size, -half)],
            };
            let mut closed = points;
            closed.push(closed[0]);
            scene.polyline(closed, PIN_WIDTH_MM, SHEET_COLOR, false, None);
            let label_position = at(size + 0.7, 0.0);
            let horizontal = if pin.justify_left {
                Horizontal::Left
            } else if pin.justify_right {
                Horizontal::Right
            } else {
                Horizontal::Center
            };
            let angle = if (pin.rotation - 90.0).abs() < 0.5 || (pin.rotation - 270.0).abs() < 0.5 {
                -90.0
            } else {
                0.0
            };
            scene.text(
                label_position,
                pin.name.clone(),
                size,
                SHEET_COLOR,
                angle,
                horizontal,
                Vertical::Middle,
            );
        }
    }

    // Components placed on the active sheet.
    for component in &data.components {
        if document.sheet_of_component(component.id) != Some(active_sheet_id) {
            continue;
        }
        draw_component(&mut scene, data, component);
    }

    let Some(active_sheet) = data.sheets.iter().find(|sheet| sheet.id == active_sheet_id) else {
        return scene;
    };

    for graphic in &active_sheet.graphics {
        draw_sheet_graphic(&mut scene, graphic);
    }
    if document.show_directive_labels() {
        for label in &active_sheet.directive_labels {
            let length = label.length.max(0.0);
            let anchor = pt(label.position);
            let end = (label.position.x + length, label.position.y);
            scene.line(anchor, end, 0.15, NOTE_COLOR, false);
            scene.circle(anchor, 0.6, 0.15, NOTE_COLOR, None);
            let mut lines: Vec<String> = Vec::new();
            if !label.text.is_empty() {
                lines.push(label.text.clone());
            }
            for field in &label.fields {
                if !field.value.trim().is_empty() {
                    lines.push(format!("{}: {}", field.name, field.value));
                }
            }
            for (index, text) in lines.iter().enumerate() {
                scene.text(
                    (end.0 + 0.8, end.1 + 0.5 + index as f64 * label.font_size * 1.3),
                    text.clone(),
                    label.font_size,
                    NOTE_COLOR,
                    0.0,
                    Horizontal::Left,
                    Vertical::Middle,
                );
            }
        }
    }
    for area in &active_sheet.rule_areas {
        if !document.show_directive_labels() && area.is_directive_label_only() {
            continue;
        }
        let mut points: Vec<(f64, f64)> = area.points.iter().map(|point| pt(*point)).collect();
        if points.len() >= 3 && points.first() != points.last() {
            points.push(points[0]);
        }
        let width = if area.width > 0.0 { area.width } else { 0.15 };
        let fill = if area.fill { Some(FILL_TINT) } else { None };
        scene.polyline(points.clone(), width, DASH_COLOR, true, fill);
        let _ = &mut points;
    }
    for bus in &active_sheet.buses {
        let points: Vec<(f64, f64)> = bus.points.iter().map(|point| pt(*point)).collect();
        scene.polyline(points, BUS_WIDTH_MM, BUS_COLOR, false, None);
    }
    for entry in &active_sheet.bus_entries {
        let end = entry.end();
        scene.line(pt(entry.position), pt(end), WIRE_WIDTH_MM, BUS_COLOR, false);
    }
    for wire in &active_sheet.wires {
        let points: Vec<(f64, f64)> = wire.points.iter().map(|point| pt(*point)).collect();
        scene.polyline(points, WIRE_WIDTH_MM, WIRE_COLOR, false, None);
    }
    for junction in &active_sheet.junctions {
        scene.circle(pt(junction.position), 0.45, 0.0, WIRE_COLOR, Some(WIRE_COLOR));
    }
    for no_connect in &active_sheet.no_connects {
        let (x, y) = pt(no_connect.position);
        let half = 0.635;
        scene.line((x - half, y - half), (x + half, y + half), 0.15, BUS_COLOR, false);
        scene.line((x - half, y + half), (x + half, y - half), 0.15, BUS_COLOR, false);
    }
    for label in &active_sheet.labels {
        let color = match label.label_type {
            LabelType::Local => LABEL_COLOR,
            LabelType::Global | LabelType::Power => OUTLINE_COLOR,
            LabelType::Hierarchical => SHEET_COLOR,
        };
        let center = (label.position.x, label.position.y);
        scene.circle(center, 0.35, 0.0, color, Some(color));
        scene.text(
            (center.0 + 0.8, center.1 - 0.9),
            label.name.clone(),
            1.27,
            color,
            0.0,
            Horizontal::Left,
            Vertical::Bottom,
        );
    }
    scene
}

fn draw_frame(scene: &mut PlotScene) {
    let w = scene.width;
    let h = scene.height;
    scene.rect((10.0, 10.0), (w - 10.0, h - 10.0), FRAME_WIDTH_MM, OUTLINE_COLOR, None, false);
    // Minimal KiCad-style title block in the lower right corner.
    let left = w - 110.0;
    let top = h - 32.0;
    scene.rect((left, top), (w - 10.0, h - 10.0), FRAME_WIDTH_MM, OUTLINE_COLOR, None, false);
    for y in [top + 8.0, top + 16.0, top + 24.0] {
        scene.line((left, y), (w - 10.0, y), FRAME_WIDTH_MM, OUTLINE_COLOR, false);
    }
}

fn draw_component(
    scene: &mut PlotScene,
    data: &core::project::SchematicData,
    component: &Component,
) {
    if let Some(symbol) = resolve_schematic_symbol(data, component) {
        for graphic in &symbol.graphics {
            if !symbol_graphic_applies(graphic.style(), component) {
                continue;
            }
            match graphic {
                SymbolGraphic::Rectangle { start, end, style } => {
                    let (Some(a), Some(b)) = (
                        component.placement.transform_library_point(*start),
                        component.placement.transform_library_point(*end),
                    ) else {
                        continue;
                    };
                    let fill = match style.fill {
                        core::symbol::SymbolFill::Background => Some(BODY_FILL),
                        core::symbol::SymbolFill::Outline => Some(FILL_TINT),
                        core::symbol::SymbolFill::None => None,
                    };
                    scene.rect(
                        mapped(a),
                        mapped(b),
                        style.stroke_width.max(0.1),
                        OUTLINE_COLOR,
                        fill,
                        false,
                    );
                }
                SymbolGraphic::Polyline { points, style } => {
                    let mapped_points: Vec<(f64, f64)> = points
                        .iter()
                        .filter_map(|p| component.placement.transform_library_point(*p))
                        .map(mapped)
                        .collect();
                    let fill = match style.fill {
                        core::symbol::SymbolFill::Background => Some(BODY_FILL),
                        core::symbol::SymbolFill::Outline => Some(FILL_TINT),
                        core::symbol::SymbolFill::None => None,
                    };
                    scene.polyline(
                        mapped_points,
                        style.stroke_width.max(0.1),
                        OUTLINE_COLOR,
                        false,
                        fill,
                    );
                }
                SymbolGraphic::Circle { center, radius, style } => {
                    let Some(center) = component.placement.transform_library_point(*center) else {
                        continue;
                    };
                    let fill = match style.fill {
                        core::symbol::SymbolFill::Background => Some(BODY_FILL),
                        core::symbol::SymbolFill::Outline => Some(FILL_TINT),
                        core::symbol::SymbolFill::None => None,
                    };
                    scene.circle(
                        mapped(center),
                        radius.abs(),
                        style.stroke_width.max(0.1),
                        OUTLINE_COLOR,
                        fill,
                    );
                }
                SymbolGraphic::Arc { start, mid, end, style } => {
                    let (Some(start), Some(mid), Some(end)) = (
                        component.placement.transform_library_point(*start),
                        component.placement.transform_library_point(*mid),
                        component.placement.transform_library_point(*end),
                    ) else {
                        continue;
                    };
                    let fill = match style.fill {
                        core::symbol::SymbolFill::Background => Some(BODY_FILL),
                        core::symbol::SymbolFill::Outline => Some(FILL_TINT),
                        core::symbol::SymbolFill::None => None,
                    };
                    scene.polyline(
                        arc_points(start, mid, end),
                        style.stroke_width.max(0.1),
                        OUTLINE_COLOR,
                        false,
                        fill,
                    );
                }
                SymbolGraphic::Text {
                    text,
                    position,
                    rotation,
                    font_size,
                    justify_left,
                    justify_right,
                    justify_top,
                    justify_bottom,
                    hidden,
                    ..
                } => {
                    if *hidden || text.is_empty() {
                        continue;
                    }
                    let Some(anchor_lib) = component.placement.transform_library_point(*position)
                    else {
                        continue;
                    };
                    let radians = rotation.to_radians();
                    let axis_lib =
                        Point::new(position.x + radians.cos(), position.y + radians.sin());
                    let Some(axis_lib) = component.placement.transform_library_point(axis_lib)
                    else {
                        continue;
                    };
                    let angle =
                        (axis_lib.y - anchor_lib.y).atan2(axis_lib.x - anchor_lib.x).to_degrees();
                    let horizontal = if *justify_left {
                        Horizontal::Left
                    } else if *justify_right {
                        Horizontal::Right
                    } else {
                        Horizontal::Center
                    };
                    let vertical = if *justify_top {
                        Vertical::Top
                    } else if *justify_bottom {
                        Vertical::Bottom
                    } else {
                        Vertical::Middle
                    };
                    scene.text(
                        mapped(anchor_lib),
                        text.clone(),
                        *font_size,
                        OUTLINE_COLOR,
                        angle,
                        horizontal,
                        vertical,
                    );
                }
            }
        }
        for pin in &symbol.pins {
            if !symbol_pin_applies(pin, component) || !pin.visible {
                continue;
            }
            let (Some(root), Some(connection)) =
                (component.placement.pin_root(pin), component.placement.pin_connection(pin))
            else {
                continue;
            };
            scene.line(mapped(connection), mapped(root), PIN_WIDTH_MM, OUTLINE_COLOR, false);
            if symbol.pin_numbers_visible && !pin.number.is_empty() {
                let mid = Point::new((connection.x + root.x) / 2.0, (connection.y + root.y) / 2.0);
                scene.text(
                    (mid.x, mid.y - 1.0),
                    pin.number.clone(),
                    1.0,
                    OUTLINE_COLOR,
                    0.0,
                    Horizontal::Center,
                    Vertical::Bottom,
                );
            }
            if symbol.pin_names_visible && !pin.name.is_empty() && pin.name != "~" {
                let dx = root.x - connection.x;
                let dy = root.y - connection.y;
                let length = (dx * dx + dy * dy).sqrt();
                if length > 1e-6 {
                    let offset = symbol.pin_name_offset + 0.8;
                    let name_position =
                        Point::new(root.x + dx / length * offset, root.y + dy / length * offset);
                    scene.text(
                        mapped(name_position),
                        pin.name.clone(),
                        1.27,
                        OUTLINE_COLOR,
                        0.0,
                        Horizontal::Center,
                        Vertical::Middle,
                    );
                }
            }
        }

        // Placed fields: Reference, Value and visible custom fields.
        for property in &component.properties {
            let placement =
                component.property_placements.iter().find(|item| item.name == property.name);
            let is_reference = property.name == "Reference";
            let is_value = property.name == "Value";
            if !is_reference && !is_value && property.value.is_empty() {
                continue;
            }
            let text_value = if is_reference {
                component.reference_designator.clone()
            } else {
                property.value.clone()
            };
            if let Some(placement) = placement {
                if !placement.visible {
                    continue;
                }
                let text = if placement.show_name {
                    format!("{}: {text_value}", property.name)
                } else {
                    text_value
                };
                let angle = crate::app::effective_property_rotation(
                    &component.placement,
                    placement.rotation,
                );
                let horizontal = if placement.justify_left {
                    Horizontal::Left
                } else if placement.justify_right {
                    Horizontal::Right
                } else {
                    Horizontal::Center
                };
                let vertical = if placement.justify_top {
                    Vertical::Top
                } else if placement.justify_bottom {
                    Vertical::Bottom
                } else {
                    Vertical::Middle
                };
                scene.items.push(PlotItem::Text {
                    position: pt(placement.position),
                    text,
                    size: placement.font_size,
                    color: OUTLINE_COLOR,
                    angle,
                    horizontal,
                    vertical,
                    italic: placement.italic,
                    bold: placement.bold,
                });
            } else if is_reference || is_value {
                let center = component.placement.position;
                let y = if is_reference {
                    center.y - COMPONENT_HEIGHT / 2.0 - 1.0
                } else {
                    center.y + COMPONENT_HEIGHT / 2.0 + 1.0
                };
                scene.text(
                    (center.x, y),
                    text_value,
                    1.27,
                    OUTLINE_COLOR,
                    0.0,
                    Horizontal::Center,
                    if is_reference { Vertical::Bottom } else { Vertical::Top },
                );
            }
        }
    } else {
        // Unresolved symbol: placeholder body with reference, value and link.
        let center = component.placement.position;
        let top_left = (center.x - COMPONENT_WIDTH / 2.0, center.y - COMPONENT_HEIGHT / 2.0);
        let bottom_right = (center.x + COMPONENT_WIDTH / 2.0, center.y + COMPONENT_HEIGHT / 2.0);
        scene.rect(top_left, bottom_right, FRAME_WIDTH_MM, OUTLINE_COLOR, Some(BODY_FILL), false);
        scene.text(
            (center.x, center.y - COMPONENT_HEIGHT / 2.0 + 1.0),
            component.reference_designator.clone(),
            1.27,
            OUTLINE_COLOR,
            0.0,
            Horizontal::Center,
            Vertical::Middle,
        );
        if let Some(value) = component.properties.iter().find(|p| p.name == "Value") {
            scene.text(
                (center.x, center.y + COMPONENT_HEIGHT / 2.0 - 1.0),
                value.value.clone(),
                1.27,
                OUTLINE_COLOR,
                0.0,
                Horizontal::Center,
                Vertical::Middle,
            );
        }
        scene.text(
            (center.x, center.y),
            component.library_id.clone(),
            0.9,
            OUTLINE_COLOR,
            0.0,
            Horizontal::Center,
            Vertical::Middle,
        );
    }
}

fn draw_sheet_graphic(scene: &mut PlotScene, graphic: &SheetGraphic) {
    let width = |value: f64| if value > 0.0 { value } else { NOTE_WIDTH_MM };
    match graphic {
        SheetGraphic::Polyline { points, width: stroke_width, fill, .. } => {
            let points: Vec<(f64, f64)> = points.iter().map(|point| pt(*point)).collect();
            let fill = if *fill { Some(FILL_TINT) } else { None };
            scene.polyline(points, width(*stroke_width), NOTE_COLOR, false, fill);
        }
        SheetGraphic::Bezier { points, width: stroke_width, fill, .. } => {
            let fill = if *fill { Some(FILL_TINT) } else { None };
            scene.polyline(bezier_points(points), width(*stroke_width), NOTE_COLOR, false, fill);
        }
        SheetGraphic::Rectangle { start, end, width: stroke_width, fill, .. } => {
            let fill = if *fill { Some(FILL_TINT) } else { None };
            scene.rect(pt(*start), pt(*end), width(*stroke_width), NOTE_COLOR, fill, false);
        }
        SheetGraphic::Circle { center, radius, width: stroke_width, fill, .. } => {
            let fill = if *fill { Some(FILL_TINT) } else { None };
            scene.circle(pt(*center), *radius, width(*stroke_width), NOTE_COLOR, fill);
        }
        SheetGraphic::Arc { start, mid, end, width: stroke_width, .. } => {
            scene.polyline(
                arc_points(*start, *mid, *end),
                width(*stroke_width),
                NOTE_COLOR,
                false,
                None,
            );
        }
        SheetGraphic::Text { text, position, rotation, font_size, .. } => {
            scene.text(
                pt(*position),
                text.clone(),
                *font_size,
                NOTE_COLOR,
                -rotation,
                Horizontal::Left,
                Vertical::Bottom,
            );
        }
        SheetGraphic::TextBox {
            text,
            position,
            size,
            rotation,
            font_size,
            width: stroke_width,
            fill,
            ..
        } => {
            let fill_color = if *fill { Some(FILL_TINT) } else { None };
            scene.rect(
                pt(*position),
                (position.x + size.x, position.y + size.y),
                width(*stroke_width),
                NOTE_COLOR,
                fill_color,
                false,
            );
            let angle = -rotation;
            scene.text(
                (position.x + 0.8, position.y + 0.8),
                text.clone(),
                *font_size,
                NOTE_COLOR,
                angle,
                Horizontal::Left,
                Vertical::Top,
            );
        }
        SheetGraphic::Image { position, scale, rotation, data, .. } => {
            let (pixel_width, pixel_height) = png_dimensions(data).unwrap_or((0, 0));
            if pixel_width > 0 && pixel_height > 0 {
                let width_mm = pixel_width as f64 * 25.4 / 300.0 * scale.max(0.01);
                let height_mm = pixel_height as f64 * 25.4 / 300.0 * scale.max(0.01);
                scene.items.push(PlotItem::Image {
                    position: pt(*position),
                    size: (width_mm, height_mm),
                    rotation: *rotation,
                    data: data.clone(),
                });
            }
        }
        SheetGraphic::Table {
            position,
            column_widths,
            row_heights,
            cells,
            border_external,
            border_header,
            separator_rows,
            separator_cols,
            border_width,
            separator_width,
            ..
        } => {
            let total_width: f64 = column_widths.iter().sum();
            let total_height: f64 = row_heights.iter().sum();
            let outer_width = width(*border_width);
            if *border_external {
                scene.rect(
                    pt(*position),
                    (position.x + total_width, position.y + total_height),
                    outer_width,
                    NOTE_COLOR,
                    None,
                    false,
                );
            }
            let separator = width(*separator_width);
            if *separator_cols {
                let mut x = position.x;
                for (index, column_width) in column_widths.iter().enumerate() {
                    if index > 0 {
                        scene.line(
                            (x, position.y),
                            (x, position.y + total_height),
                            separator,
                            NOTE_COLOR,
                            false,
                        );
                    }
                    x += column_width;
                }
            }
            let columns = column_widths.len().max(1);
            let mut y = position.y;
            for (row, row_height) in row_heights.iter().enumerate() {
                if row > 0 && *separator_rows {
                    scene.line(
                        (position.x, y),
                        (position.x + total_width, y),
                        separator,
                        NOTE_COLOR,
                        false,
                    );
                }
                if row == 1 && *border_header {
                    scene.line(
                        (position.x, y),
                        (position.x + total_width, y),
                        outer_width,
                        NOTE_COLOR,
                        false,
                    );
                }
                let mut x = position.x;
                for column in 0..columns {
                    if let Some(cell) = cells.get(row * columns + column)
                        && !cell.text.is_empty()
                    {
                        scene.text(
                            (x + 0.6, y + 0.6),
                            cell.text.clone(),
                            cell.font_size,
                            NOTE_COLOR,
                            -cell.rotation,
                            Horizontal::Left,
                            Vertical::Top,
                        );
                    }
                    x += column_widths.get(column).copied().unwrap_or(0.0);
                }
                y += row_height;
            }
        }
    }
}

/// Read PNG pixel dimensions from the IHDR chunk.
fn png_dimensions(base64_data: &str) -> Option<(u32, u32)> {
    let bytes = decode_base64(base64_data)?;
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((width, height))
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut values = Vec::new();
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        values.push(value);
    }
    let mut output = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        if chunk.len() < 2 {
            break;
        }
        output.push((chunk[0] << 2) | (chunk[1] >> 4));
        if chunk.len() > 2 {
            output.push((chunk[1] << 4) | (chunk[2] >> 2));
        }
        if chunk.len() > 3 {
            output.push((chunk[2] << 6) | chunk[3]);
        }
    }
    Some(output)
}

fn hex_color(color: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn svg_anchor(horizontal: Horizontal) -> &'static str {
    match horizontal {
        Horizontal::Left => "start",
        Horizontal::Center => "middle",
        Horizontal::Right => "end",
    }
}

fn svg_baseline(vertical: Vertical) -> &'static str {
    match vertical {
        Vertical::Top => "text-before-edge",
        Vertical::Middle => "central",
        Vertical::Bottom => "text-after-edge",
    }
}

fn scene_to_svg(scene: &PlotScene) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{}mm\" height=\"{}mm\" viewBox=\"0 0 {} {}\">",
        scene.width, scene.height, scene.width, scene.height
    );
    let _ = writeln!(
        out,
        "<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" fill=\"#ffffff\"/>",
        scene.width, scene.height
    );
    for item in &scene.items {
        match item {
            PlotItem::Line { a, b, width, color, dash } => {
                let dash_attr = if *dash { " stroke-dasharray=\"1.0 0.6\"" } else { "" };
                let _ = writeln!(
                    out,
                    "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\"{}/>",
                    a.0,
                    a.1,
                    b.0,
                    b.1,
                    hex_color(*color),
                    width,
                    dash_attr
                );
            }
            PlotItem::Polyline { points, width, color, dash, fill } => {
                let points_attr =
                    points.iter().map(|(x, y)| format!("{x},{y}")).collect::<Vec<_>>().join(" ");
                let fill_attr = fill.map_or_else(|| "none".to_string(), hex_color);
                let dash_attr = if *dash { " stroke-dasharray=\"1.0 0.6\"" } else { "" };
                let _ = writeln!(
                    out,
                    "<polyline points=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\"{}/>",
                    points_attr,
                    fill_attr,
                    hex_color(*color),
                    width,
                    dash_attr
                );
            }
            PlotItem::Rect { min, max, width, color, fill, dash } => {
                let fill_attr = fill.map_or_else(|| "none".to_string(), hex_color);
                let dash_attr = if *dash { " stroke-dasharray=\"1.0 0.6\"" } else { "" };
                let _ = writeln!(
                    out,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{}\"{}/>",
                    min.0,
                    min.1,
                    max.0 - min.0,
                    max.1 - min.1,
                    fill_attr,
                    hex_color(*color),
                    width,
                    dash_attr
                );
            }
            PlotItem::Circle { center, radius, width, color, fill } => {
                let fill_attr = fill.map_or_else(|| "none".to_string(), hex_color);
                let _ = writeln!(
                    out,
                    "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{}\"/>",
                    center.0,
                    center.1,
                    radius,
                    fill_attr,
                    hex_color(*color),
                    width
                );
            }
            PlotItem::Text {
                position,
                text,
                size,
                color,
                angle,
                horizontal,
                vertical,
                italic,
                bold,
            } => {
                let font_style = match (*italic, *bold) {
                    (true, true) => " font-style=\"italic\" font-weight=\"bold\"",
                    (true, false) => " font-style=\"italic\"",
                    (false, true) => " font-weight=\"bold\"",
                    (false, false) => "",
                };
                let transform = if angle.abs() > 1e-6 {
                    format!(" transform=\"rotate({} {} {})\"", angle, position.0, position.1)
                } else {
                    String::new()
                };
                let _ = writeln!(
                    out,
                    "<text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"{}\" fill=\"{}\" text-anchor=\"{}\" dominant-baseline=\"{}\"{}{}>{}</text>",
                    position.0,
                    position.1,
                    size * 1.2,
                    hex_color(*color),
                    svg_anchor(*horizontal),
                    svg_baseline(*vertical),
                    font_style,
                    transform,
                    xml_escape(text)
                );
            }
            PlotItem::Image { position, size, rotation, data } => {
                let transform = if rotation.abs() > 1e-6 {
                    format!(" transform=\"rotate({} {} {})\"", -rotation, position.0, position.1)
                } else {
                    String::new()
                };
                let _ = writeln!(
                    out,
                    "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\"{} xlink:href=\"data:image/png;base64,{}\"/>",
                    position.0, position.1, size.0, size.1, transform, data
                );
            }
        }
    }
    out.push_str("</svg>\n");
    out
}

const MM_TO_PT: f64 = 72.0 / 25.4;

fn pdf_color(color: [u8; 3]) -> String {
    format!(
        "{:.4} {:.4} {:.4}",
        color[0] as f64 / 255.0,
        color[1] as f64 / 255.0,
        color[2] as f64 / 255.0
    )
}

fn pdf_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
        .chars()
        .map(|ch| if ch.is_ascii() { ch.to_string() } else { "?".to_string() })
        .collect()
}

fn pdf_position(scene: &PlotScene, x: f64, y: f64) -> (f64, f64) {
    (x * MM_TO_PT, (scene.height - y) * MM_TO_PT)
}

fn approx_text_width(text: &str, size_pt: f64) -> f64 {
    text.chars().count() as f64 * 0.52 * size_pt
}

fn scene_to_pdf(scene: &PlotScene) -> Vec<u8> {
    let mut content = String::new();
    let width_pt = scene.width * MM_TO_PT;
    let height_pt = scene.height * MM_TO_PT;
    for item in &scene.items {
        match item {
            PlotItem::Line { a, b, width, color, dash } => {
                let p1 = pdf_position(scene, a.0, a.1);
                let p2 = pdf_position(scene, b.0, b.1);
                let dash_op = if *dash { "[2 1] 0 d\n" } else { "[] 0 d\n" };
                let _ = writeln!(
                    content,
                    "{} {:.4} w {} {:.4} {:.4} m {:.4} {:.4} l S",
                    dash_op,
                    width * MM_TO_PT,
                    pdf_color(*color),
                    p1.0,
                    p1.1,
                    p2.0,
                    p2.1
                );
            }
            PlotItem::Polyline { points, width, color, dash, fill } => {
                if points.len() < 2 {
                    continue;
                }
                let first = pdf_position(scene, points[0].0, points[0].1);
                let dash_op = if *dash { "[2 1] 0 d\n" } else { "[] 0 d\n" };
                let _ = writeln!(
                    content,
                    "{} {} {:.4} w {:.4} {:.4} m",
                    dash_op,
                    pdf_color(*color),
                    width * MM_TO_PT,
                    first.0,
                    first.1
                );
                for point in points.iter().skip(1) {
                    let p = pdf_position(scene, point.0, point.1);
                    let _ = writeln!(content, "{:.4} {:.4} l", p.0, p.1);
                }
                if let Some(fill) = fill {
                    let _ = writeln!(content, "{} rg B", pdf_color(*fill));
                } else {
                    content.push_str("S\n");
                }
            }
            PlotItem::Rect { min, max, width, color, fill, dash } => {
                let lower_left = pdf_position(scene, min.0, max.1);
                let upper_right = pdf_position(scene, max.0, min.1);
                let dash_op = if *dash { "[2 1] 0 d\n" } else { "[] 0 d\n" };
                let _ = writeln!(
                    content,
                    "{} {} {:.4} w {:.4} {:.4} {:.4} {:.4} re",
                    dash_op,
                    pdf_color(*color),
                    width * MM_TO_PT,
                    lower_left.0,
                    lower_left.1,
                    upper_right.0 - lower_left.0,
                    upper_right.1 - lower_left.1
                );
                if let Some(fill) = fill {
                    let _ = writeln!(content, "{} rg B", pdf_color(*fill));
                } else {
                    content.push_str("S\n");
                }
            }
            PlotItem::Circle { center, radius, width, color, fill } => {
                let c = pdf_position(scene, center.0, center.1);
                let r = radius * MM_TO_PT;
                let k = 0.552_284_749_8 * r;
                let _ = writeln!(content, "[] 0 d {} {:.4} w", pdf_color(*color), width * MM_TO_PT);
                let _ = writeln!(content, "{:.4} {:.4} m", c.0 + r, c.1);
                let _ = writeln!(
                    content,
                    "{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} c",
                    c.0 + r,
                    c.1 + k,
                    c.0 + k,
                    c.1 + r,
                    c.0,
                    c.1 + r
                );
                let _ = writeln!(
                    content,
                    "{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} c",
                    c.0 - k,
                    c.1 + r,
                    c.0 - r,
                    c.1 + k,
                    c.0 - r,
                    c.1
                );
                let _ = writeln!(
                    content,
                    "{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} c",
                    c.0 - r,
                    c.1 - k,
                    c.0 - k,
                    c.1 - r,
                    c.0,
                    c.1 - r
                );
                let _ = writeln!(
                    content,
                    "{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} c",
                    c.0 + k,
                    c.1 - r,
                    c.0 + r,
                    c.1 - k,
                    c.0 + r,
                    c.1
                );
                if let Some(fill) = fill {
                    let _ = writeln!(content, "{} rg B", pdf_color(*fill));
                } else {
                    content.push_str("S\n");
                }
            }
            PlotItem::Text {
                position,
                text,
                size,
                color,
                angle,
                horizontal,
                vertical,
                italic,
                bold,
            } => {
                let font_size_pt = size * MM_TO_PT;
                let width = approx_text_width(text, font_size_pt);
                let dx = match horizontal {
                    Horizontal::Left => 0.0,
                    Horizontal::Center => -width / 2.0,
                    Horizontal::Right => -width,
                };
                let dy = match vertical {
                    Vertical::Top => -font_size_pt * 0.85,
                    Vertical::Middle => -font_size_pt * 0.35,
                    Vertical::Bottom => 0.0,
                };
                let (x, y) = pdf_position(scene, position.0, position.1);
                let radians = angle.to_radians();
                let (sin, cos) = radians.sin_cos();
                let rotated_x = x + dx * cos + dy * sin;
                let rotated_y = y - dx * sin + dy * cos;
                let font = match (*italic, *bold) {
                    (true, true) => "F4",
                    (true, false) => "F3",
                    (false, true) => "F2",
                    (false, false) => "F1",
                };
                let _ = writeln!(
                    content,
                    "BT /{} {:.4} Tf {} rg {:.4} {:.4} {:.4} {:.4} {:.4} {:.4} Tm ({}) Tj ET",
                    font,
                    font_size_pt,
                    pdf_color(*color),
                    cos,
                    sin,
                    -sin,
                    cos,
                    rotated_x,
                    rotated_y,
                    pdf_escape(text)
                );
            }
            PlotItem::Image { position, size, rotation, .. } => {
                // PDF image embedding is not implemented yet; draw a placeholder box.
                let _ = (rotation, size);
                let p = pdf_position(scene, position.0, position.1);
                let _ = writeln!(
                    content,
                    "{} {:.4} w {:.4} {:.4} 20 20 re S",
                    pdf_color(NOTE_COLOR),
                    FRAME_WIDTH_MM * MM_TO_PT,
                    p.0,
                    p.1 - 20.0
                );
            }
        }
    }

    let objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.4} {:.4}] /Resources << /Font << /F1 5 0 R /F2 6 0 R /F3 7 0 R /F4 8 0 R >> >> /Contents 4 0 R >>",
            width_pt, height_pt
        ),
        format!("<< /Length {} >>\nstream\n{}endstream", content.len(), content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-BoldOblique >>".to_string(),
    ];
    let mut pdf: Vec<u8> = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", index + 1, object).as_bytes());
    }
    let xref_offset = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for offset in &offsets {
        pdf.extend_from_slice(format!("{:010} 00000 n \n", offset).as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_offset
        )
        .as_bytes(),
    );
    pdf
}

fn render_scene(scene: &PlotScene, format: PlotFormat) -> Vec<u8> {
    match format {
        PlotFormat::Svg => scene_to_svg(scene).into_bytes(),
        PlotFormat::Pdf => scene_to_pdf(scene),
        PlotFormat::PostScript => scene_to_postscript(scene),
        PlotFormat::Hpgl => scene_to_hpgl(scene),
    }
}

/// Plot the active schematic sheet in the requested vector format.
pub(crate) fn plot_document(
    document: &SchematicDocument,
    format: PlotFormat,
) -> Result<Vec<u8>, String> {
    if document.active_sheet_id().is_none() {
        return Err("No schematic sheet is open.".to_string());
    }
    let scene = build_scene(document);
    Ok(render_scene(&scene, format))
}

/// Plot one schematic sheet in the requested vector format.
pub(crate) fn plot_document_sheet(
    document: &SchematicDocument,
    sheet_id: Uuid,
    format: PlotFormat,
) -> Result<Vec<u8>, String> {
    if !document.data().sheets.iter().any(|sheet| sheet.id == sheet_id) {
        return Err("The schematic sheet no longer exists.".to_string());
    }
    let scene = build_scene_for(document, Some(sheet_id));
    Ok(render_scene(&scene, format))
}

/// Plot every loaded sheet of a schematic bundle.
///
/// Returns one `(file name, bytes)` pair per sheet in sheet order. File names
/// use the root file stem or the child sheet file stem and get a numeric
/// suffix when two sheets share a name.
pub(crate) fn plot_all_sheets(
    document: &SchematicDocument,
    format: PlotFormat,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    if document.data().sheets.is_empty() {
        return Err("No schematic sheet is open.".to_string());
    }
    let root_stem = document
        .path()
        .and_then(std::path::Path::file_stem)
        .map(|stem| stem.to_string_lossy().into_owned());
    let mut used: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut files = Vec::new();
    for sheet in &document.data().sheets {
        let base = if sheet.parent.is_none() {
            root_stem.clone().unwrap_or_else(|| "root".to_string())
        } else if sheet.file_name.trim().is_empty() {
            sheet.name.clone()
        } else {
            std::path::Path::new(sheet.file_name.trim())
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| sheet.name.clone())
        };
        let base = if base.trim().is_empty() { "sheet".to_string() } else { base };
        let mut file_name = format!("{base}.{}", format.extension());
        let mut suffix = 1usize;
        while !used.insert(file_name.clone()) {
            file_name = format!("{base}-{suffix}.{}", format.extension());
            suffix += 1;
        }
        let bytes = plot_document_sheet(document, sheet.id, format)?;
        files.push((file_name, bytes));
    }
    Ok(files)
}

fn ps_position(scene: &PlotScene, x: f64, y: f64) -> (f64, f64) {
    (x * MM_TO_PT, (scene.height - y) * MM_TO_PT)
}

fn ps_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
        .chars()
        .map(|ch| if ch.is_ascii() { ch.to_string() } else { "?".to_string() })
        .collect()
}

fn scene_to_postscript(scene: &PlotScene) -> Vec<u8> {
    let mut out = String::new();
    let width_pt = scene.width * MM_TO_PT;
    let height_pt = scene.height * MM_TO_PT;
    let _ = writeln!(out, "%!PS-Adobe-3.0");
    let _ = writeln!(out, "%%BoundingBox: 0 0 {:.0} {:.0}", width_pt.ceil(), height_pt.ceil());
    let _ = writeln!(out, "%%Creator: KaiCad");
    let _ = writeln!(out, "%%Pages: 1");
    let _ = writeln!(out, "%%EndComments");
    let _ = writeln!(out, "%%Page: 1 1");
    let set_color = |out: &mut String, color: [u8; 3]| {
        let _ = writeln!(
            out,
            "{:.4} {:.4} {:.4} setrgbcolor",
            color[0] as f64 / 255.0,
            color[1] as f64 / 255.0,
            color[2] as f64 / 255.0
        );
    };
    let path_from = |out: &mut String, points: &[(f64, f64)]| {
        let mut iter = points.iter();
        if let Some(first) = iter.next() {
            let _ = writeln!(out, "{:.4} {:.4} moveto", first.0, first.1);
        }
        for point in iter {
            let _ = writeln!(out, "{:.4} {:.4} lineto", point.0, point.1);
        }
    };
    for item in &scene.items {
        match item {
            PlotItem::Line { a, b, width, color, dash } => {
                set_color(&mut out, *color);
                let _ = writeln!(out, "{:.4} setlinewidth", width * MM_TO_PT);
                if *dash {
                    out.push_str("[2 1] 0 setdash\n");
                } else {
                    out.push_str("[] 0 setdash\n");
                }
                let a = ps_position(scene, a.0, a.1);
                let b = ps_position(scene, b.0, b.1);
                let _ = writeln!(
                    out,
                    "newpath {:.4} {:.4} moveto {:.4} {:.4} lineto stroke",
                    a.0, a.1, b.0, b.1
                );
            }
            PlotItem::Polyline { points, width, color, dash, fill } => {
                if points.len() < 2 {
                    continue;
                }
                let points: Vec<(f64, f64)> =
                    points.iter().map(|point| ps_position(scene, point.0, point.1)).collect();
                if let Some(fill) = fill {
                    out.push_str("gsave\n");
                    set_color(&mut out, *fill);
                    out.push_str("newpath\n");
                    path_from(&mut out, &points);
                    out.push_str("closepath fill\ngrestore\n");
                }
                set_color(&mut out, *color);
                let _ = writeln!(out, "{:.4} setlinewidth", width * MM_TO_PT);
                if *dash {
                    out.push_str("[2 1] 0 setdash\n");
                } else {
                    out.push_str("[] 0 setdash\n");
                }
                out.push_str("newpath\n");
                path_from(&mut out, &points);
                out.push_str("stroke\n");
            }
            PlotItem::Rect { min, max, width, color, fill, dash } => {
                let points = vec![
                    ps_position(scene, min.0, min.1),
                    ps_position(scene, max.0, min.1),
                    ps_position(scene, max.0, max.1),
                    ps_position(scene, min.0, max.1),
                ];
                if let Some(fill) = fill {
                    out.push_str("gsave\n");
                    set_color(&mut out, *fill);
                    out.push_str("newpath\n");
                    path_from(&mut out, &points);
                    out.push_str("closepath fill\ngrestore\n");
                }
                set_color(&mut out, *color);
                let _ = writeln!(out, "{:.4} setlinewidth", width * MM_TO_PT);
                if *dash {
                    out.push_str("[2 1] 0 setdash\n");
                } else {
                    out.push_str("[] 0 setdash\n");
                }
                out.push_str("newpath\n");
                path_from(&mut out, &points);
                out.push_str("closepath stroke\n");
            }
            PlotItem::Circle { center, radius, width, color, fill } => {
                let c = ps_position(scene, center.0, center.1);
                let r = radius * MM_TO_PT;
                if let Some(fill) = fill {
                    set_color(&mut out, *fill);
                    let _ = writeln!(
                        out,
                        "newpath {:.4} {:.4} {:.4} 0 360 arc closepath fill",
                        c.0, c.1, r
                    );
                }
                set_color(&mut out, *color);
                let _ = writeln!(out, "{:.4} setlinewidth", width * MM_TO_PT);
                out.push_str("[] 0 setdash\n");
                let _ = writeln!(
                    out,
                    "newpath {:.4} {:.4} {:.4} 0 360 arc closepath stroke",
                    c.0, c.1, r
                );
            }
            PlotItem::Text {
                position,
                text,
                size,
                color,
                angle,
                horizontal,
                vertical,
                italic,
                bold,
            } => {
                let font_size_pt = size * MM_TO_PT;
                let width = approx_text_width(text, font_size_pt);
                let dx = match horizontal {
                    Horizontal::Left => 0.0,
                    Horizontal::Center => -width / 2.0,
                    Horizontal::Right => -width,
                };
                let dy = match vertical {
                    Vertical::Top => -font_size_pt * 0.85,
                    Vertical::Middle => -font_size_pt * 0.35,
                    Vertical::Bottom => 0.0,
                };
                let (x, y) = ps_position(scene, position.0, position.1);
                let radians = angle.to_radians();
                let (sin, cos) = radians.sin_cos();
                let rotated_x = x + dx * cos + dy * sin;
                let rotated_y = y - dx * sin + dy * cos;
                let font = match (*italic, *bold) {
                    (true, true) => "Helvetica-BoldOblique",
                    (true, false) => "Helvetica-Oblique",
                    (false, true) => "Helvetica-Bold",
                    (false, false) => "Helvetica",
                };
                set_color(&mut out, *color);
                let _ = writeln!(
                    out,
                    "gsave {:.4} {:.4} translate {} rotate 0 0 moveto /{} findfont {:.4} scalefont setfont ({}) show grestore",
                    rotated_x,
                    rotated_y,
                    -angle,
                    font,
                    font_size_pt,
                    ps_escape(text)
                );
            }
            PlotItem::Image { position, size, .. } => {
                let p = ps_position(scene, position.0, position.1);
                let w = size.0 * MM_TO_PT;
                let h = size.1 * MM_TO_PT;
                set_color(&mut out, NOTE_COLOR);
                let _ = writeln!(
                    out,
                    "{:.4} setlinewidth newpath {:.4} {:.4} moveto {:.4} 0 rlineto 0 {:.4} rlineto {:.4} 0 rlineto closepath stroke",
                    FRAME_WIDTH_MM * MM_TO_PT,
                    p.0,
                    p.1,
                    w,
                    -h,
                    -w
                );
            }
        }
    }
    out.push_str("showpage\n%%EOF\n");
    out.into_bytes()
}

fn scene_to_hpgl(scene: &PlotScene) -> Vec<u8> {
    const UNITS_PER_MM: f64 = 40.0;
    let x = |value: f64| (value * UNITS_PER_MM).round() as i64;
    let y = |value: f64| ((scene.height - value) * UNITS_PER_MM).round() as i64;
    let pen = |color: [u8; 3]| -> u8 {
        if color[0] >= color[1] && color[0] >= color[2] {
            2
        } else if color[1] >= color[2] {
            3
        } else {
            4
        }
    };
    let mut out = String::new();
    out.push_str("IN;SP1;");
    let mut polylines: Vec<Vec<(f64, f64)>> = Vec::new();
    for item in &scene.items {
        match item {
            PlotItem::Line { a, b, color, .. } => {
                let _ = write!(
                    out,
                    "SP{};PU{},{};PD{},{};PU;",
                    pen(*color),
                    x(a.0),
                    y(a.1),
                    x(b.0),
                    y(b.1)
                );
            }
            PlotItem::Polyline { points, color, .. } => {
                if points.len() < 2 {
                    continue;
                }
                let _ = write!(out, "SP{};PU{},{};", pen(*color), x(points[0].0), y(points[0].1));
                out.push_str("PD");
                for point in points.iter().skip(1) {
                    let _ = write!(out, "{},{};", x(point.0), y(point.1));
                }
                out.push_str("PU;");
            }
            PlotItem::Rect { min, max, color, .. } => {
                let corners = vec![
                    (min.0, min.1),
                    (max.0, min.1),
                    (max.0, max.1),
                    (min.0, max.1),
                    (min.0, min.1),
                ];
                polylines.push(corners);
                let _ = &color;
            }
            PlotItem::Circle { center, radius, color, .. } => {
                let mut points = Vec::with_capacity(33);
                for index in 0..=32 {
                    let angle = index as f64 / 32.0 * std::f64::consts::TAU;
                    points.push((center.0 + radius * angle.cos(), center.1 + radius * angle.sin()));
                }
                let _ = color;
                polylines.push(points);
            }
            PlotItem::Text { position, text, .. } => {
                let label: String =
                    text.chars().filter(|ch| !ch.is_control() && *ch != ';').collect();
                if !label.is_empty() {
                    let _ = write!(out, "PU{},{};LB{}\x03;", x(position.0), y(position.1), label);
                }
            }
            PlotItem::Image { position, size, .. } => {
                let corners = vec![
                    (position.0, position.1),
                    (position.0 + size.0, position.1),
                    (position.0 + size.0, position.1 + size.1),
                    (position.0, position.1 + size.1),
                    (position.0, position.1),
                ];
                polylines.push(corners);
            }
        }
    }
    for points in polylines {
        if points.len() < 2 {
            continue;
        }
        let _ = write!(out, "PU{},{};PD", x(points[0].0), y(points[0].1));
        for point in points.iter().skip(1) {
            let _ = write!(out, "{},{};", x(point.0), y(point.1));
        }
        out.push_str("PU;");
    }
    out.push_str("SP0;IN;");
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_document() -> SchematicDocument {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kicad-parser/tests/fixtures/compat.kicad_sch");
        let loaded = crate::document::load_schematic(path).expect("fixture loads");
        SchematicDocument::from_data(loaded.data)
    }

    #[test]
    fn plot_svg_contains_wire_label_and_component_text() {
        let document = fixture_document();
        let svg = String::from_utf8(plot_document(&document, PlotFormat::Svg).expect("SVG plot"))
            .expect("SVG is UTF-8");
        assert!(svg.starts_with("<?xml version=\"1.0\""), "{svg}");
        assert!(svg.contains("viewBox=\"0 0 297 210\""), "{svg}");
        assert!(svg.contains("stroke=\"#008400\""), "missing wire color: {svg}");
        assert!(svg.contains(">IN</text>"), "missing label: {svg}");
        assert!(svg.contains(">R1</text>"), "missing reference: {svg}");
        assert!(svg.contains(">10k</text>"), "missing value: {svg}");
        assert!(svg.contains(">KaiCad compatibility fixture</text>"), "missing note: {svg}");
    }

    #[test]
    fn plot_pdf_is_well_formed_and_contains_content() {
        let document = fixture_document();
        let pdf = plot_document(&document, PlotFormat::Pdf).expect("PDF plot");
        assert!(pdf.starts_with(b"%PDF-1.4"), "PDF header");
        assert!(pdf.ends_with(b"%%EOF\n"), "PDF trailer");
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("xref"), "xref table");
        assert!(text.contains("(R1)"), "missing reference text");
        assert!(text.contains("(IN)"), "missing label text");
        assert!(text.contains("/MediaBox [0 0 841.8898 595.2756]"), "wrong page box: {text}");
    }

    #[test]
    fn plot_without_sheet_is_an_error() {
        let document = SchematicDocument::from_data(core::project::SchematicData::default());
        assert!(plot_document(&document, PlotFormat::Svg).is_err());
    }

    #[test]
    fn plot_postscript_hpgl_and_bundle_are_well_formed() {
        let document = fixture_document();
        let ps = String::from_utf8(plot_document(&document, PlotFormat::PostScript).expect("PS"))
            .expect("PS is UTF-8");
        assert!(ps.starts_with("%!PS-Adobe-3.0"), "{ps}");
        assert!(ps.contains("%%BoundingBox:"), "{ps}");
        assert!(ps.contains("setrgbcolor"), "{ps}");
        assert!(ps.contains("show"), "{ps}");
        assert!(ps.ends_with("%%EOF\n"), "{ps}");

        let hpgl = String::from_utf8(plot_document(&document, PlotFormat::Hpgl).expect("HPGL"))
            .expect("HPGL is UTF-8");
        assert!(hpgl.starts_with("IN;SP1;"), "{hpgl}");
        assert!(hpgl.ends_with("SP0;IN;"), "{hpgl}");
        assert!(hpgl.contains("PU"), "{hpgl}");
        assert!(hpgl.contains("PD"), "{hpgl}");

        let files = plot_all_sheets(&document, PlotFormat::Svg).expect("bundle");
        assert_eq!(files.len(), document.data().sheets.len());
        assert!(files[0].0.ends_with(".svg"), "{}", files[0].0);
        assert!(String::from_utf8(files[0].1.clone()).expect("SVG").contains("<svg"));
    }
}
