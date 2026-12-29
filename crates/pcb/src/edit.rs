//! Validated semantic property edits for footprints, pads, tracks, vias,
//! outlines, zones and board graphics.
//!
//! Every update validates all supplied fields before it mutates the design, so
//! a rejected edit leaves the board unchanged. Geometry/DRC preflight and undo
//! history live in the editor that calls these methods.

use core::Point;
use uuid::Uuid;

use crate::PcbDesign;
use crate::board::{BoardGraphic, BoardGraphicKind, BoardZone};
use crate::footprint::{PadType, normalize_degrees};
use crate::geometry::validate_outline_points;

/// Requested footprint property changes. `None` leaves a field untouched.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FootprintUpdate {
    /// New unique reference designator.
    pub reference: Option<String>,
    /// New value text.
    pub value: Option<String>,
    /// New placement origin in board millimetres.
    pub position: Option<Point>,
    /// New absolute rotation in degrees.
    pub rotation: Option<f64>,
}

/// Requested pad property changes. `None` leaves a field untouched.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PadUpdate {
    /// New pad number.
    pub number: Option<String>,
    /// Local X position in the footprint frame.
    pub x: Option<f64>,
    /// Local Y position in the footprint frame.
    pub y: Option<f64>,
    /// Copper width in millimetres.
    pub width: Option<f64>,
    /// Copper height in millimetres.
    pub height: Option<f64>,
    /// Absolute pad rotation in degrees.
    pub rotation: Option<f64>,
    /// Pad type override.
    pub pad_type: Option<PadType>,
    /// Outer `Some` changes the net; inner `None` unassigns it.
    pub net_id: Option<Option<Uuid>>,
}

/// Requested track property changes. `None` leaves a field untouched.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackUpdate {
    /// New net id; the nil UUID means unassigned.
    pub net_id: Option<Uuid>,
    /// New copper layer id.
    pub layer: Option<u16>,
    /// New copper width in millimetres.
    pub width: Option<f64>,
    /// New path with at least two finite points.
    pub path: Option<Vec<Point>>,
}

/// Requested via property changes. `None` leaves a field untouched.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViaUpdate {
    /// Outer `Some` changes the net; inner `None` unassigns it.
    pub net_id: Option<Option<Uuid>>,
    /// New board position.
    pub position: Option<Point>,
    /// New start copper layer id.
    pub layer_start: Option<u16>,
    /// New end copper layer id.
    pub layer_end: Option<u16>,
    /// New copper diameter in millimetres.
    pub diameter: Option<f64>,
    /// New drill diameter in millimetres.
    pub drill: Option<f64>,
}

/// Requested zone or rule-area property changes. `None` leaves a field untouched.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ZoneUpdate {
    /// New user-visible zone name.
    pub name: Option<String>,
    /// Outer `Some` changes the net; inner `None` removes it.
    pub net_id: Option<Option<Uuid>>,
    /// New layer list.
    pub layers: Option<Vec<u16>>,
    /// New outline polygons in board millimetres.
    pub polygons: Option<Vec<Vec<Point>>>,
    /// New fill priority.
    pub priority: Option<i32>,
    /// Outer `Some` changes the keepout flags; inner `None` makes a copper zone.
    pub keepout: Option<Option<crate::ZoneKeepout>>,
    /// Outer `Some` changes the thermal gap; inner `None` uses a solid connection.
    pub thermal_gap: Option<Option<f64>>,
    /// Outer `Some` changes the thermal spoke width; inner `None` clears it.
    pub thermal_bridge_width: Option<Option<f64>>,
    /// New island-removal mode.
    pub island_removal: Option<crate::IslandRemoval>,
}

/// Requested board-graphic property changes. `None` leaves a field untouched.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GraphicUpdate {
    /// New shape, coordinates or text.
    pub kind: Option<BoardGraphicKind>,
    /// New layer id.
    pub layer: Option<u16>,
    /// New stroke width in millimetres.
    pub width: Option<f64>,
    /// New fill mode text.
    pub fill: Option<String>,
}

/// Why a semantic board-property edit was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardEditError {
    /// No footprint has this id.
    MissingFootprint(Uuid),
    /// The footprint has no pad at this index.
    MissingPad { footprint: Uuid, pad: usize },
    /// No track has this id.
    MissingTrack(Uuid),
    /// No via has this id.
    MissingVia(Uuid),
    /// No zone or rule area has this id.
    MissingZone(Uuid),
    /// No board graphic has this id.
    MissingGraphic(Uuid),
    /// The outline points do not form one simple closed polygon.
    InvalidOutline,
    /// A zone field is invalid.
    InvalidZone(&'static str),
    /// A board graphic field is invalid.
    InvalidGraphic(&'static str),
    /// The layer id does not exist on the board.
    UnknownBoardLayer(u16),
    /// Reference must be non-empty, unique, single-line and at most 64 characters.
    InvalidReference(String),
    /// Another footprint already uses this reference.
    DuplicateReference(String),
    /// Value must be single-line and at most 256 characters.
    InvalidValue,
    /// A numeric or geometric field is invalid for the named field.
    InvalidNumber(&'static str),
    /// A pad number must be non-empty single-line text.
    InvalidPadNumber,
    /// The net id is not declared on the board.
    UnknownNet(Uuid),
    /// The layer id is not a copper layer on the board.
    UnknownLayer(u16),
    /// Via start and end layers must be distinct copper layers.
    InvalidViaSpan,
    /// A track path needs at least two finite points.
    InvalidPath,
}

impl std::fmt::Display for BoardEditError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingFootprint(id) => write!(formatter, "footprint {id} is not on the board"),
            Self::MissingPad { footprint, pad } => {
                write!(formatter, "footprint {footprint} has no pad {pad}")
            }
            Self::MissingTrack(id) => write!(formatter, "track {id} is not on the board"),
            Self::MissingVia(id) => write!(formatter, "via {id} is not on the board"),
            Self::MissingZone(id) => write!(formatter, "zone {id} is not on the board"),
            Self::MissingGraphic(id) => {
                write!(formatter, "board graphic {id} is not on the board")
            }
            Self::InvalidOutline => write!(
                formatter,
                "outline must be one simple closed polygon with at least three finite points"
            ),
            Self::InvalidZone(reason) => write!(formatter, "invalid zone: {reason}"),
            Self::InvalidGraphic(reason) => write!(formatter, "invalid board graphic: {reason}"),
            Self::UnknownBoardLayer(id) => write!(formatter, "layer {id} does not exist"),
            Self::InvalidReference(reason) => write!(formatter, "invalid reference: {reason}"),
            Self::DuplicateReference(reference) => {
                write!(formatter, "reference `{reference}` is already used on the board")
            }
            Self::InvalidValue => {
                write!(formatter, "value must be single-line text up to 256 characters")
            }
            Self::InvalidNumber(field) => write!(formatter, "{field} must be finite and valid"),
            Self::InvalidPadNumber => {
                write!(formatter, "pad number must be non-empty single-line text")
            }
            Self::UnknownNet(id) => write!(formatter, "net {id} is not declared on the board"),
            Self::UnknownLayer(id) => {
                write!(formatter, "layer {id} is not a copper layer on the board")
            }
            Self::InvalidViaSpan => {
                write!(formatter, "via start and end layers must be distinct copper layers")
            }
            Self::InvalidPath => write!(formatter, "track path needs at least two finite points"),
        }
    }
}

impl std::error::Error for BoardEditError {}

impl PcbDesign {
    /// Apply validated footprint property edits atomically.
    pub fn update_footprint(
        &mut self,
        id: Uuid,
        update: &FootprintUpdate,
    ) -> Result<(), BoardEditError> {
        let index = self.footprint_index(id).ok_or(BoardEditError::MissingFootprint(id))?;

        let reference = match update.reference.as_deref() {
            Some(reference) => {
                let reference = reference.trim();
                if reference.is_empty()
                    || reference.chars().count() > 64
                    || reference
                        .chars()
                        .any(|character| character.is_whitespace() || character.is_control())
                {
                    return Err(BoardEditError::InvalidReference(
                        "use 1-64 non-whitespace characters".to_string(),
                    ));
                }
                if self.footprints.iter().enumerate().any(|(other, footprint)| {
                    other != index && footprint.reference_designator == reference
                }) {
                    return Err(BoardEditError::DuplicateReference(reference.to_string()));
                }
                Some(reference.to_string())
            }
            None => None,
        };
        if let Some(value) = update.value.as_deref() {
            if value.chars().count() > 256
                || value.chars().any(|character| character == '\n' || character == '\r')
            {
                return Err(BoardEditError::InvalidValue);
            }
        }
        if let Some(position) = update.position {
            if !position.x.is_finite() || !position.y.is_finite() {
                return Err(BoardEditError::InvalidNumber("footprint position"));
            }
        }
        if let Some(rotation) = update.rotation {
            if !rotation.is_finite() {
                return Err(BoardEditError::InvalidNumber("footprint rotation"));
            }
        }

        let footprint = &mut self.footprints[index];
        if let Some(reference) = reference {
            footprint.reference_designator = reference;
        }
        if let Some(value) = &update.value {
            footprint.value = value.clone();
        }
        if let Some(position) = update.position {
            footprint.position = position;
        }
        if let Some(rotation) = update.rotation {
            let delta = normalize_degrees(rotation) - footprint.rotation;
            footprint.rotate_by(delta);
        }
        Ok(())
    }

    /// Apply validated pad property edits atomically.
    pub fn update_pad(
        &mut self,
        footprint_id: Uuid,
        pad_index: usize,
        update: &PadUpdate,
    ) -> Result<(), BoardEditError> {
        let index = self
            .footprint_index(footprint_id)
            .ok_or(BoardEditError::MissingFootprint(footprint_id))?;
        if self.footprints[index].pad_positions.get(pad_index).is_none() {
            return Err(BoardEditError::MissingPad { footprint: footprint_id, pad: pad_index });
        }

        if let Some(number) = update.number.as_deref() {
            let number = number.trim();
            if number.is_empty()
                || number.chars().count() > 64
                || number
                    .chars()
                    .any(|character| character.is_whitespace() || character.is_control())
            {
                return Err(BoardEditError::InvalidPadNumber);
            }
        }
        for (field, value) in
            [("pad x", update.x), ("pad y", update.y), ("pad rotation", update.rotation)]
        {
            if let Some(value) = value {
                if !value.is_finite() {
                    return Err(BoardEditError::InvalidNumber(field));
                }
            }
        }
        for (field, value) in [("pad width", update.width), ("pad height", update.height)] {
            if let Some(value) = value {
                if !value.is_finite() || value <= 0.0 {
                    return Err(BoardEditError::InvalidNumber(field));
                }
            }
        }
        if let Some(Some(net_id)) = update.net_id {
            if net_id.is_nil() || !self.nets.iter().any(|net| net.id == net_id) {
                return Err(BoardEditError::UnknownNet(net_id));
            }
        }

        let pad = &mut self.footprints[index].pad_positions[pad_index];
        if let Some(number) = &update.number {
            pad.number = number.trim().to_string();
        }
        if let Some(x) = update.x {
            pad.x = x;
        }
        if let Some(y) = update.y {
            pad.y = y;
        }
        if let Some(width) = update.width {
            pad.width = width;
        }
        if let Some(height) = update.height {
            pad.height = height;
        }
        if let Some(rotation) = update.rotation {
            pad.rotation = normalize_degrees(rotation);
        }
        if let Some(pad_type) = update.pad_type {
            pad.pad_type = pad_type;
        }
        if let Some(net_id) = update.net_id {
            pad.net_id = net_id;
        }
        Ok(())
    }

    /// Apply validated track property edits atomically.
    pub fn update_track(&mut self, id: Uuid, update: &TrackUpdate) -> Result<(), BoardEditError> {
        let track = self
            .tracks
            .iter()
            .find(|track| track.id == id)
            .ok_or(BoardEditError::MissingTrack(id))?;
        if let Some(width) = update.width {
            if !width.is_finite() || width <= 0.0 {
                return Err(BoardEditError::InvalidNumber("track width"));
            }
        }
        if let Some(layer) = update.layer {
            if !self.layers.iter().any(|candidate| candidate.id == layer && candidate.is_copper()) {
                return Err(BoardEditError::UnknownLayer(layer));
            }
        }
        if let Some(net_id) = update.net_id {
            if !net_id.is_nil() && !self.nets.iter().any(|net| net.id == net_id) {
                return Err(BoardEditError::UnknownNet(net_id));
            }
        }
        if let Some(path) = &update.path {
            if path.len() < 2
                || path.iter().any(|point| !point.x.is_finite() || !point.y.is_finite())
            {
                return Err(BoardEditError::InvalidPath);
            }
        }
        let _ = track;

        let track = self.tracks.iter_mut().find(|track| track.id == id).expect("checked above");
        if let Some(net_id) = update.net_id {
            track.net_id = net_id;
        }
        if let Some(layer) = update.layer {
            track.layer = layer;
        }
        if let Some(width) = update.width {
            track.width = width;
        }
        if let Some(path) = &update.path {
            track.path = path.clone();
        }
        Ok(())
    }

    /// Apply validated via property edits atomically.
    pub fn update_via(&mut self, id: Uuid, update: &ViaUpdate) -> Result<(), BoardEditError> {
        let via =
            self.vias.iter().find(|via| via.id == id).ok_or(BoardEditError::MissingVia(id))?;
        if let Some(position) = update.position {
            if !position.x.is_finite() || !position.y.is_finite() {
                return Err(BoardEditError::InvalidNumber("via position"));
            }
        }
        for (field, value) in [("via diameter", update.diameter), ("via drill", update.drill)] {
            if let Some(value) = value {
                if !value.is_finite() || value <= 0.0 {
                    return Err(BoardEditError::InvalidNumber(field));
                }
            }
        }
        let layer_start = update.layer_start.unwrap_or(via.layer_start);
        let layer_end = update.layer_end.unwrap_or(via.layer_end);
        if layer_start == layer_end {
            return Err(BoardEditError::InvalidViaSpan);
        }
        for layer in [layer_start, layer_end] {
            if !self.layers.iter().any(|candidate| candidate.id == layer && candidate.is_copper()) {
                return Err(BoardEditError::UnknownLayer(layer));
            }
        }
        let diameter = update.diameter.unwrap_or(via.diameter);
        let drill = update.drill.unwrap_or(via.drill);
        if drill >= diameter {
            return Err(BoardEditError::InvalidNumber("via drill"));
        }
        if let Some(Some(net_id)) = update.net_id {
            if net_id.is_nil() || !self.nets.iter().any(|net| net.id == net_id) {
                return Err(BoardEditError::UnknownNet(net_id));
            }
        }

        let via = self.vias.iter_mut().find(|via| via.id == id).expect("checked above");
        if let Some(net_id) = update.net_id {
            via.net_id = net_id;
        }
        if let Some(position) = update.position {
            via.position = position;
        }
        if let Some(layer) = update.layer_start {
            via.layer_start = layer;
        }
        if let Some(layer) = update.layer_end {
            via.layer_end = layer;
        }
        if let Some(diameter) = update.diameter {
            via.diameter = diameter;
        }
        if let Some(drill) = update.drill {
            via.drill = drill;
        }
        Ok(())
    }

    /// Replace the board outline after validating one simple closed polygon.
    pub fn update_outline(&mut self, points: &[Point]) -> Result<(), BoardEditError> {
        validate_outline_points(points).map_err(|_| BoardEditError::InvalidOutline)?;
        self.outline = core::PcbOutline::new(points.to_vec());
        Ok(())
    }

    /// Add a validated zone or rule area and return its stable id.
    pub fn add_zone(&mut self, mut zone: BoardZone) -> Result<Uuid, BoardEditError> {
        validate_zone(self, &zone)?;
        if zone.id.is_nil() || self.zones.iter().any(|existing| existing.id == zone.id) {
            let mut salt = 0u32;
            loop {
                let id = Uuid::new_v5(
                    &Uuid::NAMESPACE_OID,
                    format!("kaicad-zone|{}|{}|{}|{}", self.id, self.zones.len(), zone.name, salt)
                        .as_bytes(),
                );
                if !self.zones.iter().any(|existing| existing.id == id) {
                    zone.id = id;
                    break;
                }
                salt = salt.saturating_add(1);
            }
        }
        zone.fills.clear();
        let id = zone.id;
        self.zones.push(zone);
        Ok(id)
    }

    /// Apply validated zone property edits atomically.
    ///
    /// A change to the net, layers, outline, priority or keepout flags clears
    /// stale fills; run a pour to regenerate them.
    pub fn update_zone(&mut self, id: Uuid, update: &ZoneUpdate) -> Result<(), BoardEditError> {
        let index = self
            .zones
            .iter()
            .position(|zone| zone.id == id)
            .ok_or(BoardEditError::MissingZone(id))?;
        let current = self.zones[index].clone();
        let keepout = match &update.keepout {
            Some(keepout) => keepout.clone(),
            None => current.keepout.clone(),
        };
        let next = BoardZone {
            name: match &update.name {
                Some(name) => name.trim().to_string(),
                None => current.name.clone(),
            },
            net_id: update.net_id.unwrap_or(current.net_id),
            layers: update.layers.clone().unwrap_or_else(|| current.layers.clone()),
            polygons: update.polygons.clone().unwrap_or_else(|| current.polygons.clone()),
            priority: update.priority.unwrap_or(current.priority),
            keepout,
            thermal_gap: update.thermal_gap.unwrap_or(current.thermal_gap),
            thermal_bridge_width: update
                .thermal_bridge_width
                .unwrap_or(current.thermal_bridge_width),
            island_removal: update.island_removal.unwrap_or(current.island_removal),
            fills: current.fills.clone(),
            preserved: current.preserved.clone(),
            fill_preserved: current.fill_preserved.clone(),
            id,
        };
        validate_zone(self, &next)?;
        let stale = next.net_id != current.net_id
            || next.layers != current.layers
            || next.polygons != current.polygons
            || next.priority != current.priority
            || next.keepout != current.keepout
            || next.thermal_gap != current.thermal_gap
            || next.thermal_bridge_width != current.thermal_bridge_width
            || next.island_removal != current.island_removal;
        self.zones[index] = next;
        if stale {
            self.zones[index].fills.clear();
        }
        Ok(())
    }

    /// Add a validated board graphic and return its stable id.
    pub fn add_graphic(&mut self, mut graphic: BoardGraphic) -> Result<Uuid, BoardEditError> {
        validate_graphic(self, &graphic)?;
        if graphic.id.is_nil() || self.graphics.iter().any(|existing| existing.id == graphic.id) {
            let mut salt = 0u32;
            loop {
                let id = Uuid::new_v5(
                    &Uuid::NAMESPACE_OID,
                    format!("kaicad-board-graphic|{}|{}|{}", self.id, self.graphics.len(), salt)
                        .as_bytes(),
                );
                if !self.graphics.iter().any(|existing| existing.id == id) {
                    graphic.id = id;
                    break;
                }
                salt = salt.saturating_add(1);
            }
        }
        let id = graphic.id;
        self.graphics.push(graphic);
        Ok(id)
    }

    /// Apply validated board-graphic property edits atomically.
    pub fn update_graphic(
        &mut self,
        id: Uuid,
        update: &GraphicUpdate,
    ) -> Result<(), BoardEditError> {
        let index = self
            .graphics
            .iter()
            .position(|graphic| graphic.id == id)
            .ok_or(BoardEditError::MissingGraphic(id))?;
        let current = self.graphics[index].clone();
        let next = BoardGraphic {
            id,
            kind: update.kind.clone().unwrap_or_else(|| current.kind.clone()),
            layer: update.layer.unwrap_or(current.layer),
            width: update.width.unwrap_or(current.width),
            fill: update.fill.clone().unwrap_or_else(|| current.fill.clone()),
            text_size: current.text_size,
            text_polygons: current.text_polygons.clone(),
            preserved: current.preserved.clone(),
        };
        validate_graphic(self, &next)?;
        self.graphics[index] = next;
        Ok(())
    }
}

fn validate_zone(design: &PcbDesign, zone: &BoardZone) -> Result<(), BoardEditError> {
    if zone.name.chars().count() > 128 || zone.name.chars().any(|character| character.is_control())
    {
        return Err(BoardEditError::InvalidZone(
            "name must be at most 128 characters without control characters",
        ));
    }
    if let Some(net_id) = zone.net_id {
        if net_id.is_nil() || !design.nets.iter().any(|net| net.id == net_id) {
            return Err(BoardEditError::UnknownNet(net_id));
        }
    }
    if zone.layers.is_empty() {
        return Err(BoardEditError::InvalidZone("choose at least one layer"));
    }
    for layer in &zone.layers {
        let Some(defined) = design.layers.iter().find(|candidate| candidate.id == *layer) else {
            return Err(BoardEditError::UnknownBoardLayer(*layer));
        };
        if zone.keepout.is_none() && !defined.is_copper() {
            return Err(BoardEditError::InvalidZone("copper zones need copper layers"));
        }
    }
    if zone.polygons.is_empty() {
        return Err(BoardEditError::InvalidZone("outline needs at least one polygon"));
    }
    for polygon in &zone.polygons {
        if polygon.len() < 3
            || polygon.iter().any(|point| !point.x.is_finite() || !point.y.is_finite())
        {
            return Err(BoardEditError::InvalidZone(
                "each polygon needs at least three finite points",
            ));
        }
    }
    if let Some(gap) = zone.thermal_gap {
        if !gap.is_finite() || gap <= 0.0 {
            return Err(BoardEditError::InvalidZone("thermal gap must be finite and positive"));
        }
    }
    if let Some(width) = zone.thermal_bridge_width {
        if !width.is_finite() || width <= 0.0 {
            return Err(BoardEditError::InvalidZone(
                "thermal spoke width must be finite and positive",
            ));
        }
    }
    if let crate::IslandRemoval::BelowArea { area_min } = zone.island_removal {
        if !area_min.is_finite() || area_min <= 0.0 {
            return Err(BoardEditError::InvalidZone(
                "island area limit must be finite and positive",
            ));
        }
    }
    Ok(())
}

fn validate_graphic(design: &PcbDesign, graphic: &BoardGraphic) -> Result<(), BoardEditError> {
    if !design.layers.iter().any(|layer| layer.id == graphic.layer) {
        return Err(BoardEditError::UnknownBoardLayer(graphic.layer));
    }
    if !graphic.width.is_finite() || graphic.width < 0.0 {
        return Err(BoardEditError::InvalidGraphic("stroke width must be finite and non-negative"));
    }
    if graphic.fill.chars().count() > 32
        || graphic.fill.chars().any(|character| character.is_control())
    {
        return Err(BoardEditError::InvalidGraphic("fill mode is invalid"));
    }
    let finite = |point: &Point| point.x.is_finite() && point.y.is_finite();
    let reason = match &graphic.kind {
        BoardGraphicKind::Line { start, end } => {
            if !finite(start) || !finite(end) || start.distance_to(end) <= 1e-9 {
                Some("line needs two different finite points")
            } else {
                None
            }
        }
        BoardGraphicKind::Rectangle { start, end } => {
            if !finite(start)
                || !finite(end)
                || (start.x - end.x).abs() <= 1e-9
                || (start.y - end.y).abs() <= 1e-9
            {
                Some("rectangle needs finite, non-zero width and height")
            } else {
                None
            }
        }
        BoardGraphicKind::Circle { center, end } => {
            if !finite(center) || !finite(end) || center.distance_to(end) <= 1e-9 {
                Some("circle needs a finite center and positive radius")
            } else {
                None
            }
        }
        BoardGraphicKind::Arc { start, mid, end } => {
            if !finite(start)
                || !finite(mid)
                || !finite(end)
                || (start.distance_to(end) <= 1e-9 && mid.distance_to(start) <= 1e-9)
            {
                Some("arc needs finite start, mid and end points")
            } else {
                None
            }
        }
        BoardGraphicKind::Polygon { points } => {
            if points.len() < 3 || points.iter().any(|point| !finite(point)) {
                Some("polygon needs at least three finite points")
            } else {
                None
            }
        }
        BoardGraphicKind::Text { text, position, rotation } => {
            if !finite(position)
                || !rotation.is_finite()
                || text.chars().count() > 256
                || text.chars().any(|character| character == '\n' || character == '\r')
            {
                Some("text needs a finite position, rotation and up to 256 single-line characters")
            } else {
                None
            }
        }
    };
    if let Some(reason) = reason {
        return Err(BoardEditError::InvalidGraphic(reason));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        BoardEditError, FootprintUpdate, GraphicUpdate, PadUpdate, TrackUpdate, ViaUpdate,
        ZoneUpdate,
    };
    use crate::{BoardGraphic, BoardGraphicKind, BoardZone, PcbDesign, Track, Via, ZoneKeepout};
    use core::Point;

    fn sample() -> PcbDesign {
        let mut design = PcbDesign {
            outline: core::PcbOutline::rectangle(30.0, 30.0),
            layers: vec![
                core::PcbLayer::new(0, "F.Cu", core::LayerKind::Copper),
                core::PcbLayer::new(31, "B.Cu", core::LayerKind::Copper),
            ],
            stackup: core::Stackup { layers: vec![0, 31] },
            ..PcbDesign::default()
        };
        design.footprints.push(crate::Footprint {
            id: uuid::Uuid::from_u128(1),
            name: "R".into(),
            reference_designator: "R1".into(),
            pad_positions: vec![crate::PadPosition {
                number: "1".into(),
                width: 1.0,
                height: 1.0,
                ..crate::PadPosition::default()
            }],
            ..crate::Footprint::default()
        });
        design.footprints.push(crate::Footprint {
            id: uuid::Uuid::from_u128(2),
            reference_designator: "R2".into(),
            ..crate::Footprint::default()
        });
        let net = design.create_net("GND").expect("net");
        design.tracks.push(Track {
            id: uuid::Uuid::from_u128(3),
            net_id: net,
            layer: 0,
            width: 0.25,
            path: vec![Point::new(1.0, 1.0), Point::new(2.0, 1.0)],
        });
        design.vias.push(Via {
            id: uuid::Uuid::from_u128(4),
            position: Point::new(5.0, 5.0),
            layer_start: 0,
            layer_end: 31,
            diameter: 0.6,
            drill: 0.3,
            ..Via::default()
        });
        design
    }

    #[test]
    fn footprint_updates_validate_reference_and_rotate_pads() {
        let mut design = sample();
        let id = uuid::Uuid::from_u128(1);
        assert_eq!(
            design.update_footprint(
                id,
                &FootprintUpdate { reference: Some("R2".into()), ..FootprintUpdate::default() }
            ),
            Err(BoardEditError::DuplicateReference("R2".into()))
        );
        assert_eq!(design.footprints[0].reference_designator, "R1");

        design
            .update_footprint(
                id,
                &FootprintUpdate {
                    reference: Some("R9".into()),
                    value: Some("10k".into()),
                    position: Some(Point::new(4.0, 5.0)),
                    rotation: Some(90.0),
                },
            )
            .expect("update");
        assert_eq!(design.footprints[0].reference_designator, "R9");
        assert_eq!(design.footprints[0].value, "10k");
        assert_eq!(design.footprints[0].position, Point::new(4.0, 5.0));
        assert_eq!(design.footprints[0].rotation, 90.0);
        assert_eq!(design.footprints[0].pad_positions[0].rotation, 90.0);
    }

    #[test]
    fn pad_track_and_via_updates_are_atomic() {
        let mut design = sample();
        let footprint = uuid::Uuid::from_u128(1);
        let net = design.nets[0].id;
        assert!(matches!(
            design.update_pad(
                footprint,
                0,
                &PadUpdate { width: Some(0.0), ..PadUpdate::default() }
            ),
            Err(BoardEditError::InvalidNumber("pad width"))
        ));
        design
            .update_pad(
                footprint,
                0,
                &PadUpdate {
                    number: Some("A1".into()),
                    x: Some(0.5),
                    y: Some(-0.5),
                    width: Some(1.2),
                    height: Some(0.8),
                    rotation: Some(270.0),
                    net_id: Some(Some(net)),
                    ..PadUpdate::default()
                },
            )
            .expect("pad update");
        let pad = &design.footprints[0].pad_positions[0];
        assert_eq!(
            (pad.number.as_str(), pad.x, pad.width, pad.rotation, pad.net_id),
            ("A1", 0.5, 1.2, 270.0, Some(net))
        );

        let track = uuid::Uuid::from_u128(3);
        assert!(matches!(
            design.update_track(track, &TrackUpdate { layer: Some(99), ..TrackUpdate::default() }),
            Err(BoardEditError::UnknownLayer(99))
        ));
        assert_eq!(design.tracks[0].layer, 0);
        design
            .update_track(
                track,
                &TrackUpdate {
                    width: Some(0.4),
                    layer: Some(31),
                    net_id: None,
                    path: Some(vec![Point::new(3.0, 3.0), Point::new(8.0, 3.0)]),
                },
            )
            .expect("track update");
        assert_eq!(design.tracks[0].width, 0.4);
        assert_eq!(design.tracks[0].layer, 31);
        assert_eq!(design.tracks[0].path[1], Point::new(8.0, 3.0));

        let via = uuid::Uuid::from_u128(4);
        assert_eq!(
            design.update_via(via, &ViaUpdate { layer_end: Some(0), ..ViaUpdate::default() }),
            Err(BoardEditError::InvalidViaSpan)
        );
        assert!(matches!(
            design.update_via(
                via,
                &ViaUpdate { diameter: Some(0.3), drill: Some(0.3), ..ViaUpdate::default() }
            ),
            Err(BoardEditError::InvalidNumber("via drill"))
        ));
        design
            .update_via(
                via,
                &ViaUpdate {
                    position: Some(Point::new(6.0, 7.0)),
                    diameter: Some(0.8),
                    drill: Some(0.4),
                    layer_start: Some(0),
                    layer_end: Some(31),
                    net_id: Some(Some(net)),
                },
            )
            .expect("via update");
        assert_eq!(design.vias[0].position, Point::new(6.0, 7.0));
        assert_eq!((design.vias[0].diameter, design.vias[0].drill), (0.8, 0.4));
        assert_eq!(design.vias[0].net_id, Some(net));
    }

    #[test]
    fn outline_zone_and_graphic_edits_are_validated_and_clear_stale_fills() {
        let mut design = sample();
        let before = design.clone();
        assert_eq!(
            design.update_outline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0)]),
            Err(BoardEditError::InvalidOutline)
        );
        // A bow-tie outline crosses itself.
        assert_eq!(
            design.update_outline(&[
                Point::new(0.0, 0.0),
                Point::new(10.0, 10.0),
                Point::new(10.0, 0.0),
                Point::new(0.0, 10.0),
            ]),
            Err(BoardEditError::InvalidOutline)
        );
        assert_eq!(design, before);
        design
            .update_outline(&[
                Point::new(0.0, 0.0),
                Point::new(20.0, 0.0),
                Point::new(20.0, 10.0),
                Point::new(0.0, 10.0),
            ])
            .expect("outline");
        assert_eq!(design.outline.points.len(), 4);

        let net = design.nets[0].id;
        let zone_id = design
            .add_zone(BoardZone {
                net_id: Some(net),
                layers: vec![0],
                polygons: vec![vec![
                    Point::new(1.0, 1.0),
                    Point::new(5.0, 1.0),
                    Point::new(5.0, 5.0),
                ]],
                ..BoardZone::default()
            })
            .expect("zone");
        assert!(design.zones[0].id == zone_id);
        design.zones[0].fills.push(crate::ZoneFill {
            layer: Some(0),
            points: vec![Point::new(0.0, 0.0), Point::new(1.0, 0.0), Point::new(0.0, 1.0)],
            island: false,
        });
        design
            .update_zone(
                zone_id,
                &ZoneUpdate { name: Some("Ground".into()), ..ZoneUpdate::default() },
            )
            .expect("rename");
        assert_eq!(design.zones[0].name, "Ground");
        assert_eq!(design.zones[0].fills.len(), 1, "rename keeps fills");
        design
            .update_zone(zone_id, &ZoneUpdate { priority: Some(3), ..ZoneUpdate::default() })
            .expect("priority");
        assert!(design.zones[0].fills.is_empty(), "shape change clears fills");
        design.zones[0].fills.push(crate::ZoneFill {
            layer: Some(0),
            points: vec![Point::new(0.0, 0.0), Point::new(1.0, 0.0), Point::new(0.0, 1.0)],
            island: false,
        });
        design
            .update_zone(
                zone_id,
                &ZoneUpdate {
                    thermal_gap: Some(Some(0.5)),
                    thermal_bridge_width: Some(Some(0.4)),
                    island_removal: Some(crate::IslandRemoval::Always),
                    ..ZoneUpdate::default()
                },
            )
            .expect("thermal and island settings");
        assert_eq!(design.zones[0].thermal_gap, Some(0.5));
        assert_eq!(design.zones[0].thermal_bridge_width, Some(0.4));
        assert_eq!(design.zones[0].island_removal, crate::IslandRemoval::Always);
        assert!(design.zones[0].fills.is_empty(), "thermal change clears fills");
        assert!(matches!(
            design.update_zone(
                zone_id,
                &ZoneUpdate { thermal_gap: Some(Some(0.0)), ..ZoneUpdate::default() }
            ),
            Err(BoardEditError::InvalidZone(_))
        ));
        assert_eq!(design.zones[0].thermal_gap, Some(0.5));
        assert!(matches!(
            design.update_zone(
                zone_id,
                &ZoneUpdate {
                    island_removal: Some(crate::IslandRemoval::BelowArea { area_min: -1.0 }),
                    ..ZoneUpdate::default()
                }
            ),
            Err(BoardEditError::InvalidZone(_))
        ));
        assert!(matches!(
            design.update_zone(
                zone_id,
                &ZoneUpdate { layers: Some(vec![99]), ..ZoneUpdate::default() }
            ),
            Err(BoardEditError::UnknownBoardLayer(99))
        ));
        assert_eq!(design.zones[0].layers, vec![0]);
        assert!(matches!(
            design.update_zone(
                zone_id,
                &ZoneUpdate {
                    keepout: Some(Some(ZoneKeepout { tracks: true, ..ZoneKeepout::default() })),
                    ..ZoneUpdate::default()
                }
            ),
            Ok(())
        ));
        assert!(design.zones[0].keepout.is_some());

        let graphic_id = design
            .add_graphic(BoardGraphic {
                kind: BoardGraphicKind::Line {
                    start: Point::new(1.0, 1.0),
                    end: Point::new(4.0, 1.0),
                },
                layer: 0,
                width: 0.15,
                ..BoardGraphic::default()
            })
            .expect("graphic");
        assert!(matches!(
            design.update_graphic(
                graphic_id,
                &GraphicUpdate { width: Some(-1.0), ..GraphicUpdate::default() }
            ),
            Err(BoardEditError::InvalidGraphic(_))
        ));
        assert_eq!(design.graphics[0].width, 0.15);
        design
            .update_graphic(
                graphic_id,
                &GraphicUpdate {
                    kind: Some(BoardGraphicKind::Text {
                        text: "TOP".into(),
                        position: Point::new(3.0, 3.0),
                        rotation: 0.0,
                    }),
                    width: Some(0.2),
                    ..GraphicUpdate::default()
                },
            )
            .expect("text");
        assert!(matches!(design.graphics[0].kind, BoardGraphicKind::Text { .. }));
        assert_eq!(design.graphics[0].width, 0.2);
    }
}
