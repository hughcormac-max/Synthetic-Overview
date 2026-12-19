//! Compact monotone text and ASCII bar formatters for `CohortGrid` breakdowns,
//! wealth distributions, `100%` `PriorityWeights`, and `Organisation` telemetry.

#[cfg(test)]
use sim_core::PriorityWeights;
use sim_core::{OrganisationKind, SeatDomain, Sector, SelectorSource};

#[cfg(test)]
use crate::society_cache::MacroSummarySnapshot;
use crate::society_cache::{
    NodeCohortSnapshot, OrgInspectorSnapshot, SeatInspectorSnapshot, avg_five_bucket,
};

/// Renders a compact monotone ASCII bar (e.g. `[####--]`) for `ratio` in `0.0..=1.0`.
pub fn format_ascii_bar(ratio: f32, width: usize) -> String {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = ((clamped * width as f32).round() as usize).min(width);
    let mut out = String::with_capacity(width + 2);
    out.push('[');
    for _ in 0..filled {
        out.push('#');
    }
    for _ in filled..width {
        out.push('-');
    }
    out.push(']');
    out
}

/// Short 3-char telemetry tag for a `CohortGrid` `Sector`.
pub const fn sector_tag(sector: Sector) -> &'static str {
    match sector {
        Sector::Agrarian => "AGR",
        Sector::Extractive => "EXT",
        Sector::Industrial => "IND",
        Sector::Logistics => "LOG",
        Sector::Civic => "CIV",
        Sector::Corporate => "CRP",
        Sector::Scientific => "SCI",
        Sector::Military => "MIL",
    }
}

/// Short uppercase tag for `OrganisationKind`.
pub const fn org_kind_tag(kind: OrganisationKind) -> &'static str {
    match kind {
        OrganisationKind::NationState => "NATION",
        OrganisationKind::Megacorp => "MEGACORP",
        OrganisationKind::JointVenture => "JV",
        OrganisationKind::SubOrg => "SUBORG",
    }
}

/// Short uppercase tag for `SeatDomain`.
pub const fn seat_domain_tag(domain: SeatDomain) -> &'static str {
    match domain {
        SeatDomain::Executive => "EXEC",
        SeatDomain::LegislatureBoard => "LEGIS",
        SeatDomain::TreasuryFinance => "TREAS",
        SeatDomain::SecurityMilitary => "SECUR",
        SeatDomain::OperationsIndustry => "OPS",
        SeatDomain::ScienceCompute => "SCI",
        SeatDomain::CivicMedia => "CIVIC",
    }
}

/// Short uppercase tag for `SelectorSource`.
pub const fn selector_source_tag(source: SelectorSource) -> &'static str {
    match source {
        SelectorSource::CohortMandate => "COHORT",
        SelectorSource::EquityMandate => "EQUITY",
        SelectorSource::HierarchicalAppointment => "HIER",
        SelectorSource::PeerCooptation => "PEER",
    }
}

/// Formats a Global Credits amount cleanly using plain ASCII suffixes (`Cr`).
pub fn format_credits(amount: f64) -> String {
    if !amount.is_finite() {
        return "0 Cr".to_owned();
    }
    let sign = if amount < 0.0 { "-" } else { "" };
    let abs = amount.abs();
    if abs >= 1.0e12 {
        format!("{sign}{:.2}T Cr", abs / 1.0e12)
    } else if abs >= 1.0e9 {
        format!("{sign}{:.2}B Cr", abs / 1.0e9)
    } else if abs >= 1.0e6 {
        format!("{sign}{:.2}M Cr", abs / 1.0e6)
    } else if abs >= 1.0e3 {
        format!("{sign}{:.1}k Cr", abs / 1.0e3)
    } else {
        format!("{sign}{abs:.0} Cr")
    }
}

/// Formats headcount compactly (`2.50M`, `14.2k`, `820`).
pub fn format_compact_pop(pop: u64) -> String {
    if pop >= 1_000_000_000 {
        format!("{:.2}B", pop as f64 / 1.0e9)
    } else if pop >= 1_000_000 {
        format!("{:.2}M", pop as f64 / 1.0e6)
    } else if pop >= 1_000 {
        format!("{:.1}k", pop as f64 / 1.0e3)
    } else {
        pop.to_string()
    }
}

/// Formats `CohortGrid` total population and labor-force unemployment percentage.
pub fn format_cohort_pop_unemp_line(total_pop: u64, unemployment_rate: f64) -> String {
    let pct = if unemployment_rate.is_finite() {
        unemployment_rate.clamp(0.0, 1.0) * 100.0
    } else {
        0.0
    };
    format!("COH  {} UNEMP {:>4.1}%", format_compact_pop(total_pop), pct)
}

/// Formats the top 3 active employment sectors with percentage shares.
pub fn format_top_sectors_line(sectors: &[u64; 8], total_pop: u64) -> String {
    let denom = total_pop.max(sectors.iter().copied().sum::<u64>());
    if denom == 0 {
        return "SEC  NONE".to_owned();
    }
    let mut ranked: Vec<(Sector, u64)> = Sector::ALL
        .iter()
        .copied()
        .map(|s| (s, sectors[s.index()]))
        .filter(|&(_, count)| count > 0)
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(3);
    if ranked.is_empty() {
        return "SEC  NONE".to_owned();
    }
    let parts: Vec<String> = ranked
        .iter()
        .map(|&(sector, count)| {
            let pct = (count as f64 / denom as f64) * 100.0;
            format!("{}:{pct:.0}%", sector_tag(sector))
        })
        .collect();
    format!("SEC  {}", parts.join(" "))
}

/// Formats the 5-bucket wealth distribution with an ASCII mean bar and bucket shares.
pub fn format_wealth_bar_line(wealth: &[u64; 5], total_pop: u64) -> String {
    let denom = total_pop.max(wealth.iter().copied().sum::<u64>());
    if denom == 0 {
        return "WLT  [------] 0/0/0/0/0%".to_owned();
    }
    let mean = avg_five_bucket(wealth);
    let bar = format_ascii_bar(mean, 6);
    let pcts: [u64; 5] = std::array::from_fn(|i| {
        ((wealth[i] as f64 / denom as f64) * 100.0).round() as u64
    });
    format!(
        "WLT  {bar} {}/{}/{}/{}/{}%",
        pcts[0], pcts[1], pcts[2], pcts[3], pcts[4]
    )
}

/// Formats normalized education, health, and civic-attitude averages (`0..=100%`).
pub fn format_cohort_indices_line(avg_edu: f32, avg_health: f32, avg_attitude: f32) -> String {
    let edu = avg_edu.clamp(0.0, 1.0) * 100.0;
    let hlt = avg_health.clamp(0.0, 1.0) * 100.0;
    let att = avg_attitude.clamp(0.0, 1.0) * 100.0;
    format!("IDX  EDU {edu:>2.0}% HLT {hlt:>2.0}% ATT {att:>2.0}%")
}

/// Formats node-local unrest, cohesion, and inequality indices (`0..=100%`).
pub fn format_stability_line(unrest: f32, cohesion: f32, inequality: f32) -> String {
    let unr = unrest.clamp(0.0, 1.0) * 100.0;
    let coh = cohesion.clamp(0.0, 1.0) * 100.0;
    let inq = inequality.clamp(0.0, 1.0) * 100.0;
    format!("STB  UNR {unr:>2.0}% COH {coh:>2.0}% INQ {inq:>2.0}%")
}

/// Formats all compact `CohortGrid` breakdown lines for an inhabited Earth node inspector.
pub fn format_node_cohort_lines(snap: &NodeCohortSnapshot) -> Vec<String> {
    if !snap.has_cohort() {
        return Vec::new();
    }
    let mut lines = vec![
        format_cohort_pop_unemp_line(snap.total_pop, snap.unemployment_rate),
        format_top_sectors_line(&snap.sectors, snap.total_pop),
        format_wealth_bar_line(&snap.wealth_buckets, snap.total_pop),
        format_cohort_indices_line(snap.avg_edu, snap.avg_health, snap.avg_attitude),
        format_stability_line(snap.local_unrest, snap.local_cohesion, snap.local_inequality),
    ];
    if snap.local_grp.is_finite() && snap.local_grp > 0.0 {
        lines.push(format!("GRP  {}", format_credits(snap.local_grp)));
    }
    lines
}

/// Formats the 8 normalized `100%` `PriorityWeights` channels as aligned monotone ASCII bars.
#[cfg(test)]
pub fn format_priority_bar_lines(priorities: PriorityWeights, bar_width: usize) -> Vec<String> {
    let rows = [
        ("IND EXP ", priorities.industry_expansion),
        ("UTIL INF", priorities.utilities_infra),
        ("LOG FLT ", priorities.logistics_fleets),
        ("SOC CIV ", priorities.social_welfare_civic),
        ("SCI CMP ", priorities.science_compute),
        ("MIL SEC ", priorities.military_security),
        ("FIN RES ", priorities.financial_reserves_ma),
        ("DIP SUB ", priorities.diplomacy_subsidies),
    ];
    rows.into_iter()
        .map(|(label, weight)| {
            let clamped = if weight.is_finite() {
                weight.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let bar = format_ascii_bar(clamped, bar_width);
            format!("{label} {bar} {:>3.0}%", clamped * 100.0)
        })
        .collect()
}

/// Truncates text cleanly on a char boundary with a plain ASCII `..` ellipsis.
fn truncate_ellipsis(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 2 {
        return text.chars().take(max_chars).collect();
    }
    let prefix: String = text.chars().take(max_chars - 2).collect();
    format!("{}..", prefix.trim_end())
}

/// Formats an organisation header line with ISO code or numeric ID and kind tag.
pub fn format_org_header(org: &OrgInspectorSnapshot) -> String {
    let prefix = match &org.iso_code {
        Some(iso) => iso.clone(),
        None => format!("ORG#{}", org.id.0),
    };
    let name = truncate_ellipsis(&org.name, 24);
    format!("{prefix} // {name} [{}]", org_kind_tag(org.kind))
}

/// Formats organisation ledger balances and daily revenue/net-profit lines.
pub fn format_org_ledger_lines(org: &OrgInspectorSnapshot) -> [String; 3] {
    [
        format!(
            "CASH {:>10}  DEBT {:>10}",
            format_credits(org.ledger.cash_balance),
            format_credits(org.ledger.debt_balance),
        ),
        format!("CRED {:>10}", format_credits(org.ledger.credit_limit)),
        format!(
            "REV  {:>10}  PROF {:>10}",
            format_credits(org.revenue),
            format_credits(org.net_profit),
        ),
    ]
}

/// Formats organisation policy parameters (`rent_seeking`, `utilization_floor`, `target_buffer_ratio`).
pub fn format_org_policy_line(org: &OrgInspectorSnapshot) -> String {
    let rent = org.rent_seeking.clamp(0.0, 1.0) * 100.0;
    let uflr = org.utilization_floor.clamp(0.0, 1.0) * 100.0;
    let buf = org.target_buffer_ratio.clamp(0.0, 1.0) * 100.0;
    format!("RENT {rent:>3.0}%  UFLR {uflr:>3.0}%  BUF {buf:>3.0}%")
}

/// Formats one governance seat summary line (`*` denotes proposer seat).
pub fn format_seat_header_line(seat: &SeatInspectorSnapshot, is_proposer: bool) -> String {
    let marker = if is_proposer { "*" } else { " " };
    let pct = seat.power_weight.clamp(0.0, 1.0) * 100.0;
    format!(
        "{marker}{:<5} {:>3.0}% [{}]",
        seat_domain_tag(seat.domain),
        pct,
        selector_source_tag(seat.selector_source),
    )
}

/// Formats the compact global macro telemetry readout (`CPI`, `r_base`, `UNEMP`).
#[cfg(test)]
pub fn format_macro_summary_line(summary: Option<MacroSummarySnapshot>) -> String {
    match summary {
        Some(m) => {
            let cpi = if m.cpi.is_finite() { m.cpi } else { 1.0 };
            let r_base = if m.global_base_rate.is_finite() {
                m.global_base_rate * 100.0
            } else {
                0.0
            };
            let unemp = if m.unemployment_rate.is_finite() {
                m.unemployment_rate.clamp(0.0, 1.0) * 100.0
            } else {
                0.0
            };
            format!("CPI {cpi:.2}  r_base {r_base:.2}%  UNEMP {unemp:>4.1}%")
        }
        None => "CPI --    r_base --     UNEMP --".to_owned(),
    }
}

/// Formats the occupant sub-line for a governance seat.
#[cfg(test)]
pub fn format_seat_occupant_line(seat: &SeatInspectorSnapshot) -> String {
    let short_name = truncate_ellipsis(&seat.agent_name, 26);
    match seat.agent_id {
        Some(aid) => format!("  {short_name} (#{})", aid.0),
        None => format!("  {short_name}"),
    }
}
