//! Concise monospace formatting helpers for Earth Layer 2 logistics inspector telemetry.

use sim_core::{ChokepointStatus, ResourceCategory};

use crate::logistics_cache::{CorridorModeCounts, StockpileSummaryCell};

/// Short 3-char telemetry tag for a physical `ResourceCategory`.
pub const fn resource_category_tag(category: ResourceCategory) -> &'static str {
    match category {
        ResourceCategory::Volatiles => "VOL",
        ResourceCategory::Ore => "ORE",
        ResourceCategory::Crop => "CRP",
        ResourceCategory::Livestock => "LVK",
        ResourceCategory::Synthetics => "SYN",
        ResourceCategory::Metal => "MTL",
        ResourceCategory::Fuel => "FUL",
        ResourceCategory::Food => "FOD",
        ResourceCategory::Aid => "AID",
        ResourceCategory::Components => "CMP",
        ResourceCategory::Structures => "STR",
        ResourceCategory::Electronics => "ELC",
        ResourceCategory::Goods => "GDS",
    }
}

/// Concise uppercase status tag for `ChokepointStatus`.
pub const fn chokepoint_status_tag(status: ChokepointStatus) -> &'static str {
    match status {
        ChokepointStatus::Open => "OPEN",
        ChokepointStatus::Restricted => "RESTRICTED",
        ChokepointStatus::Closed => "CLOSED",
        ChokepointStatus::Blockaded => "BLOCKADED",
    }
}

/// Formats throughput and fulfillment ratios cleanly for the node inspector.
pub fn format_logistics_line(throughput: f32, life_support: f32, consumer: f32) -> String {
    let ls_pct = life_support.clamp(0.0, 1.0) * 100.0;
    let cs_pct = consumer.clamp(0.0, 1.0) * 100.0;
    format!("LOG  TP {throughput:>4.0} LS {ls_pct:>3.0}% CS {cs_pct:>3.0}%")
}

/// Formats attached Layer 2 corridor counts (`R/P/M/A`).
pub fn format_corridor_counts_line(counts: CorridorModeCounts) -> String {
    format!(
        "COR  R:{} P:{} M:{} A:{}",
        counts.rail, counts.pipeline, counts.maritime, counts.air_cargo
    )
}

/// Formats one stockpile cell with mass, capacity, `Ps` (spot), and `Pp` (pipeline) potentials.
pub fn format_stockpile_line(cell: &StockpileSummaryCell) -> String {
    let mass_cap = if cell.max_cap_kt >= 1_000.0 || cell.current_kt >= 1_000.0 {
        format!(
            "{:.1}/{:.1}Mt",
            cell.current_kt / 1_000.0,
            cell.max_cap_kt / 1_000.0
        )
    } else if cell.max_cap_kt >= 100.0 {
        format!("{:.0}/{:.0}kt", cell.current_kt, cell.max_cap_kt)
    } else {
        format!("{:.1}/{:.1}kt", cell.current_kt, cell.max_cap_kt)
    };
    format!(
        "STK  {}.T{} {mass_cap} Ps:{:.0} Pp:{:.0}",
        resource_category_tag(cell.category),
        cell.tier.tier_number(),
        cell.potential_spot,
        cell.potential_pipeline,
    )
}

/// Formats an attached maritime chokepoint slug and status.
pub fn format_chokepoint_line(slug: &str, status: ChokepointStatus) -> String {
    let short: String = slug.chars().take(18).collect();
    format!("CHK  {short} [{}]", chokepoint_status_tag(status))
}

/// Formats sparse stalled cargo mass anchored at the inspected node.
pub fn format_stalled_cargo_line(stalled_kt: f64) -> String {
    format!("STL  {stalled_kt:.1} kt STALLED")
}
