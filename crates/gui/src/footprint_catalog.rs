//! Footprint library resolution for the schematic footprint chooser.
//!
//! Project `fp-lib-table`, the user global `fp-lib-table` and KiCad's stock
//! template table are resolved into one catalog. `type "Table"` entries are
//! followed, `${KIPRJMOD}` and environment variables are expanded, and project
//! libraries shadow user and stock libraries with the same nickname. Only
//! `.pretty` directory listings are read up front; footprint descriptions,
//! tags and pin counts load on demand from the `.kicad_mod` files.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use kicad_parser::{LibraryEntry, LibraryTable, LibraryTableKind};

/// One footprint row shown by the footprint chooser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootprintChoice {
    /// Library nickname.
    pub library: String,
    /// Footprint name inside the library.
    pub name: String,
    /// Cache key written to the schematic, for example `Resistor_SMD:R_0402_1005Metric`.
    pub library_id: String,
    /// Full path of the `.kicad_mod` file.
    pub source_path: PathBuf,
}

/// One enabled footprint library in the chooser's library list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootprintLibraryInfo {
    /// Library nickname.
    pub nickname: String,
    /// Resolved `.pretty` directory.
    pub path: PathBuf,
    /// Description from the library table.
    pub description: String,
    /// Number of `.kicad_mod` files in the library.
    pub footprint_count: usize,
}

/// Resolved footprint libraries, footprint rows and loading warnings.
#[derive(Debug, Clone, Default)]
pub struct FootprintCatalog {
    libraries: Vec<FootprintLibraryInfo>,
    choices: Vec<FootprintChoice>,
    warnings: Vec<String>,
}

impl FootprintCatalog {
    /// Load project libraries plus user and stock KiCad libraries.
    ///
    /// When `project_table` is `None`, `fp-lib-table` is read from `base`
    /// when present.
    pub fn load(base: &Path, project_table: Option<&LibraryTable>) -> Self {
        let mut warnings = Vec::new();
        let project = match project_table {
            Some(table) => Some(table.clone()),
            None => load_table_optional(
                &base.join(LibraryTableKind::Footprint.file_name()),
                &mut warnings,
            ),
        };
        let user = kicad_config_dir()
            .map(|directory| directory.join(LibraryTableKind::Footprint.file_name()))
            .and_then(|path| load_table_optional(&path, &mut warnings));
        let stock = discover_stock_footprint_table(&mut warnings);
        let mut catalog =
            Self::load_resolved(base, project.as_ref(), user.as_ref(), stock.as_ref());
        catalog.warnings.append(&mut warnings);
        catalog.warnings.sort();
        catalog.warnings.dedup();
        catalog
    }

    /// Load libraries from explicit tables in project, user and stock priority order.
    fn load_resolved(
        base: &Path,
        project: Option<&LibraryTable>,
        user: Option<&LibraryTable>,
        stock: Option<&LibraryTable>,
    ) -> Self {
        let mut builder = CatalogBuilder {
            base,
            seen_libraries: BTreeSet::new(),
            seen_tables: BTreeSet::new(),
            libraries: Vec::new(),
            choices: Vec::new(),
            warnings: Vec::new(),
        };
        for table in [project, user, stock].into_iter().flatten() {
            if table.kind == LibraryTableKind::Footprint {
                builder.process_table(table, 0);
            }
        }
        let mut libraries = builder.libraries;
        libraries.sort_by(|left, right| {
            left.nickname
                .to_lowercase()
                .cmp(&right.nickname.to_lowercase())
                .then_with(|| left.nickname.cmp(&right.nickname))
        });
        let mut choices = builder.choices;
        choices.sort_by(|left, right| {
            left.library_id
                .to_lowercase()
                .cmp(&right.library_id.to_lowercase())
                .then_with(|| left.library_id.cmp(&right.library_id))
        });
        let mut warnings = builder.warnings;
        warnings.sort();
        warnings.dedup();
        Self { libraries, choices, warnings }
    }

    /// Enabled libraries in deterministic nickname order.
    #[must_use]
    pub fn libraries(&self) -> &[FootprintLibraryInfo] {
        &self.libraries
    }

    /// Footprint rows in deterministic library/name order.
    #[must_use]
    pub fn choices(&self) -> &[FootprintChoice] {
        &self.choices
    }

    /// Non-fatal loading warnings in deterministic order.
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Find a footprint by its exact `Library:Name` cache key.
    #[must_use]
    pub fn find(&self, library_id: &str) -> Option<&FootprintChoice> {
        self.choices.iter().find(|choice| choice.library_id == library_id)
    }
}

struct CatalogBuilder<'a> {
    base: &'a Path,
    seen_libraries: BTreeSet<String>,
    seen_tables: BTreeSet<PathBuf>,
    libraries: Vec<FootprintLibraryInfo>,
    choices: Vec<FootprintChoice>,
    warnings: Vec<String>,
}

impl CatalogBuilder<'_> {
    fn process_table(&mut self, table: &LibraryTable, depth: usize) {
        for entry in &table.libraries {
            self.process_entry(entry, depth);
        }
    }

    fn process_entry(&mut self, entry: &LibraryEntry, depth: usize) {
        if entry.name.trim().is_empty() {
            return;
        }
        if entry.library_type.eq_ignore_ascii_case("Table") {
            if depth >= 4 {
                self.warnings
                    .push(format!("footprint library table '{}' is nested too deeply", entry.name));
                return;
            }
            let path = expand_uri(&entry.uri, self.base);
            if !self.seen_tables.insert(path.clone()) {
                return;
            }
            if !path.is_file() {
                self.warnings.push(format!(
                    "footprint library table '{}' was not found at {}",
                    entry.name,
                    path.display()
                ));
                return;
            }
            match LibraryTable::load(&path) {
                Ok(nested) if nested.kind == LibraryTableKind::Footprint => {
                    self.process_table(&nested, depth + 1);
                }
                Ok(_) => self
                    .warnings
                    .push(format!("{} is not a footprint library table", path.display())),
                Err(error) => {
                    self.warnings.push(format!("could not read {}: {error}", path.display()));
                }
            }
            return;
        }
        if !self.seen_libraries.insert(entry.name.clone()) {
            return;
        }
        if entry.disabled || entry.uri.trim().is_empty() {
            return;
        }
        let path = expand_uri(&entry.uri, self.base);
        if !path.is_dir() {
            self.warnings.push(format!(
                "footprint library '{}' was not found at {}",
                entry.name,
                path.display()
            ));
            return;
        }
        let read_dir = match std::fs::read_dir(&path) {
            Ok(read_dir) => read_dir,
            Err(error) => {
                self.warnings
                    .push(format!("could not read footprint library {}: {error}", path.display()));
                return;
            }
        };
        let mut files: Vec<PathBuf> = read_dir
            .flatten()
            .map(|entry| entry.path())
            .filter(|file| {
                file.is_file()
                    && file
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("kicad_mod"))
            })
            .collect();
        files.sort();
        let mut count = 0_usize;
        for file in files {
            let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if stem.is_empty() {
                continue;
            }
            let library_id = format!("{}:{stem}", entry.name);
            self.choices.push(FootprintChoice {
                library: entry.name.clone(),
                name: stem.to_string(),
                library_id,
                source_path: file,
            });
            count += 1;
        }
        self.libraries.push(FootprintLibraryInfo {
            nickname: entry.name.clone(),
            path,
            description: entry.description.clone(),
            footprint_count: count,
        });
    }
}

fn load_table_optional(path: &Path, warnings: &mut Vec<String>) -> Option<LibraryTable> {
    if !path.is_file() {
        return None;
    }
    match LibraryTable::load(path) {
        Ok(table) if table.kind == LibraryTableKind::Footprint => Some(table),
        Ok(_) => {
            warnings.push(format!("{} is not a footprint library table", path.display()));
            None
        }
        Err(error) => {
            warnings.push(format!("could not read {}: {error}", path.display()));
            None
        }
    }
}

/// Description, keywords and electrical pin count from a `.kicad_mod` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FootprintMetadata {
    /// `(descr "...")` text.
    pub description: String,
    /// `(tags "...")` text.
    pub tags: String,
    /// Number of unique electrical numbered pads on copper layers, matching KiCad.
    pub pin_count: u32,
}

/// Read footprint metadata from a `.kicad_mod` file.
pub fn read_footprint_metadata(path: &Path) -> Result<FootprintMetadata, String> {
    let source = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    Ok(parse_footprint_metadata(&source))
}

/// Scan the top-level footprint description, tags and numbered copper pads.
///
/// This mirrors KiCad's `FOOTPRINT::GetNumberedPadCount`: only pads on at
/// least one copper layer count, non-plated through-hole pads are ignored,
/// numbers are numeric or up to two letters followed by digits, and ganged
/// numbers such as `A1_B12` count as two pins.
#[must_use]
pub fn parse_footprint_metadata(source: &str) -> FootprintMetadata {
    let mut metadata = FootprintMetadata::default();
    let mut tokenizer = Tokenizer::new(source);
    let mut depth = 0_usize;
    let mut node_head: Option<String> = None;
    let mut pad_number: Option<String> = None;
    let mut pad_kind: Option<String> = None;
    let mut pad_copper = false;
    let mut in_layers = false;
    let mut depth3_head: Option<String> = None;
    let mut pad_numbers: BTreeSet<String> = BTreeSet::new();
    while let Some(token) = tokenizer.next_token() {
        match token {
            TokenKind::Open => {
                depth += 1;
                if depth == 2 {
                    node_head = None;
                } else if depth == 3 {
                    depth3_head = None;
                }
            }
            TokenKind::Close => {
                if depth == 2 {
                    if node_head.as_deref() == Some("pad") {
                        if pad_copper
                            && pad_kind.as_deref() != Some("np_thru_hole")
                            && let Some(number) = &pad_number
                        {
                            collect_electrical_pad_numbers(number, &mut pad_numbers);
                        }
                        pad_number = None;
                        pad_kind = None;
                        pad_copper = false;
                        in_layers = false;
                        depth3_head = None;
                    }
                    node_head = None;
                } else if depth == 3 {
                    in_layers = false;
                    depth3_head = None;
                }
                depth = depth.saturating_sub(1);
            }
            TokenKind::Text(text) => {
                if depth == 2 {
                    if node_head.is_none() {
                        node_head = Some(text.into_owned());
                    } else {
                        match node_head.as_deref() {
                            Some("descr") => {
                                if metadata.description.is_empty() {
                                    metadata.description = text.into_owned();
                                }
                            }
                            Some("tags") => {
                                if metadata.tags.is_empty() {
                                    metadata.tags = text.into_owned();
                                }
                            }
                            Some("pad") => {
                                if pad_number.is_none() {
                                    pad_number = Some(text.into_owned());
                                } else if pad_kind.is_none() {
                                    pad_kind = Some(text.into_owned());
                                }
                            }
                            _ => {}
                        }
                    }
                } else if depth == 3 && node_head.as_deref() == Some("pad") {
                    if depth3_head.is_none() {
                        if text == "layers" {
                            in_layers = true;
                        }
                        depth3_head = Some(text.into_owned());
                    } else if in_layers && text.ends_with(".Cu") {
                        pad_copper = true;
                    }
                }
            }
        }
    }
    metadata.pin_count = pad_numbers.len() as u32;
    metadata
}

enum TokenKind<'a> {
    Open,
    Close,
    Text(Cow<'a, str>),
}

struct Tokenizer<'a> {
    bytes: &'a [u8],
    source: &'a str,
    index: usize,
}

impl<'a> Tokenizer<'a> {
    fn new(source: &'a str) -> Self {
        Self { bytes: source.as_bytes(), source, index: 0 }
    }

    fn next_token(&mut self) -> Option<TokenKind<'a>> {
        while self.index < self.bytes.len() && self.bytes[self.index].is_ascii_whitespace() {
            self.index += 1;
        }
        if self.index >= self.bytes.len() {
            return None;
        }
        match self.bytes[self.index] {
            b'(' => {
                self.index += 1;
                Some(TokenKind::Open)
            }
            b')' => {
                self.index += 1;
                Some(TokenKind::Close)
            }
            b'"' => {
                self.index += 1;
                match self.read_quoted() {
                    Some(text) => Some(TokenKind::Text(Cow::Owned(text))),
                    None => {
                        self.index = self.bytes.len();
                        None
                    }
                }
            }
            _ => {
                let start = self.index;
                while self.index < self.bytes.len()
                    && !self.bytes[self.index].is_ascii_whitespace()
                    && !matches!(self.bytes[self.index], b'(' | b')' | b'"')
                {
                    self.index += 1;
                }
                Some(TokenKind::Text(Cow::Borrowed(&self.source[start..self.index])))
            }
        }
    }

    fn read_quoted(&mut self) -> Option<String> {
        let mut bytes = Vec::new();
        while self.index < self.bytes.len() {
            match self.bytes[self.index] {
                b'"' => {
                    self.index += 1;
                    return Some(String::from_utf8_lossy(&bytes).into_owned());
                }
                b'\\' => {
                    self.index += 1;
                    if self.index >= self.bytes.len() {
                        return None;
                    }
                    let escaped = match self.bytes[self.index] {
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        other => other,
                    };
                    bytes.push(escaped);
                    self.index += 1;
                }
                byte => {
                    bytes.push(byte);
                    self.index += 1;
                }
            }
        }
        None
    }
}

fn collect_electrical_pad_numbers(number: &str, numbers: &mut BTreeSet<String>) {
    if is_electrical_pad_number(number) {
        numbers.insert(number.to_string());
        return;
    }
    if let Some((first, second)) = number.split_once('_')
        && is_electrical_pad_number(first)
        && is_electrical_pad_number(second)
    {
        numbers.insert(first.to_string());
        numbers.insert(second.to_string());
    }
}

fn is_electrical_pad_number(number: &str) -> bool {
    let bytes = number.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
        index += 1;
    }
    if index > 2 || index == bytes.len() {
        return false;
    }
    bytes[index..].iter().all(u8::is_ascii_digit)
}

/// Unique non-empty pin numbers of a symbol, as used for pin-count filtering.
#[must_use]
pub fn symbol_pin_count(symbol: &core::Symbol) -> u32 {
    let numbers: BTreeSet<&str> = symbol
        .pins
        .iter()
        .map(|pin| pin.number.trim())
        .filter(|number| !number.is_empty())
        .collect();
    u32::try_from(numbers.len()).unwrap_or(u32::MAX)
}

/// Split a symbol's `ki_fp_filters` property into footprint patterns.
#[must_use]
pub fn symbol_footprint_filters(value: &str) -> Vec<String> {
    value.split_whitespace().map(str::to_string).collect()
}

/// Anchored, case-insensitive `*` and `?` wildcard matching, as used by KiCad.
#[must_use]
pub fn wildcard_match(pattern: &str, candidate: &str) -> bool {
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let candidate: Vec<char> = candidate.to_lowercase().chars().collect();
    let mut pattern_index = 0_usize;
    let mut candidate_index = 0_usize;
    let mut star: Option<usize> = None;
    let mut star_candidate = 0_usize;
    while candidate_index < candidate.len() {
        if pattern_index < pattern.len()
            && (pattern[pattern_index] == '?'
                || pattern[pattern_index] == candidate[candidate_index])
        {
            pattern_index += 1;
            candidate_index += 1;
        } else if pattern_index < pattern.len() && pattern[pattern_index] == '*' {
            star = Some(pattern_index);
            star_candidate = candidate_index;
            pattern_index += 1;
        } else if let Some(star_index) = star {
            pattern_index = star_index + 1;
            star_candidate += 1;
            candidate_index = star_candidate;
        } else {
            return false;
        }
    }
    while pattern_index < pattern.len() && pattern[pattern_index] == '*' {
        pattern_index += 1;
    }
    pattern_index == pattern.len()
}

/// Whether a footprint matches one `ki_fp_filters` pattern.
///
/// A pattern that contains `:` is matched against `Library:Name`; other
/// patterns match the footprint name only.
#[must_use]
pub fn choice_matches_filter(choice: &FootprintChoice, pattern: &str) -> bool {
    if pattern.contains(':') {
        wildcard_match(pattern, &choice.library_id)
    } else {
        wildcard_match(pattern, &choice.name)
    }
}

/// Whether a footprint matches any of the symbol's footprint filters.
#[must_use]
pub fn choice_matches_filters(choice: &FootprintChoice, filters: &[String]) -> bool {
    filters.is_empty() || filters.iter().any(|pattern| choice_matches_filter(choice, pattern))
}

/// Whether a footprint matches the chooser search box.
///
/// Search terms are case-insensitive and combine with AND. Each term is either
/// an anchored wildcard pattern when it contains `*` or `?` (matched against
/// the footprint name, or `Library:Name` when it contains `:`), or a substring
/// of `Library:Name` otherwise.
#[must_use]
pub fn choice_matches_query(choice: &FootprintChoice, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let library_id = choice.library_id.to_lowercase();
    let name = choice.name.to_lowercase();
    for term in query.split_whitespace() {
        if term.contains('*') || term.contains('?') {
            let target = if term.contains(':') { library_id.as_str() } else { name.as_str() };
            if !wildcard_match(term, target) {
                return false;
            }
        } else if !library_id.contains(term) {
            return false;
        }
    }
    true
}

/// Layer of a footprint preview item, used to pick its KiCad canvas colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PreviewLayer {
    /// Front copper (`F.Cu`).
    FrontCopper,
    /// Back copper (`B.Cu`).
    BackCopper,
    /// Inner copper layer (`In1.Cu` through `In30.Cu`).
    InnerCopper(u8),
    /// Front silkscreen (`F.SilkS`).
    FrontSilk,
    /// Back silkscreen (`B.SilkS`).
    BackSilk,
    /// Front fabrication (`F.Fab`).
    FrontFab,
    /// Back fabrication (`B.Fab`).
    BackFab,
    /// Front courtyard (`F.CrtYd`).
    FrontCourtyard,
    /// Back courtyard (`B.CrtYd`).
    BackCourtyard,
    /// Front solder mask (`F.Mask`).
    FrontMask,
    /// Back solder mask (`B.Mask`).
    BackMask,
    /// Front solder paste (`F.Paste`).
    FrontPaste,
    /// Back solder paste (`B.Paste`).
    BackPaste,
    /// Front adhesive (`F.Adhes`).
    FrontAdhesive,
    /// Back adhesive (`B.Adhes`).
    BackAdhesive,
    /// Board outline (`Edge.Cuts`).
    EdgeCuts,
    /// Board margin (`Margin`).
    Margin,
    /// Drawing sheet user layer (`Dwgs.User`).
    UserDrawings,
    /// Comment user layer (`Cmts.User`).
    UserComments,
    /// Engineering change user layer 1 (`Eco1.User`).
    UserEco1,
    /// Engineering change user layer 2 (`Eco2.User`).
    UserEco2,
    /// Numbered user layer (`User.1` through `User.45`).
    User(u8),
    /// Layer without a dedicated preview colour.
    Other,
}

/// Whole-footprint preview geometry for the chooser canvas.
#[derive(Debug, Clone)]
pub struct FootprintPreview {
    /// Bounds as `[min_x, min_y, max_x, max_y]` in millimetres.
    pub bounds: [f64; 4],
    /// Pads in footprint-local millimetres.
    pub pads: Vec<PreviewPad>,
    /// Footprint graphics in footprint-local millimetres.
    pub graphics: Vec<PreviewGraphic>,
    /// Visible footprint texts in footprint-local millimetres.
    pub texts: Vec<PreviewText>,
}

/// One pad in a footprint preview.
#[derive(Debug, Clone)]
pub struct PreviewPad {
    /// Copper shape outline in footprint-local millimetres.
    pub outline: Vec<[f64; 2]>,
    /// Layers the pad draws on.
    pub layers: Vec<PreviewLayer>,
    /// Drill hole when the pad has one.
    pub hole: Option<PreviewHole>,
}

/// Drill hole of a preview pad in footprint-local millimetres.
#[derive(Debug, Clone)]
pub struct PreviewHole {
    /// Drill outline in footprint-local millimetres.
    pub outline: Vec<[f64; 2]>,
    /// Whether the hole is plated.
    pub plated: bool,
}

/// Shape of a footprint preview graphic.
#[derive(Debug, Clone)]
pub enum PreviewGraphicShape {
    /// Straight line segment.
    Line {
        /// Start point in millimetres.
        start: [f64; 2],
        /// End point in millimetres.
        end: [f64; 2],
    },
    /// Axis-aligned rectangle.
    Rect {
        /// First corner in millimetres.
        start: [f64; 2],
        /// Opposite corner in millimetres.
        end: [f64; 2],
    },
    /// Circle.
    Circle {
        /// Centre in millimetres.
        center: [f64; 2],
        /// Radius in millimetres.
        radius: f64,
    },
    /// Circular arc through three points.
    Arc {
        /// Start point in millimetres.
        start: [f64; 2],
        /// Point on the arc in millimetres.
        mid: [f64; 2],
        /// End point in millimetres.
        end: [f64; 2],
    },
    /// Closed polygon.
    Polygon {
        /// Corner points in millimetres.
        points: Vec<[f64; 2]>,
    },
}

/// One line, shape or polygon in a footprint preview.
#[derive(Debug, Clone)]
pub struct PreviewGraphic {
    /// Outline geometry in footprint-local millimetres.
    pub shape: PreviewGraphicShape,
    /// Layer the graphic draws on.
    pub layer: PreviewLayer,
    /// Stroke width in millimetres.
    pub width: f64,
    /// Whether the shape is filled.
    pub filled: bool,
}

/// One visible text in a footprint preview.
#[derive(Debug, Clone)]
pub struct PreviewText {
    /// Text with reference and value placeholders expanded.
    pub text: String,
    /// Anchor point in footprint-local millimetres.
    pub position: [f64; 2],
    /// Counter-clockwise rotation in degrees.
    pub rotation: f64,
    /// Font height in millimetres.
    pub height: f64,
    /// Layer the text draws on.
    pub layer: PreviewLayer,
}

/// Load a footprint preview from a `.kicad_mod` file.
pub fn read_footprint_preview(path: &Path) -> Result<FootprintPreview, String> {
    let source = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    parse_footprint_preview(&source)
        .ok_or_else(|| format!("could not read {}: malformed footprint", path.display()))
}

fn parse_footprint_preview(source: &str) -> Option<FootprintPreview> {
    let root = parse_preview_node(source)?;
    let items = root.items()?;
    if !matches!(items.first()?.atom()?, "footprint" | "module") {
        return None;
    }
    let reference = preview_field(items, "Reference", "reference");
    let value = preview_field(items, "Value", "value");
    let mut pads = Vec::new();
    let mut graphics = Vec::new();
    for child in items.iter().skip(1) {
        let Some(child_items) = child.items() else {
            continue;
        };
        match child_items.first().and_then(PreviewNode::atom) {
            Some("pad") => {
                if let Some(pad) = parse_preview_pad(child_items) {
                    pads.push(pad);
                }
            }
            Some("fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly") => {
                if let Some(graphic) = parse_preview_graphic(child_items) {
                    graphics.push(graphic);
                }
            }
            _ => {}
        }
    }
    let texts = parse_preview_texts(items, &reference, &value);
    let bounds = preview_bounds(&pads, &graphics);
    Some(FootprintPreview { bounds, pads, graphics, texts })
}

/// Parsed S-expression node of a footprint preview.
#[derive(Debug, Clone)]
enum PreviewNode {
    Text(String),
    List(Vec<PreviewNode>),
}

impl PreviewNode {
    fn atom(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::List(_) => None,
        }
    }

    fn items(&self) -> Option<&[PreviewNode]> {
        match self {
            Self::Text(_) => None,
            Self::List(items) => Some(items),
        }
    }
}

fn parse_preview_node(source: &str) -> Option<PreviewNode> {
    let mut tokenizer = Tokenizer::new(source);
    let mut stack: Vec<Vec<PreviewNode>> = vec![Vec::new()];
    while let Some(token) = tokenizer.next_token() {
        match token {
            TokenKind::Open => stack.push(Vec::new()),
            TokenKind::Close => {
                if stack.len() < 2 {
                    return None;
                }
                let items = stack.pop()?;
                stack.last_mut()?.push(PreviewNode::List(items));
            }
            TokenKind::Text(text) => stack.last_mut()?.push(PreviewNode::Text(text.into_owned())),
        }
    }
    if stack.len() != 1 {
        return None;
    }
    let mut nodes = stack.pop()?;
    (nodes.len() == 1).then(|| nodes.remove(0))
}

fn preview_child<'a>(node: &'a [PreviewNode], name: &str) -> Option<&'a [PreviewNode]> {
    node.iter().skip(1).find_map(|item| {
        let items = item.items()?;
        (items.first()?.atom()? == name).then_some(items)
    })
}

fn preview_children<'a>(node: &'a [PreviewNode], name: &str) -> Vec<&'a [PreviewNode]> {
    node.iter()
        .skip(1)
        .filter_map(|item| {
            let items = item.items()?;
            (items.first()?.atom()? == name).then_some(items)
        })
        .collect()
}

fn preview_number(node: &[PreviewNode], index: usize) -> Option<f64> {
    let value = node.get(index)?.atom()?.parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn preview_point(node: &[PreviewNode]) -> Option<[f64; 2]> {
    Some([preview_number(node, 1)?, preview_number(node, 2)?])
}

fn preview_layer(name: &str) -> PreviewLayer {
    match name {
        "F.Cu" => PreviewLayer::FrontCopper,
        "B.Cu" => PreviewLayer::BackCopper,
        "F.SilkS" | "F.Silkscreen" => PreviewLayer::FrontSilk,
        "B.SilkS" | "B.Silkscreen" => PreviewLayer::BackSilk,
        "F.Fab" => PreviewLayer::FrontFab,
        "B.Fab" => PreviewLayer::BackFab,
        "F.CrtYd" => PreviewLayer::FrontCourtyard,
        "B.CrtYd" => PreviewLayer::BackCourtyard,
        "F.Mask" => PreviewLayer::FrontMask,
        "B.Mask" => PreviewLayer::BackMask,
        "F.Paste" => PreviewLayer::FrontPaste,
        "B.Paste" => PreviewLayer::BackPaste,
        "F.Adhes" => PreviewLayer::FrontAdhesive,
        "B.Adhes" => PreviewLayer::BackAdhesive,
        "Edge.Cuts" => PreviewLayer::EdgeCuts,
        "Margin" => PreviewLayer::Margin,
        "Dwgs.User" | "User.Drawings" => PreviewLayer::UserDrawings,
        "Cmts.User" | "User.Comments" => PreviewLayer::UserComments,
        "Eco1.User" | "User.Eco1" => PreviewLayer::UserEco1,
        "Eco2.User" | "User.Eco2" => PreviewLayer::UserEco2,
        other => {
            if let Some(index) = other
                .strip_prefix("In")
                .and_then(|rest| rest.strip_suffix(".Cu"))
                .and_then(|index| index.parse::<u8>().ok())
                && (1..=30).contains(&index)
            {
                return PreviewLayer::InnerCopper(index);
            }
            if let Some(index) =
                other.strip_prefix("User.").and_then(|rest| rest.parse::<u8>().ok())
                && (1..=45).contains(&index)
            {
                return PreviewLayer::User(index);
            }
            PreviewLayer::Other
        }
    }
}

fn expand_preview_pad_layer(name: &str) -> Vec<PreviewLayer> {
    match name {
        "*.Cu" | "F&B.Cu" => vec![PreviewLayer::FrontCopper, PreviewLayer::BackCopper],
        "*.Mask" | "F&B.Mask" => vec![PreviewLayer::FrontMask, PreviewLayer::BackMask],
        "*.Paste" | "F&B.Paste" => vec![PreviewLayer::FrontPaste, PreviewLayer::BackPaste],
        "*.SilkS" | "*.Silkscreen" | "F&B.SilkS" | "F&B.Silkscreen" => {
            vec![PreviewLayer::FrontSilk, PreviewLayer::BackSilk]
        }
        "*.Adhes" | "F&B.Adhes" => {
            vec![PreviewLayer::FrontAdhesive, PreviewLayer::BackAdhesive]
        }
        _ => vec![preview_layer(name)],
    }
}

fn parse_preview_pad_layers(node: &[PreviewNode]) -> Vec<PreviewLayer> {
    let mut layers = Vec::new();
    if let Some(list) = preview_child(node, "layers") {
        for item in list.iter().skip(1) {
            if let Some(name) = item.atom() {
                layers.extend(expand_preview_pad_layer(name));
            }
        }
    }
    if layers.is_empty() {
        layers.push(PreviewLayer::FrontCopper);
    }
    layers.sort();
    layers.dedup();
    layers
}

fn rotate_preview_point(point: [f64; 2], degrees: f64) -> [f64; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [point[0] * cos + point[1] * sin, -point[0] * sin + point[1] * cos]
}

fn ellipse_preview_points(half_width: f64, half_height: f64, segments: usize) -> Vec<[f64; 2]> {
    (0..segments)
        .map(|index| {
            let angle = std::f64::consts::TAU * index as f64 / segments as f64;
            [half_width * angle.cos(), half_height * angle.sin()]
        })
        .collect()
}

fn oval_preview_points(width: f64, height: f64) -> Vec<[f64; 2]> {
    let half_width = width / 2.0;
    let half_height = height / 2.0;
    let radius = half_width.min(half_height);
    let (offset_x, offset_y) = if half_width >= half_height {
        (half_width - radius, 0.0)
    } else {
        (0.0, half_height - radius)
    };
    let mut points = Vec::new();
    for index in 0..=12 {
        let angle = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * index as f64 / 12.0;
        points.push([offset_x + radius * angle.cos(), offset_y + radius * angle.sin()]);
    }
    for index in 0..=12 {
        let angle = std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * index as f64 / 12.0;
        points.push([-offset_x + radius * angle.cos(), -offset_y + radius * angle.sin()]);
    }
    points
}

fn roundrect_preview_points(width: f64, height: f64, radius: f64) -> Vec<[f64; 2]> {
    let half_width = width / 2.0;
    let half_height = height / 2.0;
    let radius = radius.clamp(0.0, half_width.min(half_height));
    if radius <= 0.0 {
        return vec![
            [-half_width, -half_height],
            [half_width, -half_height],
            [half_width, half_height],
            [-half_width, half_height],
        ];
    }
    let inner_x = (half_width - radius).max(0.0);
    let inner_y = (half_height - radius).max(0.0);
    let mut points = Vec::with_capacity(28);
    for (center_x, center_y, start) in [
        (inner_x, inner_y, 0.0_f64),
        (-inner_x, inner_y, std::f64::consts::FRAC_PI_2),
        (-inner_x, -inner_y, std::f64::consts::PI),
        (inner_x, -inner_y, 3.0 * std::f64::consts::FRAC_PI_2),
    ] {
        for step in 0..=6 {
            let angle = start + std::f64::consts::FRAC_PI_2 * step as f64 / 6.0;
            points.push([center_x + radius * angle.cos(), center_y + radius * angle.sin()]);
        }
    }
    points
}

fn parse_preview_pad_shape(
    shape: &str,
    width: f64,
    height: f64,
    node: &[PreviewNode],
) -> Vec<[f64; 2]> {
    let half_width = width / 2.0;
    let half_height = height / 2.0;
    match shape {
        "circle" | "ellipse" => ellipse_preview_points(half_width, half_height, 24),
        "oval" => oval_preview_points(width, height),
        "roundrect" | "roundrect_chamfered" => {
            let ratio = preview_child(node, "roundrect_rratio")
                .and_then(|ratio| preview_number(ratio, 1))
                .map_or(0.25, |ratio| ratio.clamp(0.0, 0.5));
            roundrect_preview_points(width, height, ratio * width.min(height))
        }
        "trapezoid" => {
            let (delta_x, delta_y) = preview_child(node, "rect_delta")
                .and_then(|delta| Some((preview_number(delta, 1)?, preview_number(delta, 2)?)))
                .unwrap_or((0.0, 0.0));
            let dx = (delta_x / 2.0).clamp(-half_width, half_width);
            let dy = (delta_y / 2.0).clamp(-half_height, half_height);
            vec![
                [-half_width + dx, -half_height - dy],
                [half_width - dx, -half_height + dy],
                [half_width + dx, half_height - dy],
                [-half_width - dx, half_height + dy],
            ]
        }
        _ => vec![
            [-half_width, -half_height],
            [half_width, -half_height],
            [half_width, half_height],
            [-half_width, half_height],
        ],
    }
}

fn parse_preview_drill(node: &[PreviewNode]) -> Option<(f64, f64, [f64; 2])> {
    let drill = preview_child(node, "drill")?;
    let mut oval = false;
    let mut sizes = Vec::new();
    let mut offset = [0.0, 0.0];
    for item in drill.iter().skip(1) {
        match item {
            PreviewNode::Text(text) if text == "oval" => oval = true,
            PreviewNode::Text(text) => {
                if let Ok(value) = text.parse::<f64>()
                    && value.is_finite()
                    && value > 0.0
                {
                    sizes.push(value);
                }
            }
            PreviewNode::List(_) => {
                if let Some(items) = item.items()
                    && items.first().and_then(PreviewNode::atom) == Some("offset")
                    && let (Some(x), Some(y)) = (preview_number(items, 1), preview_number(items, 2))
                {
                    offset = [x, y];
                }
            }
        }
    }
    let width = *sizes.first()?;
    let height = if oval { sizes.get(1).copied().unwrap_or(width) } else { width };
    Some((width, height, offset))
}

fn parse_preview_pad(node: &[PreviewNode]) -> Option<PreviewPad> {
    let kind = node.get(2)?.atom()?;
    let shape = node.get(3)?.atom()?;
    let at = preview_child(node, "at")?;
    let center = preview_point(at)?;
    let rotation = preview_number(at, 3).unwrap_or(0.0);
    let size = preview_child(node, "size")?;
    let width = preview_number(size, 1)?;
    let height = preview_number(size, 2)?;
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let drill = parse_preview_drill(node);
    let offset = drill.map_or([0.0, 0.0], |(_, _, offset)| offset);
    let rotated_offset = rotate_preview_point(offset, rotation);
    let shape_center = [center[0] + rotated_offset[0], center[1] + rotated_offset[1]];
    let outline = parse_preview_pad_shape(shape, width, height, node)
        .into_iter()
        .map(|point| {
            let rotated = rotate_preview_point(point, rotation);
            [shape_center[0] + rotated[0], shape_center[1] + rotated[1]]
        })
        .collect();
    let hole = drill.map(|(drill_width, drill_height, _)| {
        let local = if (drill_width - drill_height).abs() < 1e-9 {
            ellipse_preview_points(drill_width / 2.0, drill_height / 2.0, 24)
        } else {
            oval_preview_points(drill_width, drill_height)
        };
        let outline = local
            .into_iter()
            .map(|point| {
                let rotated = rotate_preview_point(point, rotation);
                [center[0] + rotated[0], center[1] + rotated[1]]
            })
            .collect();
        PreviewHole { outline, plated: kind != "np_thru_hole" }
    });
    let mut layers = parse_preview_pad_layers(node);
    if kind == "np_thru_hole"
        && let Some((drill_width, drill_height, drill_offset)) = drill
        && drill_offset[0].abs() < 1e-9
        && drill_offset[1].abs() < 1e-9
        && drill_width >= width - 1e-9
        && drill_height >= height - 1e-9
    {
        layers.clear();
    }
    Some(PreviewPad { outline, layers, hole })
}

fn parse_preview_graphic(node: &[PreviewNode]) -> Option<PreviewGraphic> {
    let head = node.first()?.atom()?;
    let layer = preview_layer(preview_child(node, "layer")?.get(1)?.atom()?);
    let width = preview_child(node, "stroke")
        .and_then(|stroke| preview_child(stroke, "width"))
        .and_then(|width| preview_number(width, 1))
        .or_else(|| preview_child(node, "width").and_then(|width| preview_number(width, 1)))
        .map_or(0.15, |width| width.max(0.0));
    let filled = preview_child(node, "fill")
        .and_then(|fill| fill.get(1))
        .and_then(PreviewNode::atom)
        .is_some_and(|value| !matches!(value, "no" | "none" | "false"));
    let shape = match head {
        "fp_line" => PreviewGraphicShape::Line {
            start: preview_point(preview_child(node, "start")?)?,
            end: preview_point(preview_child(node, "end")?)?,
        },
        "fp_rect" => PreviewGraphicShape::Rect {
            start: preview_point(preview_child(node, "start")?)?,
            end: preview_point(preview_child(node, "end")?)?,
        },
        "fp_circle" => {
            let center = preview_point(preview_child(node, "center")?)?;
            let end = preview_point(preview_child(node, "end")?)?;
            let radius = ((end[0] - center[0]).powi(2) + (end[1] - center[1]).powi(2)).sqrt();
            PreviewGraphicShape::Circle { center, radius }
        }
        "fp_arc" => PreviewGraphicShape::Arc {
            start: preview_point(preview_child(node, "start")?)?,
            mid: preview_point(preview_child(node, "mid")?)?,
            end: preview_point(preview_child(node, "end")?)?,
        },
        "fp_poly" => {
            let pts = preview_child(node, "pts")?;
            let points: Vec<[f64; 2]> =
                preview_children(pts, "xy").iter().filter_map(|xy| preview_point(xy)).collect();
            if points.len() < 2 {
                return None;
            }
            PreviewGraphicShape::Polygon { points }
        }
        _ => return None,
    };
    Some(PreviewGraphic { shape, layer, width, filled })
}

fn preview_hidden(node: &[PreviewNode]) -> bool {
    if node.iter().any(|item| item.atom() == Some("hide")) {
        return true;
    }
    preview_child(node, "hide")
        .is_some_and(|hide| hide.get(1).and_then(PreviewNode::atom) != Some("no"))
}

fn preview_field(node: &[PreviewNode], property: &str, fp_text: &str) -> String {
    for child in node.iter().skip(1) {
        let Some(items) = child.items() else {
            continue;
        };
        let head = items.first().and_then(PreviewNode::atom);
        let matches = match head {
            Some("property") => items.get(1).and_then(PreviewNode::atom) == Some(property),
            Some("fp_text") => items.get(1).and_then(PreviewNode::atom) == Some(fp_text),
            _ => false,
        };
        if matches && let Some(value) = items.get(2).and_then(PreviewNode::atom) {
            return value.to_string();
        }
    }
    String::new()
}

fn parse_preview_texts(node: &[PreviewNode], reference: &str, value: &str) -> Vec<PreviewText> {
    let mut texts = Vec::new();
    for child in node.iter().skip(1) {
        let Some(items) = child.items() else {
            continue;
        };
        let head = items.first().and_then(PreviewNode::atom);
        let raw_text = match head {
            Some("property") => match items.get(2).and_then(PreviewNode::atom) {
                Some(text) => text,
                None => continue,
            },
            Some("fp_text") => {
                if !matches!(
                    items.get(1).and_then(PreviewNode::atom),
                    Some("reference" | "value" | "user")
                ) {
                    continue;
                }
                match items.get(2).and_then(PreviewNode::atom) {
                    Some(text) => text,
                    None => continue,
                }
            }
            _ => continue,
        };
        if raw_text.is_empty() || preview_hidden(items) {
            continue;
        }
        let Some(at) = preview_child(items, "at") else {
            continue;
        };
        let Some(position) = preview_point(at) else {
            continue;
        };
        let Some(layer) = preview_child(items, "layer").and_then(|layer| layer.get(1)) else {
            continue;
        };
        let Some(layer) = layer.atom() else {
            continue;
        };
        let height = preview_child(items, "effects")
            .and_then(|effects| preview_child(effects, "font"))
            .and_then(|font| preview_child(font, "size"))
            .and_then(|size| preview_number(size, 1))
            .filter(|height| *height > 0.0)
            .unwrap_or(1.0);
        let text = raw_text.replace("${REFERENCE}", reference).replace("${VALUE}", value);
        if text.is_empty() {
            continue;
        }
        texts.push(PreviewText {
            text,
            position,
            rotation: preview_number(at, 3).unwrap_or(0.0),
            height,
            layer: preview_layer(layer),
        });
    }
    texts
}

fn preview_arc_points(start: [f64; 2], mid: [f64; 2], end: [f64; 2]) -> Vec<[f64; 2]> {
    let d = 2.0
        * (start[0] * (mid[1] - end[1])
            + mid[0] * (end[1] - start[1])
            + end[0] * (start[1] - mid[1]));
    if d.abs() < 1e-9 {
        return vec![start, mid, end];
    }
    let start_sq = start[0] * start[0] + start[1] * start[1];
    let mid_sq = mid[0] * mid[0] + mid[1] * mid[1];
    let end_sq = end[0] * end[0] + end[1] * end[1];
    let center = [
        (start_sq * (mid[1] - end[1])
            + mid_sq * (end[1] - start[1])
            + end_sq * (start[1] - mid[1]))
            / d,
        (start_sq * (end[0] - mid[0])
            + mid_sq * (start[0] - end[0])
            + end_sq * (mid[0] - start[0]))
            / d,
    ];
    let angle = |point: [f64; 2]| (point[1] - center[1]).atan2(point[0] - center[0]);
    let start_angle = angle(start);
    let mid_angle = angle(mid);
    let end_angle = angle(end);
    let tau = std::f64::consts::TAU;
    let mut sweep = (end_angle - start_angle).rem_euclid(tau);
    if sweep <= 1e-9 {
        sweep = tau;
    }
    let mid_sweep = (mid_angle - start_angle).rem_euclid(tau);
    if mid_sweep > sweep {
        sweep -= tau;
    }
    let radius = ((start[0] - center[0]).powi(2) + (start[1] - center[1]).powi(2)).sqrt();
    let segments = 32usize;
    (0..=segments)
        .map(|index| {
            let theta = start_angle + sweep * index as f64 / segments as f64;
            [center[0] + radius * theta.cos(), center[1] + radius * theta.sin()]
        })
        .collect()
}

fn preview_bounds(pads: &[PreviewPad], graphics: &[PreviewGraphic]) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut include = |point: [f64; 2], margin: f64| {
        min_x = min_x.min(point[0] - margin);
        max_x = max_x.max(point[0] + margin);
        min_y = min_y.min(point[1] - margin);
        max_y = max_y.max(point[1] + margin);
    };
    for pad in pads {
        for point in &pad.outline {
            include(*point, 0.0);
        }
        if let Some(hole) = &pad.hole {
            for point in &hole.outline {
                include(*point, 0.0);
            }
        }
    }
    for graphic in graphics {
        let half = graphic.width / 2.0;
        match &graphic.shape {
            PreviewGraphicShape::Line { start, end } | PreviewGraphicShape::Rect { start, end } => {
                include(*start, half);
                include(*end, half);
            }
            PreviewGraphicShape::Circle { center, radius } => {
                include([center[0] - radius, center[1] - radius], half);
                include([center[0] + radius, center[1] + radius], half);
            }
            PreviewGraphicShape::Arc { start, mid, end } => {
                for point in preview_arc_points(*start, *mid, *end) {
                    include(point, half);
                }
            }
            PreviewGraphicShape::Polygon { points } => {
                for point in points {
                    include(*point, half);
                }
            }
        }
    }
    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        [min_x, min_y, max_x, max_y]
    } else {
        [-1.0, -1.0, 1.0, 1.0]
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.trim().is_empty())
}

fn config_home() -> Option<PathBuf> {
    non_empty_env("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| non_empty_env("HOME").map(|home| PathBuf::from(home).join(".config")))
}

fn kicad_config_dir() -> Option<PathBuf> {
    let base = if let Some(value) = non_empty_env("KICAD_CONFIG_HOME") {
        PathBuf::from(value)
    } else {
        config_home()?.join("kicad")
    };
    Some(base.join("10.0"))
}

fn default_stock_footprints_dir() -> Option<PathBuf> {
    for variable in ["KICAD10_FOOTPRINT_DIR", "KICAD_FOOTPRINT_DIR"] {
        if let Some(value) = non_empty_env(variable) {
            return Some(PathBuf::from(value));
        }
    }
    for template_dir in default_template_dirs() {
        if let Some(root) = template_dir.parent() {
            let candidate = root.join("footprints");
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    for root in ["/usr/share/kicad", "/usr/local/share/kicad"] {
        let candidate = PathBuf::from(root).join("footprints");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

fn default_template_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for variable in ["KICAD10_TEMPLATE_DIR", "KICAD_TEMPLATE_DIR"] {
        if let Some(value) = non_empty_env(variable) {
            push_unique(&mut dirs, PathBuf::from(value));
        }
    }
    for variable in ["KICAD10_FOOTPRINT_DIR", "KICAD_FOOTPRINT_DIR"] {
        if let Some(value) = non_empty_env(variable)
            && let Some(parent) = PathBuf::from(value).parent()
        {
            push_unique(&mut dirs, parent.join("template"));
        }
    }
    if let Some(value) = non_empty_env("KICAD_LIBRARY_DATA") {
        push_unique(&mut dirs, PathBuf::from(value).join("template"));
    }
    if let Some(value) = non_empty_env("APPDIR") {
        push_unique(&mut dirs, PathBuf::from(value).join("share/kicad/template"));
    }
    for root in ["/usr/share/kicad", "/usr/local/share/kicad"] {
        push_unique(&mut dirs, PathBuf::from(root).join("template"));
    }
    dirs
}

fn push_unique(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if !paths.contains(&path) {
        paths.push(path);
    }
}

fn discover_stock_footprint_table(warnings: &mut Vec<String>) -> Option<LibraryTable> {
    let stock_footprints = default_stock_footprints_dir();
    for template_dir in default_template_dirs() {
        let table_path = template_dir.join(LibraryTableKind::Footprint.file_name());
        if !table_path.is_file() {
            continue;
        }
        match LibraryTable::load(&table_path) {
            Ok(table) if table.kind == LibraryTableKind::Footprint => {
                let root = template_dir.parent().unwrap_or(&template_dir);
                let mut resolved = LibraryTable::new(LibraryTableKind::Footprint);
                resolved.version = table.version.clone();
                resolved.preserved = table.preserved.clone();
                for entry in &table.libraries {
                    if entry.disabled || entry.name.trim().is_empty() || entry.uri.trim().is_empty()
                    {
                        continue;
                    }
                    let path = expand_uri_with_stock(&entry.uri, root, stock_footprints.as_deref());
                    if !path.is_dir() {
                        continue;
                    }
                    let mut entry = entry.clone();
                    entry.uri = path.display().to_string();
                    resolved.libraries.push(entry);
                }
                if !resolved.libraries.is_empty() {
                    return Some(resolved);
                }
            }
            Ok(_) => {
                warnings.push(format!("{} is not a footprint library table", table_path.display()))
            }
            Err(error) => {
                warnings.push(format!("could not read {}: {error}", table_path.display()))
            }
        }
    }
    let directory = stock_footprints?;
    let read_dir = std::fs::read_dir(&directory).ok()?;
    let mut directories: Vec<PathBuf> =
        read_dir.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
    directories.sort();
    let mut table = LibraryTable::new(LibraryTableKind::Footprint);
    for path in directories {
        if path.extension().and_then(|extension| extension.to_str()) != Some("pretty") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        table.libraries.push(LibraryEntry::new(stem, path.display().to_string()));
    }
    (!table.libraries.is_empty()).then_some(table)
}

fn expand_uri(uri: &str, project_base: &Path) -> PathBuf {
    expand_uri_with_stock(uri, project_base, default_stock_footprints_dir().as_deref())
}

fn expand_uri_with_stock(uri: &str, base: &Path, stock_footprints: Option<&Path>) -> PathBuf {
    let expanded = expand_variables(uri, base, stock_footprints);
    let path = PathBuf::from(expanded);
    if path.is_absolute() { path } else { base.join(path) }
}

fn expand_variables(uri: &str, project_base: &Path, stock_footprints: Option<&Path>) -> String {
    let mut output = String::new();
    let mut rest = uri;
    while let Some(index) = rest.find('$') {
        output.push_str(&rest[..index]);
        let after = &rest[index + 1..];
        let (name, consumed) = if let Some(braced) = after.strip_prefix('{') {
            match braced.find('}') {
                Some(end) => (&braced[..end], end + 2),
                None => {
                    output.push_str(&rest[index..]);
                    return output;
                }
            }
        } else {
            let length = after
                .bytes()
                .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                .count();
            if length == 0 {
                output.push('$');
                rest = after;
                continue;
            }
            (&after[..length], length)
        };
        let value = if name == "KIPRJMOD" {
            Some(project_base.display().to_string())
        } else if matches!(name, "KICAD10_FOOTPRINT_DIR" | "KICAD_FOOTPRINT_DIR") {
            non_empty_env(name).or_else(|| stock_footprints.map(|path| path.display().to_string()))
        } else {
            non_empty_env(name)
        };
        if let Some(value) = value {
            output.push_str(&value);
        } else {
            output.push_str(&rest[index..index + 1 + consumed]);
        }
        rest = &rest[index + 1 + consumed..];
    }
    output.push_str(rest);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_footprint(directory: &Path, file_name: &str, body: &str) -> PathBuf {
        std::fs::create_dir_all(directory).expect("create library directory");
        let path = directory.join(file_name);
        std::fs::write(&path, body).expect("write footprint");
        path
    }

    fn minimal_footprint(name: &str, description: &str, tags: &str, pads: &str) -> String {
        let escape = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
        format!(
            "(footprint \"{}\" (version 20240108) (generator \"test\")\n  (layer \"F.Cu\")\n  (descr \"{}\")\n  (tags \"{}\")\n{pads})\n",
            escape(name),
            escape(description),
            escape(tags)
        )
    }

    #[test]
    fn metadata_scan_reads_description_tags_and_kicad_pin_count() {
        let pads = r#"
  (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask"))
  (pad "2" thru_hole circle (at 1 0) (size 1 1) (layers "*.Cu" "*.Mask"))
  (pad "MP" smd rect (at 0 2) (size 1 1) (layers "F.Cu"))
  (pad "" smd rect (at 0 3) (size 1 1) (layers "F.Cu"))
  (pad "3" np_thru_hole circle (at 0 0) (size 2 2) (layers "*.Cu" "*.Mask"))
  (pad "9" smd rect (at 0 4) (size 1 1) (layers "F.Mask"))
  (pad "A1_B12" thru_hole rect (at 2 0) (size 1 1) (layers "F.Cu" "B.Cu"))
"#;
        let metadata = parse_footprint_metadata(&minimal_footprint(
            "Test",
            "Test footprint \"quoted\"",
            "test tag",
            pads,
        ));
        assert_eq!(metadata.description, "Test footprint \"quoted\"");
        assert_eq!(metadata.tags, "test tag");
        assert_eq!(metadata.pin_count, 4);
    }

    #[test]
    fn metadata_scan_handles_malformed_and_empty_input() {
        let metadata = parse_footprint_metadata("(footprint \"Broken\" (descr \"unterminated");
        assert!(metadata.description.is_empty());
        assert_eq!(metadata.pin_count, 0);
        assert_eq!(parse_footprint_metadata(""), FootprintMetadata::default());
    }

    #[test]
    fn wildcard_match_is_anchored_and_case_insensitive() {
        assert!(wildcard_match("R_*", "r_0402_1005metric"));
        assert!(wildcard_match("*SOT-23*", "Package_TO_SOT_SMD:SOT-23"));
        assert!(wildcard_match("SOT-23?", "SOT-235"));
        assert!(!wildcard_match("SOT-23?", "SOT-23-5"));
        assert!(!wildcard_match("R_*", "C_R_0402"));
        assert!(!wildcard_match("R_0402", "R_0402_1005Metric"));
        assert!(wildcard_match("*", "anything"));
        assert!(wildcard_match("a*b*c", "aXXbYYc"));
        assert!(!wildcard_match("a*b*c", "aXXbYY"));
    }

    #[test]
    fn filters_match_name_or_library_and_query_uses_substring_or_wildcard() {
        let choice = FootprintChoice {
            library: "Resistor_SMD".to_string(),
            name: "R_0402_1005Metric".to_string(),
            library_id: "Resistor_SMD:R_0402_1005Metric".to_string(),
            source_path: PathBuf::from("fixture.kicad_mod"),
        };
        assert!(choice_matches_filter(&choice, "R_0402*"));
        assert!(choice_matches_filter(&choice, "r_0402_1005metric"));
        assert!(choice_matches_filter(&choice, "resistor_smd:r_*"));
        assert!(!choice_matches_filter(&choice, "Capacitor_SMD:C_*"));
        assert!(choice_matches_filters(
            &choice,
            &["C_*".to_string(), "Resistor_SMD:R_*".to_string()]
        ));
        assert!(!choice_matches_filters(&choice, &["C_*".to_string()]));
        assert!(choice_matches_filters(&choice, &[]));
        assert!(choice_matches_query(&choice, "resistor r_0402"));
        assert!(choice_matches_query(&choice, "SMD:R_0402"));
        assert!(choice_matches_query(&choice, "R_0402*"));
        assert!(choice_matches_query(&choice, "Resistor_SMD:R_*"));
        assert!(!choice_matches_query(&choice, "capacitor"));
        assert!(!choice_matches_query(&choice, "R_99*"));
        assert!(choice_matches_query(&choice, ""));
    }

    #[test]
    fn symbol_pin_count_uses_unique_non_empty_pin_numbers() {
        let symbol = core::Symbol {
            pins: vec![
                core::Pin { number: "1".to_string(), ..core::Pin::default() },
                core::Pin { number: "2".to_string(), ..core::Pin::default() },
                core::Pin { number: "2".to_string(), ..core::Pin::default() },
                core::Pin { number: String::new(), ..core::Pin::default() },
            ],
            ..core::Symbol::default()
        };
        assert_eq!(symbol_pin_count(&symbol), 2);
        assert_eq!(symbol_footprint_filters("R_* C_*  "), vec!["R_*", "C_*"]);
        assert!(symbol_footprint_filters("  ").is_empty());
    }

    fn temp_directory() -> PathBuf {
        std::env::temp_dir().join(format!("kaicad-footprint-catalog-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn resolves_project_user_included_and_stock_tables_with_shadowing() {
        let temp = temp_directory();
        let base = temp.join("project");
        std::fs::create_dir_all(&base).expect("project dir");
        let local_pretty = base.join("local.pretty");
        write_footprint(
            &local_pretty,
            "LocalOnly.kicad_mod",
            &minimal_footprint("LocalOnly", "Local only", "local", ""),
        );
        write_footprint(
            &local_pretty,
            "Shared.kicad_mod",
            &minimal_footprint("Shared", "Project shared", "shared", ""),
        );
        let user_local_pretty = temp.join("user-local.pretty");
        write_footprint(
            &user_local_pretty,
            "Shadowed.kicad_mod",
            &minimal_footprint("Shadowed", "", "", ""),
        );
        let user_pretty = temp.join("user.pretty");
        write_footprint(
            &user_pretty,
            "UserPart.kicad_mod",
            &minimal_footprint("UserPart", "", "", ""),
        );
        let stock_pretty = temp.join("stock.pretty");
        write_footprint(
            &stock_pretty,
            "StockPart.kicad_mod",
            &minimal_footprint("StockPart", "", "", ""),
        );
        let disabled_pretty = temp.join("disabled.pretty");
        write_footprint(&disabled_pretty, "Off.kicad_mod", &minimal_footprint("Off", "", "", ""));
        let included_table_path = temp.join("included-fp-lib-table");
        std::fs::write(
            &included_table_path,
            format!(
                "(fp_lib_table (version 7)\n  (lib (name \"StockLib\")(type \"KiCad\")(uri \"{}\")(options \"\")(descr \"Stock\")))",
                stock_pretty.display()
            ),
        )
        .expect("write included table");
        let project_table = LibraryTable::parse(
            "(fp_lib_table (version 7)\n  (lib (name \"Local\")(type \"KiCad\")(uri \"${KIPRJMOD}/local.pretty\")(options \"\")(descr \"Local project\")))",
        )
        .expect("project table");
        let user_table = LibraryTable::parse(&format!(
            "(fp_lib_table (version 7)\n  (lib (name \"Local\")(type \"KiCad\")(uri \"{}\"))\n  (lib (name \"UserLib\")(type \"KiCad\")(uri \"{}\"))\n  (lib (name \"Off\")(type \"KiCad\")(uri \"{}\") (disabled))\n  (lib (name \"KiCad\")(type \"Table\")(uri \"{}\")))",
            user_local_pretty.display(),
            user_pretty.display(),
            disabled_pretty.display(),
            included_table_path.display()
        ))
        .expect("user table");
        let stock_table = LibraryTable::parse(&format!(
            "(fp_lib_table (version 7)\n  (lib (name \"StockLib\")(type \"KiCad\")(uri \"{}\")))",
            stock_pretty.display()
        ))
        .expect("stock table");
        let catalog = FootprintCatalog::load_resolved(
            &base,
            Some(&project_table),
            Some(&user_table),
            Some(&stock_table),
        );
        assert!(catalog.warnings().is_empty(), "{:?}", catalog.warnings());
        let names: Vec<&str> =
            catalog.libraries().iter().map(|library| library.nickname.as_str()).collect();
        assert_eq!(names, vec!["Local", "StockLib", "UserLib"]);
        let local = catalog
            .libraries()
            .iter()
            .find(|library| library.nickname == "Local")
            .expect("Local library");
        assert_eq!(local.footprint_count, 2);
        assert_eq!(local.description, "Local project");
        assert!(catalog.find("Local:LocalOnly").is_some());
        assert!(catalog.find("Local:Shared").is_some());
        assert!(catalog.find("Local:Shadowed").is_none());
        assert!(catalog.find("UserLib:UserPart").is_some());
        assert!(catalog.find("StockLib:StockPart").is_some());
        assert!(catalog.find("Off:Off").is_none());
        let ids: Vec<&str> =
            catalog.choices().iter().map(|choice| choice.library_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["Local:LocalOnly", "Local:Shared", "StockLib:StockPart", "UserLib:UserPart"]
        );
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn missing_table_entries_report_warnings_without_failing() {
        let temp = temp_directory();
        std::fs::create_dir_all(&temp).expect("temp dir");
        let table = LibraryTable::parse(
            "(fp_lib_table (version 7) (lib (name \"Missing\")(type \"KiCad\")(uri \"${KIPRJMOD}/missing.pretty\")))",
        )
        .expect("table");
        let catalog = FootprintCatalog::load_resolved(&temp, Some(&table), None, None);
        assert!(catalog.choices().is_empty());
        assert_eq!(catalog.warnings().len(), 1);
        assert!(catalog.warnings()[0].contains("Missing"));
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn reads_metadata_and_preview_from_a_footprint_file() {
        let temp = temp_directory();
        let pads = r#"
  (pad "1" smd rect (at -1 0) (size 1 0.5) (layers "F.Cu"))
  (pad "2" smd rect (at 1 0) (size 1 0.5) (layers "F.Cu"))
"#;
        let path = write_footprint(
            &temp,
            "R_0402.kicad_mod",
            &minimal_footprint("R_0402", "Resistor 0402", "resistor smd", pads),
        );
        let metadata = read_footprint_metadata(&path).expect("metadata");
        assert_eq!(metadata.description, "Resistor 0402");
        assert_eq!(metadata.tags, "resistor smd");
        assert_eq!(metadata.pin_count, 2);
        let preview = read_footprint_preview(&path).expect("preview");
        assert_eq!(preview.pads.len(), 2);
        assert_eq!(preview.bounds, [-1.5, -0.25, 1.5, 0.25]);
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn preview_parses_layers_holes_graphics_and_texts() {
        let temp = temp_directory();
        let body = r#"(footprint "Multi" (version 20260206) (generator "test") (layer "F.Cu")
  (property "Reference" "REF**" (at 0 -2 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "Multi" (at 0 2 0) (layer "F.Fab") (hide yes) (effects (font (size 1 1))))
  (fp_line (start -1 -1) (end 1 -1) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
  (fp_rect (start -1.5 -1.5) (end 1.5 1.5) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (fp_circle (center 0 0) (end 0.5 0) (stroke (width 0.1) (type solid)) (fill yes) (layer "F.Fab"))
  (fp_arc (start -1 0) (mid 0 -1) (end 1 0) (stroke (width 0.12) (type solid)) (layer "B.SilkS"))
  (fp_poly (pts (xy -0.5 -0.5) (xy 0.5 -0.5) (xy 0.5 0.5) (xy -0.5 0.5)) (stroke (width 0.1) (type solid)) (fill yes) (layer "Dwgs.User"))
  (fp_text user "${REFERENCE}" (at 0 0 0) (layer "F.Fab") (effects (font (size 0.5 0.5) (thickness 0.04))))
  (pad "1" smd roundrect (at -1 0) (size 0.6 0.4) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25))
  (pad "2" smd rect (at 1 0) (size 0.6 0.4) (layers "B.Cu"))
  (pad "3" thru_hole circle (at 0 -0.5) (size 1.2 1.2) (drill 0.6 (offset 0.2 0)) (layers "*.Cu" "*.Mask"))
  (pad "4" thru_hole oval (at 0 0.5) (size 1.4 0.8) (drill oval 0.8 0.4) (layers "F.Cu" "In1.Cu"))
  (pad "" np_thru_hole circle (at 2 0) (size 0.8 0.8) (drill 0.8) (layers "*.Cu" "*.Mask"))
)"#;
        let path = write_footprint(&temp, "Multi.kicad_mod", body);
        let preview = read_footprint_preview(&path).expect("preview");
        let approx = |actual: f64, expected: f64| {
            assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
        };
        let extent = |points: &[[f64; 2]], axis: usize| {
            let min = points.iter().map(|point| point[axis]).fold(f64::INFINITY, f64::min);
            let max = points.iter().map(|point| point[axis]).fold(f64::NEG_INFINITY, f64::max);
            (min, max)
        };

        assert_eq!(preview.pads.len(), 5);
        let smd = &preview.pads[0];
        assert!(smd.layers.contains(&PreviewLayer::FrontCopper));
        assert!(smd.layers.contains(&PreviewLayer::FrontMask));
        assert!(smd.layers.contains(&PreviewLayer::FrontPaste));
        assert!(smd.hole.is_none());
        assert!(!smd.outline.is_empty());
        let back = &preview.pads[1];
        assert_eq!(back.layers, vec![PreviewLayer::BackCopper]);
        let thru = &preview.pads[2];
        assert!(thru.layers.contains(&PreviewLayer::FrontCopper));
        assert!(thru.layers.contains(&PreviewLayer::BackCopper));
        assert!(thru.layers.contains(&PreviewLayer::FrontMask));
        assert!(thru.layers.contains(&PreviewLayer::BackMask));
        let (min_x, max_x) = extent(&thru.outline, 0);
        approx(min_x, -0.4);
        approx(max_x, 0.8);
        let hole = thru.hole.as_ref().expect("plated hole");
        assert!(hole.plated);
        let (hole_min_x, hole_max_x) = extent(&hole.outline, 0);
        let (hole_min_y, hole_max_y) = extent(&hole.outline, 1);
        approx(hole_min_x, -0.3);
        approx(hole_max_x, 0.3);
        approx(hole_min_y, -0.8);
        approx(hole_max_y, -0.2);
        let inner = &preview.pads[3];
        assert!(inner.layers.contains(&PreviewLayer::FrontCopper));
        assert!(inner.layers.contains(&PreviewLayer::InnerCopper(1)));
        assert!(!inner.layers.contains(&PreviewLayer::BackCopper));
        let slot = inner.hole.as_ref().expect("oval hole");
        assert!(slot.plated);
        let (slot_min_x, slot_max_x) = extent(&slot.outline, 0);
        let (slot_min_y, slot_max_y) = extent(&slot.outline, 1);
        approx(slot_max_x - slot_min_x, 0.8);
        approx(slot_max_y - slot_min_y, 0.4);
        let npth = &preview.pads[4];
        assert!(npth.layers.is_empty());
        let npth_hole = npth.hole.as_ref().expect("non-plated hole");
        assert!(!npth_hole.plated);
        let (npth_min_x, npth_max_x) = extent(&npth_hole.outline, 0);
        approx(npth_min_x, 1.6);
        approx(npth_max_x, 2.4);

        assert_eq!(preview.graphics.len(), 5);
        assert_eq!(preview.graphics[0].layer, PreviewLayer::FrontSilk);
        assert!(!preview.graphics[0].filled);
        assert_eq!(preview.graphics[1].layer, PreviewLayer::FrontCourtyard);
        assert_eq!(preview.graphics[2].layer, PreviewLayer::FrontFab);
        assert!(preview.graphics[2].filled);
        assert_eq!(preview.graphics[3].layer, PreviewLayer::BackSilk);
        assert_eq!(preview.graphics[4].layer, PreviewLayer::UserDrawings);
        assert!(preview.graphics[4].filled);

        assert_eq!(preview.texts.len(), 2);
        let reference = &preview.texts[0];
        assert_eq!(reference.text, "REF**");
        assert_eq!(reference.layer, PreviewLayer::FrontSilk);
        approx(reference.height, 1.0);
        let user = &preview.texts[1];
        assert_eq!(user.text, "REF**");
        assert_eq!(user.layer, PreviewLayer::FrontFab);
        approx(user.height, 0.5);

        let [min_x, min_y, max_x, max_y] = preview.bounds;
        approx(min_x, -1.525);
        approx(min_y, -1.525);
        approx(max_x, 2.4);
        approx(max_y, 1.525);
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn expands_environment_variables_in_library_uris() {
        let expanded = expand_variables(
            "${KIPRJMOD}/a.pretty $UNSET_VARIABLE/b.pretty",
            Path::new("/project"),
            Some(Path::new("/stock/footprints")),
        );
        assert!(expanded.starts_with("/project/a.pretty $UNSET_VARIABLE/b.pretty"));
        let literal = expand_variables("$HOME/x.pretty", Path::new("/project"), None);
        assert!(literal.ends_with("/x.pretty"));
        assert!(!literal.contains("$HOME"));
    }
}
