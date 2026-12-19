//! Frozen UI window, target, action, `CohortAxis` metadata, and `IdeologyVector` axis contracts.

use sim_core::{AgentId, AstroNodeId, ChokepointId, CohortAxis, OrganisationId, SurfaceNodeId};

/// Floating/docked telemetry window families hosted by the client shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiWindowKind {
    Org,
    Econ,
    Matrix,
    Trends,
    Watch,
}

impl UiWindowKind {
    /// Canonical toolbar ordering of all telemetry windows.
    pub const ALL: [Self; 5] = [Self::Org, Self::Econ, Self::Matrix, Self::Trends, Self::Watch];

    /// Display header title for the window frame.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Org => "ORG / GOVERNANCE",
            Self::Econ => "ECONOMY / STOCKS",
            Self::Matrix => "COHORT MATRIX",
            Self::Trends => "TRENDS / HISTORY",
            Self::Watch => "WATCHLIST",
        }
    }

    /// Compact toolbar / keybinding tag shown on monotone toggle chips.
    pub const fn shortcut_tag(self) -> &'static str {
        match self {
            Self::Org => "ORG [O]",
            Self::Econ => "ECON [E]",
            Self::Matrix => "MTX [M]",
            Self::Trends => "TRND [T]",
            Self::Watch => "WTCH [W]",
        }
    }
}

/// Cross-window inspectable target spanning surface nodes, orgs, agents, chokepoints, and bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiTarget {
    SurfaceNode(SurfaceNodeId),
    Organisation(OrganisationId),
    Agent(AgentId),
    Chokepoint(ChokepointId),
    AstroBeacon(AstroNodeId),
}

/// Controls whether a telemetry window tracks global selection or stays pinned to one target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetLink {
    LinkSelection,
    Lock(UiTarget),
}

/// Pure UI intent emitted by individual windows and executed by the top-level shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAction {
    OpenWindow {
        kind: UiWindowKind,
        target: Option<UiTarget>,
        lock: bool,
    },
    ToggleWindow(UiWindowKind),
    SelectTarget(UiTarget),
    FocusCameraOnNode(SurfaceNodeId),
    FocusCameraOnChokepoint(ChokepointId),
    FocusCameraOnBody(AstroNodeId),
    PinWatch(UiTarget),
    UnpinWatch(UiTarget),
    ToggleWatchPin(UiTarget),
    ResetWindowLayout,
}

/// Canonical human-readable name for a `CohortAxis`.
pub const fn cohort_axis_name(axis: CohortAxis) -> &'static str {
    match axis {
        CohortAxis::EmploymentStatus => "Employment Status",
        CohortAxis::Sector => "Sector",
        CohortAxis::Qualification => "Qualification",
        CohortAxis::Education => "Education",
        CohortAxis::Wealth => "Wealth",
        CohortAxis::CivicAttitude => "Civic Attitude",
        CohortAxis::Health => "Health",
        CohortAxis::AgeBracket => "Age Bracket",
        CohortAxis::LegalStatus => "Legal Status",
        CohortAxis::CulturalIntegration => "Cultural Integration",
    }
}

/// Canonical compact tag for a `CohortAxis` matrix header.
pub const fn cohort_axis_short_tag(axis: CohortAxis) -> &'static str {
    match axis {
        CohortAxis::EmploymentStatus => "EMP",
        CohortAxis::Sector => "SEC",
        CohortAxis::Qualification => "QUAL",
        CohortAxis::Education => "EDU",
        CohortAxis::Wealth => "WLT",
        CohortAxis::CivicAttitude => "ATT",
        CohortAxis::Health => "HLT",
        CohortAxis::AgeBracket => "AGE",
        CohortAxis::LegalStatus => "LEG",
        CohortAxis::CulturalIntegration => "INT",
    }
}

const EMP_LABELS: [&str; 3] = ["Unemployed", "Employed", "Dependent"];
const SEC_LABELS: [&str; 8] = [
    "Agrarian",
    "Extractive",
    "Industrial",
    "Logistics",
    "Civic",
    "Corporate",
    "Scientific",
    "Military",
];
const QUAL_LABELS: [&str; 5] = ["Unskilled", "Operative", "Technician", "Specialist", "Apex"];
const EDU_LABELS: [&str; 5] = ["None", "Primary", "Secondary", "Tertiary", "Postgrad"];
const WEALTH_LABELS: [&str; 5] = ["Destitute", "WorkPoor", "Middle", "Affluent", "UltraElite"];
const ATT_LABELS: [&str; 5] = ["Insurgent", "Dissident", "Neutral", "Compliant", "Loyal"];
const HEALTH_LABELS: [&str; 5] = ["Critical", "Sick", "Fair", "Healthy", "Peak"];
const AGE_LABELS: [&str; 5] = ["0-17", "18-29", "30-44", "45-64", "65+"];
const LEGAL_LABELS: [&str; 5] = ["Indentured", "Undoc", "Refugee", "Guest", "Citizen"];
const INT_LABELS: [&str; 3] = ["Enclave", "Syncretic", "Assimilated"];

/// Canonical bucket labels for `axis`, matching `sim_core::COHORT_AXIS_BUCKETS` order.
pub const fn cohort_axis_bucket_labels(axis: CohortAxis) -> &'static [&'static str] {
    match axis {
        CohortAxis::EmploymentStatus => &EMP_LABELS,
        CohortAxis::Sector => &SEC_LABELS,
        CohortAxis::Qualification => &QUAL_LABELS,
        CohortAxis::Education => &EDU_LABELS,
        CohortAxis::Wealth => &WEALTH_LABELS,
        CohortAxis::CivicAttitude => &ATT_LABELS,
        CohortAxis::Health => &HEALTH_LABELS,
        CohortAxis::AgeBracket => &AGE_LABELS,
        CohortAxis::LegalStatus => &LEGAL_LABELS,
        CohortAxis::CulturalIntegration => &INT_LABELS,
    }
}

/// Returns the canonical unordered pair matrix index in `1..=45`, or `None` when `a == b`.
///
/// Formula: `1 + lo * (19 - lo) / 2 + (hi - lo - 1)` where `lo = min(a, b)` and `hi = max(a, b)`.
pub const fn pair_matrix_number(a: CohortAxis, b: CohortAxis) -> Option<u8> {
    let ai = a.index();
    let bi = b.index();
    if ai == bi {
        return None;
    }
    let (lo, hi) = if ai < bi { (ai, bi) } else { (bi, ai) };
    Some((1 + lo * (19 - lo) / 2 + (hi - lo - 1)) as u8)
}

/// Canonical 6-axis `IdeologyVector` labels: `(axis_name, negative_pole, positive_pole)`.
pub const IDEOLOGY_AXIS_LABELS: [(&str, &str, &str); 6] = [
    ("Economic Order", "State/Collectivist", "Market/Profit"),
    ("Governance Authority", "Pluralist/Democratic", "Centralist/Autocratic"),
    ("Geopolitical Orientation", "Cosmopolitan/Open", "Nationalist/Protectionist"),
    ("Tech Frontier", "Precautionary/Human", "Accelerationist/Trans"),
    ("Security Force", "Diplomatic/Pacifist", "Hawkish/Militarist"),
    ("Ecological Horizon", "Short-Term Extract", "Long-Term Steward"),
];
