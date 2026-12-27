//! Net classes, custom DRC constraints, differential pairs and unit-aware lengths.
//!
//! The built-in [`DrcRules`] remain the board-wide defaults. A [`NetClass`]
//! raises limits for named nets, and a [`CustomRule`] raises limits for a net
//! class and optional copper layer. Differential pairs carry their own width,
//! gap and optional length-matching limit. Every setter validates all input
//! before it changes the design, so a rejected update leaves the board intact.

use std::collections::HashSet;
use std::fmt;

use uuid::Uuid;

use crate::{DrcRules, PcbDesign};

fn default_diff_pair_width() -> f64 {
    0.2
}

fn default_diff_pair_gap() -> f64 {
    0.2
}

/// Limits and members assigned to a named group of nets.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NetClass {
    /// Unique class name.
    pub name: String,
    /// Net names that belong to the class.
    #[serde(default)]
    pub members: Vec<String>,
    /// Minimum copper clearance in millimetres, when set.
    #[serde(default)]
    pub clearance: Option<f64>,
    /// Minimum track and arc width in millimetres, when set.
    #[serde(default)]
    pub track_width: Option<f64>,
    /// Preferred via diameter in millimetres, when set.
    #[serde(default)]
    pub via_diameter: Option<f64>,
    /// Minimum via drill in millimetres, when set.
    #[serde(default)]
    pub via_drill: Option<f64>,
    /// Suggested differential-pair width in millimetres, when set.
    #[serde(default)]
    pub diff_pair_width: Option<f64>,
    /// Suggested differential-pair gap in millimetres, when set.
    #[serde(default)]
    pub diff_pair_gap: Option<f64>,
}

/// A named board constraint scoped to a net class and optional copper layer.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomRule {
    /// Unique rule name.
    pub name: String,
    /// Net class name, or empty to apply to every net.
    #[serde(default)]
    pub net_class: String,
    /// Copper layer id, or `None` to apply to every layer.
    #[serde(default)]
    pub layer: Option<u16>,
    /// Minimum copper clearance in millimetres, when set.
    #[serde(default)]
    pub min_clearance: Option<f64>,
    /// Minimum track and arc width in millimetres, when set.
    #[serde(default)]
    pub min_track_width: Option<f64>,
    /// Minimum via drill in millimetres, when set.
    #[serde(default)]
    pub min_via_drill: Option<f64>,
    /// Minimum via annular ring in millimetres, when set.
    #[serde(default)]
    pub min_annular_ring: Option<f64>,
}

/// A differential pair definition and its routing constraints.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DifferentialPair {
    /// Unique pair name.
    pub name: String,
    /// Declared net used for the positive signal.
    pub positive_net: Uuid,
    /// Declared net used for the negative signal.
    pub negative_net: Uuid,
    /// Track width in millimetres.
    #[serde(default = "default_diff_pair_width")]
    pub width: f64,
    /// Minimum edge-to-edge gap between the two nets in millimetres.
    #[serde(default = "default_diff_pair_gap")]
    pub gap: f64,
    /// Allowed routed-length difference between the two nets, when set.
    #[serde(default)]
    pub max_length_delta: Option<f64>,
}

/// Why a net class, custom rule, differential pair or DRC rule edit failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstraintError {
    /// A name is empty, too long or contains control characters.
    InvalidName(&'static str),
    /// Two entries share a name.
    DuplicateName(&'static str, String),
    /// A limit is not finite and positive.
    InvalidValue(&'static str),
    /// A differential pair references a net that is not declared.
    UnknownNet(Uuid),
    /// A differential pair uses the same net twice.
    SamePairNets,
    /// A custom rule uses a layer that is not copper on this board.
    UnknownLayer(u16),
    /// A custom rule references a net class that does not exist.
    UnknownNetClass(String),
    /// A member name is empty or contains control characters.
    InvalidMember(String),
    /// One or more values in [`DrcRules`] are not finite and positive.
    InvalidRules,
}

impl fmt::Display for ConstraintError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(kind) => {
                write!(formatter, "{kind} name must be 1-128 characters without control characters")
            }
            Self::DuplicateName(kind, name) => {
                write!(formatter, "{kind} `{name}` is defined more than once")
            }
            Self::InvalidValue(field) => {
                write!(formatter, "{field} must be finite and greater than zero")
            }
            Self::UnknownNet(id) => write!(formatter, "net {id} is not declared on the board"),
            Self::SamePairNets => {
                write!(formatter, "a differential pair needs two different nets")
            }
            Self::UnknownLayer(id) => {
                write!(formatter, "layer {id} is not a copper layer on the board")
            }
            Self::UnknownNetClass(name) => write!(formatter, "net class `{name}` does not exist"),
            Self::InvalidMember(name) => {
                write!(formatter, "net class member `{name}` is not a valid net name")
            }
            Self::InvalidRules => {
                write!(formatter, "every DRC rule limit must be finite and greater than zero")
            }
        }
    }
}

impl std::error::Error for ConstraintError {}

/// Why a unit-aware length input could not be parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthParseError {
    /// The input is empty.
    Empty,
    /// The input is not a number with an optional supported unit.
    Invalid,
    /// The parsed length is zero or negative.
    NotPositive,
}

impl fmt::Display for LengthParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(formatter, "enter a length"),
            Self::Invalid => {
                write!(formatter, "enter a number with mm, mil, in or cm")
            }
            Self::NotPositive => write!(formatter, "length must be greater than zero"),
        }
    }
}

impl std::error::Error for LengthParseError {}

/// Parse a length in millimetres from text with an optional unit.
///
/// Supported units are `mm` (the default), `mil` / `mils`, `in` and `cm`.
/// Units are case-insensitive and may be separated from the number by spaces.
pub fn parse_length_mm(input: &str) -> Result<f64, LengthParseError> {
    let text = input.trim();
    if text.is_empty() {
        return Err(LengthParseError::Empty);
    }
    let lower = text.to_ascii_lowercase();
    let (number, scale) = if let Some(value) = lower.strip_suffix("mm") {
        (value, 1.0)
    } else if let Some(value) = lower.strip_suffix("mils") {
        (value, 0.0254)
    } else if let Some(value) = lower.strip_suffix("mil") {
        (value, 0.0254)
    } else if let Some(value) = lower.strip_suffix("cm") {
        (value, 10.0)
    } else if let Some(value) = lower.strip_suffix("in") {
        (value, 25.4)
    } else {
        (lower.as_str(), 1.0)
    };
    let value: f64 = number.trim().parse().map_err(|_| LengthParseError::Invalid)?;
    let millimetres = value * scale;
    if !millimetres.is_finite() {
        return Err(LengthParseError::Invalid);
    }
    if millimetres <= 0.0 {
        return Err(LengthParseError::NotPositive);
    }
    Ok(millimetres)
}

fn valid_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= 128
        && !trimmed.chars().any(|character| character.is_control())
}

fn check_positive(field: &'static str, value: Option<f64>) -> Result<(), ConstraintError> {
    if let Some(value) = value {
        if !value.is_finite() || value <= 0.0 {
            return Err(ConstraintError::InvalidValue(field));
        }
    }
    Ok(())
}

fn normalized_net_class(class: &NetClass) -> Result<NetClass, ConstraintError> {
    if !valid_name(&class.name) {
        return Err(ConstraintError::InvalidName("net class"));
    }
    let mut members = Vec::new();
    for member in &class.members {
        let member = member.trim();
        if member.is_empty()
            || member.chars().count() > 128
            || member.chars().any(|character| character.is_control())
        {
            return Err(ConstraintError::InvalidMember(member.to_string()));
        }
        if !members.iter().any(|existing| existing == member) {
            members.push(member.to_string());
        }
    }
    for (field, value) in [
        ("net class clearance", class.clearance),
        ("net class track width", class.track_width),
        ("net class via diameter", class.via_diameter),
        ("net class via drill", class.via_drill),
        ("net class differential width", class.diff_pair_width),
        ("net class differential gap", class.diff_pair_gap),
    ] {
        check_positive(field, value)?;
    }
    Ok(NetClass { name: class.name.trim().to_string(), members, ..class.clone() })
}

fn normalized_custom_rule(rule: &CustomRule) -> Result<CustomRule, ConstraintError> {
    if !valid_name(&rule.name) {
        return Err(ConstraintError::InvalidName("custom rule"));
    }
    let net_class = rule.net_class.trim().to_string();
    if net_class.chars().count() > 128 || net_class.chars().any(|character| character.is_control())
    {
        return Err(ConstraintError::InvalidName("custom rule net class"));
    }
    for (field, value) in [
        ("custom rule clearance", rule.min_clearance),
        ("custom rule track width", rule.min_track_width),
        ("custom rule via drill", rule.min_via_drill),
        ("custom rule annular ring", rule.min_annular_ring),
    ] {
        check_positive(field, value)?;
    }
    Ok(CustomRule { name: rule.name.trim().to_string(), net_class, ..rule.clone() })
}

fn validate_custom_rule_layers(
    design: &PcbDesign,
    rule: &CustomRule,
) -> Result<(), ConstraintError> {
    if let Some(layer) = rule.layer {
        if !design.layers.iter().any(|candidate| candidate.id == layer && candidate.is_copper()) {
            return Err(ConstraintError::UnknownLayer(layer));
        }
    }
    Ok(())
}

fn validate_custom_rule_classes(
    rules: &[CustomRule],
    classes: &[NetClass],
) -> Result<(), ConstraintError> {
    for rule in rules {
        if !rule.net_class.is_empty() && !classes.iter().any(|class| class.name == rule.net_class) {
            return Err(ConstraintError::UnknownNetClass(rule.net_class.clone()));
        }
    }
    Ok(())
}

fn normalized_pair(
    design: &PcbDesign,
    pair: &DifferentialPair,
) -> Result<DifferentialPair, ConstraintError> {
    if !valid_name(&pair.name) {
        return Err(ConstraintError::InvalidName("differential pair"));
    }
    if pair.positive_net == pair.negative_net {
        return Err(ConstraintError::SamePairNets);
    }
    for net in [pair.positive_net, pair.negative_net] {
        if net.is_nil() || !design.nets.iter().any(|candidate| candidate.id == net) {
            return Err(ConstraintError::UnknownNet(net));
        }
    }
    check_positive("differential pair width", Some(pair.width))?;
    check_positive("differential pair gap", Some(pair.gap))?;
    check_positive("differential pair length limit", pair.max_length_delta)?;
    Ok(DifferentialPair { name: pair.name.trim().to_string(), ..pair.clone() })
}

impl PcbDesign {
    /// Replace the net classes after validating names, members and limits.
    pub fn set_net_classes(&mut self, classes: Vec<NetClass>) -> Result<(), ConstraintError> {
        let mut seen = HashSet::new();
        let mut normalized = Vec::with_capacity(classes.len());
        for class in &classes {
            let class = normalized_net_class(class)?;
            if !seen.insert(class.name.clone()) {
                return Err(ConstraintError::DuplicateName("net class", class.name));
            }
            normalized.push(class);
        }
        validate_custom_rule_classes(&self.custom_rules, &normalized)?;
        self.net_classes = normalized;
        Ok(())
    }

    /// Replace the custom constraints after validating names, classes, layers and limits.
    pub fn set_custom_rules(&mut self, rules: Vec<CustomRule>) -> Result<(), ConstraintError> {
        let mut seen = HashSet::new();
        let mut normalized = Vec::with_capacity(rules.len());
        for rule in &rules {
            let rule = normalized_custom_rule(rule)?;
            if !seen.insert(rule.name.clone()) {
                return Err(ConstraintError::DuplicateName("custom rule", rule.name));
            }
            validate_custom_rule_layers(self, &rule)?;
            normalized.push(rule);
        }
        validate_custom_rule_classes(&normalized, &self.net_classes)?;
        self.custom_rules = normalized;
        Ok(())
    }

    /// Replace the differential pairs after validating names, nets and limits.
    pub fn set_differential_pairs(
        &mut self,
        pairs: Vec<DifferentialPair>,
    ) -> Result<(), ConstraintError> {
        let mut seen_names = HashSet::new();
        let mut seen_nets = HashSet::new();
        let mut normalized = Vec::with_capacity(pairs.len());
        for pair in &pairs {
            let pair = normalized_pair(self, pair)?;
            if !seen_names.insert(pair.name.clone()) {
                return Err(ConstraintError::DuplicateName("differential pair", pair.name));
            }
            if !seen_nets.insert(pair.positive_net) || !seen_nets.insert(pair.negative_net) {
                return Err(ConstraintError::DuplicateName("differential pair net", pair.name));
            }
            normalized.push(pair);
        }
        self.differential_pairs = normalized;
        Ok(())
    }

    /// Replace net classes, custom rules and differential pairs atomically.
    pub fn set_constraints(
        &mut self,
        net_classes: Vec<NetClass>,
        custom_rules: Vec<CustomRule>,
        differential_pairs: Vec<DifferentialPair>,
    ) -> Result<(), ConstraintError> {
        let mut candidate = self.clone();
        candidate.set_net_classes(net_classes)?;
        candidate.set_custom_rules(custom_rules)?;
        candidate.set_differential_pairs(differential_pairs)?;
        *self = candidate;
        Ok(())
    }

    /// Check stored constraint definitions without changing the design.
    ///
    /// Returns deterministic messages for invalid classes, custom rules and
    /// differential pairs. DRC reports these messages as `rule-setup` errors.
    pub fn constraint_issues(&self) -> Vec<String> {
        let mut issues = Vec::new();
        let mut names = HashSet::new();
        let mut valid_classes = Vec::new();
        for class in &self.net_classes {
            match normalized_net_class(class) {
                Ok(normalized) => {
                    if !names.insert(normalized.name.clone()) {
                        issues.push(format!(
                            "net class `{}` is defined more than once",
                            normalized.name
                        ));
                    } else {
                        valid_classes.push(normalized);
                    }
                }
                Err(error) => issues.push(format!("net class `{}`: {error}", class.name)),
            }
        }
        let mut rule_names = HashSet::new();
        for rule in &self.custom_rules {
            match normalized_custom_rule(rule).and_then(|normalized| {
                validate_custom_rule_layers(self, &normalized)?;
                validate_custom_rule_classes(std::slice::from_ref(&normalized), &valid_classes)?;
                Ok(normalized)
            }) {
                Ok(normalized) => {
                    if !rule_names.insert(normalized.name.clone()) {
                        issues.push(format!(
                            "custom rule `{}` is defined more than once",
                            normalized.name
                        ));
                    }
                }
                Err(error) => issues.push(format!("custom rule `{}`: {error}", rule.name)),
            }
        }
        let mut pair_names = HashSet::new();
        for pair in &self.differential_pairs {
            match normalized_pair(self, pair) {
                Ok(normalized) => {
                    if !pair_names.insert(normalized.name.clone()) {
                        issues.push(format!(
                            "differential pair `{}` is defined more than once",
                            normalized.name
                        ));
                    }
                }
                Err(error) => issues.push(format!("differential pair `{}`: {error}", pair.name)),
            }
        }
        issues
    }

    /// Replace the board-wide DRC limits after validation.
    pub fn update_rules(&mut self, rules: DrcRules) -> Result<(), ConstraintError> {
        rules.validate().map_err(|_| ConstraintError::InvalidRules)?;
        self.rules = rules;
        Ok(())
    }

    /// Net class assigned to `net_id`, if any.
    pub fn net_class_for(&self, net_id: Option<Uuid>) -> Option<&NetClass> {
        let name = self.net_name(net_id?)?;
        self.net_classes.iter().find(|class| class.members.iter().any(|member| member == name))
    }

    /// Whether `net_id` belongs to the named class. An empty class matches all.
    pub fn net_matches_class(&self, net_id: Option<Uuid>, class_name: &str) -> bool {
        if class_name.is_empty() {
            return true;
        }
        let Some(name) = self.net_name(net_id.unwrap_or_else(Uuid::nil)) else {
            return false;
        };
        self.net_classes.iter().any(|class| {
            class.name == class_name && class.members.iter().any(|member| member == name)
        })
    }

    fn custom_rule_applies(
        &self,
        rule: &CustomRule,
        net_id: Option<Uuid>,
        layer: Option<u16>,
    ) -> bool {
        if let (Some(rule_layer), Some(layer)) = (rule.layer, layer) {
            if layer != rule_layer {
                return false;
            }
        }
        self.net_matches_class(net_id, &rule.net_class)
    }

    /// Effective minimum copper clearance for a pair of nets and layer.
    pub fn effective_clearance(
        &self,
        rules: &DrcRules,
        first: Option<Uuid>,
        second: Option<Uuid>,
        layer: Option<u16>,
    ) -> f64 {
        let mut value = rules.clearance;
        for net in [first, second] {
            if net.is_none_or(|id| id.is_nil()) {
                continue;
            }
            if let Some(class) = self.net_class_for(net) {
                if let Some(limit) = class.clearance {
                    value = value.max(limit);
                }
            }
            for rule in &self.custom_rules {
                if self.custom_rule_applies(rule, net, layer) {
                    if let Some(limit) = rule.min_clearance {
                        value = value.max(limit);
                    }
                }
            }
        }
        value
    }

    /// Effective minimum track and arc width for one net on one layer.
    pub fn effective_min_track_width(&self, rules: &DrcRules, net_id: Uuid, layer: u16) -> f64 {
        let mut value = rules.min_track_width;
        let net = Some(net_id);
        if let Some(class) = self.net_class_for(net) {
            if let Some(limit) = class.track_width {
                value = value.max(limit);
            }
        }
        for rule in &self.custom_rules {
            if self.custom_rule_applies(rule, net, Some(layer)) {
                if let Some(limit) = rule.min_track_width {
                    value = value.max(limit);
                }
            }
        }
        value
    }

    /// Effective minimum via drill for one net.
    pub fn effective_min_via_drill(&self, rules: &DrcRules, net_id: Option<Uuid>) -> f64 {
        let mut value = rules.min_via_drill;
        if let Some(class) = self.net_class_for(net_id) {
            if let Some(limit) = class.via_drill {
                value = value.max(limit);
            }
        }
        for rule in &self.custom_rules {
            if self.custom_rule_applies(rule, net_id, None) {
                if let Some(limit) = rule.min_via_drill {
                    value = value.max(limit);
                }
            }
        }
        value
    }

    /// Effective minimum via annular ring for one net.
    pub fn effective_min_annular_ring(&self, rules: &DrcRules, net_id: Option<Uuid>) -> f64 {
        let mut value = rules.min_annular_ring;
        for rule in &self.custom_rules {
            if self.custom_rule_applies(rule, net_id, None) {
                if let Some(limit) = rule.min_annular_ring {
                    value = value.max(limit);
                }
            }
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ConstraintError, CustomRule, DifferentialPair, LengthParseError, NetClass, parse_length_mm,
    };
    use crate::{DrcRules, PcbDesign};

    #[test]
    fn length_inputs_accept_common_units_and_reject_bad_values() {
        assert_eq!(parse_length_mm("0.25"), Ok(0.25));
        assert_eq!(parse_length_mm(" 0.25 MM "), Ok(0.25));
        assert!((parse_length_mm("10 mil").expect("mil") - 0.254).abs() < 1e-12);
        assert!((parse_length_mm("10mils").expect("mils") - 0.254).abs() < 1e-12);
        assert!((parse_length_mm("0.1in").expect("inch") - 2.54).abs() < 1e-12);
        assert_eq!(parse_length_mm("1cm"), Ok(10.0));
        assert_eq!(parse_length_mm("  "), Err(LengthParseError::Empty));
        assert_eq!(parse_length_mm("abc"), Err(LengthParseError::Invalid));
        assert_eq!(parse_length_mm("0"), Err(LengthParseError::NotPositive));
        assert_eq!(parse_length_mm("-1mm"), Err(LengthParseError::NotPositive));
        assert_eq!(parse_length_mm("inf"), Err(LengthParseError::Invalid));
    }

    #[test]
    fn net_classes_and_custom_rules_raise_effective_limits() {
        let mut design = PcbDesign {
            layers: vec![core::PcbLayer::new(0, "F.Cu", core::LayerKind::Copper)],
            ..PcbDesign::default()
        };
        let power = design.create_net("POWER").expect("net");
        let signal = design.create_net("SIG").expect("net");
        let rules = DrcRules { clearance: 0.2, min_track_width: 0.15, ..DrcRules::default() };

        design
            .set_constraints(
                vec![NetClass {
                    name: "Power".into(),
                    members: vec!["POWER".into()],
                    clearance: Some(0.5),
                    track_width: Some(0.4),
                    via_drill: Some(0.4),
                    ..NetClass::default()
                }],
                vec![CustomRule {
                    name: "Inner clearance".into(),
                    net_class: "Power".into(),
                    layer: Some(0),
                    min_clearance: Some(0.8),
                    min_annular_ring: Some(0.15),
                    ..CustomRule::default()
                }],
                Vec::new(),
            )
            .expect("constraints");

        assert_eq!(design.effective_clearance(&rules, Some(power), None, Some(0)), 0.8);
        assert_eq!(design.effective_clearance(&rules, Some(power), None, Some(1)), 0.5);
        assert_eq!(design.effective_clearance(&rules, Some(signal), None, Some(0)), 0.2);
        assert_eq!(design.effective_min_track_width(&rules, power, 0), 0.4);
        assert_eq!(design.effective_min_track_width(&rules, signal, 0), 0.15);
        assert_eq!(design.effective_min_via_drill(&rules, Some(power)), 0.4);
        assert_eq!(design.effective_min_annular_ring(&rules, Some(power)), 0.15);
        assert!(design.constraint_issues().is_empty());
    }

    #[test]
    fn invalid_constraints_are_rejected_atomically() {
        let mut design = PcbDesign::default();
        let first = design.create_net("A").expect("net");
        let second = design.create_net("B").expect("net");
        design
            .set_net_classes(vec![NetClass {
                name: "Class".into(),
                members: vec!["A".into()],
                clearance: Some(0.3),
                ..NetClass::default()
            }])
            .expect("class");

        let before = design.clone();
        assert!(matches!(
            design.set_net_classes(vec![
                NetClass { name: "Class".into(), ..NetClass::default() },
                NetClass { name: "Class".into(), ..NetClass::default() },
            ]),
            Err(ConstraintError::DuplicateName("net class", _))
        ));
        assert_eq!(design, before);
        assert!(matches!(
            design.set_custom_rules(vec![CustomRule {
                name: "Bad".into(),
                net_class: "Missing".into(),
                ..CustomRule::default()
            }]),
            Err(ConstraintError::UnknownNetClass(_))
        ));
        assert!(matches!(
            design.set_custom_rules(vec![CustomRule {
                name: "Bad".into(),
                min_clearance: Some(0.0),
                ..CustomRule::default()
            }]),
            Err(ConstraintError::InvalidValue(_))
        ));
        assert!(matches!(
            design.set_differential_pairs(vec![DifferentialPair {
                name: "D".into(),
                positive_net: first,
                negative_net: first,
                width: 0.2,
                gap: 0.2,
                max_length_delta: None,
            }]),
            Err(ConstraintError::SamePairNets)
        ));
        assert!(matches!(
            design.set_differential_pairs(vec![DifferentialPair {
                name: "D".into(),
                positive_net: first,
                negative_net: second,
                width: 0.2,
                gap: 0.0,
                max_length_delta: None,
            }]),
            Err(ConstraintError::InvalidValue(_))
        ));
        assert_eq!(design, before);
        design
            .set_differential_pairs(vec![DifferentialPair {
                name: "D".into(),
                positive_net: first,
                negative_net: second,
                width: 0.2,
                gap: 0.2,
                max_length_delta: Some(1.0),
            }])
            .expect("pair");
        assert_eq!(design.differential_pairs.len(), 1);
    }
}
