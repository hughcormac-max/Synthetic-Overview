//! Read-only crystallized `Agent` profile card with 10-axis `AgentCoords`,
//! 6-axis `IdeologyVector` bipolar bars, 3-axis `Temperament`, ledger, and interlocking seats.

use egui::{ScrollArea, Ui};
use sim_core::{AgentCoords, CohortAxis, OrganisationId};

use crate::society_fmt::{format_credits, org_kind_tag, seat_domain_tag, selector_source_tag};
use crate::telemetry_detail::AgentCardSnapshot;
use crate::ui::theme::{
    BONE_WHITE, DIM_SLATE, draw_bipolar_bar, draw_fill_bar, mono_button, mono_chip, mono_small,
    mono_text, section_header,
};
use crate::ui::types::{
    IDEOLOGY_AXIS_LABELS, UiAction, UiTarget, UiWindowKind, cohort_axis_bucket_labels,
    cohort_axis_short_tag,
};

/// Decoded single-axis `AgentCoords` entry: `(axis, short_tag, bucket_label, raw_index)`.
pub type DecodedCoordAxis = (CohortAxis, &'static str, &'static str, u8);

/// Extracts the raw 10-axis bucket indices from `AgentCoords` in `CohortAxis::ALL` order.
pub const fn agent_coord_indices(coords: &AgentCoords) -> [u8; 10] {
    [
        coords.emp_status,
        coords.sector,
        coords.qual,
        coords.edu,
        coords.wealth,
        coords.attitude,
        coords.health,
        coords.age,
        coords.legal,
        coords.integration,
    ]
}

/// Decodes all 10 `AgentCoords` axes using canonical `CohortAxis` tags and bucket labels.
pub fn decode_agent_coords(coords: &AgentCoords) -> [DecodedCoordAxis; 10] {
    let raw = agent_coord_indices(coords);
    std::array::from_fn(|i| {
        let axis = CohortAxis::ALL[i];
        let idx = raw[i];
        let labels = cohort_axis_bucket_labels(axis);
        let bucket = labels.get(idx as usize).copied().unwrap_or("?");
        (axis, cohort_axis_short_tag(axis), bucket, idx)
    })
}

/// Returns `true` when an `Agent` occupies two or more interlocking `GovernanceSeat`s.
pub fn is_interlocking_agent(agent: &AgentCardSnapshot) -> bool {
    agent.seats.len() >= 2
}

/// Renders the full read-only `Agent` card. Returns `true` when `<- BACK` is clicked.
pub fn draw_agent_card(
    ui: &mut Ui,
    agent: &AgentCardSnapshot,
    previous_org: Option<OrganisationId>,
    is_pinned: bool,
    actions: &mut Vec<UiAction>,
) -> bool {
    let back_clicked = draw_agent_header(ui, agent, previous_org, is_pinned, actions);
    ui.separator();

    ScrollArea::vertical()
        .id_salt(("agent_card_scroll", agent.id.0))
        .show(ui, |ui| {
            draw_agent_ledger(ui, agent);
            ui.add_space(4.0);
            draw_agent_coords_section(ui, &agent.coords);
            ui.add_space(4.0);
            draw_ideology_section(ui, &agent.ideology.0);
            ui.add_space(4.0);
            draw_temperament_section(ui, agent);
            ui.add_space(4.0);
            draw_interlocking_seats(ui, agent, actions);
        });
    back_clicked
}

fn draw_agent_header(
    ui: &mut Ui,
    agent: &AgentCardSnapshot,
    previous_org: Option<OrganisationId>,
    is_pinned: bool,
    actions: &mut Vec<UiAction>,
) -> bool {
    let mut back_clicked = false;
    ui.horizontal_wrapped(|ui| {
        let back_label = if previous_org.is_some() {
            "<- BACK"
        } else {
            "<- LIST"
        };
        if mono_button(ui, back_label, false) {
            back_clicked = true;
        }
        let pin_label = if is_pinned { "UNPIN" } else { "PIN" };
        if mono_chip(ui, pin_label, is_pinned) {
            actions.push(UiAction::ToggleWatchPin(UiTarget::Agent(agent.id)));
        }
        if is_interlocking_agent(agent) {
            ui.label(mono_small(
                &format!("INTERLOCK ({})", agent.seats.len()),
                BONE_WHITE,
            ));
        }
    });

    ui.label(mono_text(
        &format!("{}  #{}", agent.name, agent.id.0),
        BONE_WHITE,
    ));

    ui.horizontal(|ui| {
        ui.label(mono_small(
            &format!("HOME NODE #{}", agent.home_node.node_index),
            DIM_SLATE,
        ));
        if mono_chip(ui, "FOCUS", false) {
            actions.push(UiAction::FocusCameraOnNode(agent.home_node));
        }
    });
    back_clicked
}

fn draw_agent_ledger(ui: &mut Ui, agent: &AgentCardSnapshot) {
    section_header(ui, "ACTOR LEDGER");
    let l = &agent.ledger;
    ui.label(mono_small(
        &format!(
            "CASH {}  DEBT {}",
            format_credits(l.cash_balance),
            format_credits(l.debt_balance),
        ),
        BONE_WHITE,
    ));
    ui.label(mono_small(
        &format!("CRED {}", format_credits(l.credit_limit)),
        DIM_SLATE,
    ));
}

fn draw_agent_coords_section(ui: &mut Ui, coords: &AgentCoords) {
    section_header(ui, "COHORT COORDS (10-AXIS)");
    let decoded = decode_agent_coords(coords);
    for pair in decoded.chunks(2) {
        ui.horizontal(|ui| {
            for &(_, tag, bucket, raw_idx) in pair {
                ui.label(mono_small(&format!("{tag:<4}: {bucket} [{raw_idx}]"), BONE_WHITE));
            }
        });
    }
}

fn draw_ideology_section(ui: &mut Ui, values: &[f32; 6]) {
    section_header(ui, "IDEOLOGY (-1 .. +1)");
    let bar_w = (ui.available_width() - 96.0).clamp(80.0, 220.0);
    for (idx, &(name, neg_pole, pos_pole)) in IDEOLOGY_AXIS_LABELS.iter().enumerate() {
        let v = if values[idx].is_finite() {
            values[idx].clamp(-1.0, 1.0)
        } else {
            0.0
        };
        ui.label(mono_small(&format!("{name}  {v:+.2}"), DIM_SLATE));
        ui.horizontal(|ui| {
            draw_bipolar_bar(ui, v, bar_w, 8.0);
        });
        ui.label(mono_small(&format!("{neg_pole}  <>  {pos_pole}"), DIM_SLATE));
    }
}

fn draw_temperament_section(ui: &mut Ui, agent: &AgentCardSnapshot) {
    section_header(ui, "TEMPERAMENT");
    let t = &agent.temperament;
    let bar_w = (ui.available_width() - 108.0).clamp(72.0, 180.0);
    for (label, value) in [
        ("CONV", t.conviction),
        ("SELF", t.self_interest),
        ("PRAG", t.pragmatism),
    ] {
        let v = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        ui.horizontal(|ui| {
            ui.label(mono_small(&format!("{label:<4}"), DIM_SLATE));
            draw_fill_bar(ui, v, bar_w, 8.0);
            ui.label(mono_small(&format!("{:>3.0}%", v * 100.0), BONE_WHITE));
        });
    }
}

fn draw_interlocking_seats(
    ui: &mut Ui,
    agent: &AgentCardSnapshot,
    actions: &mut Vec<UiAction>,
) {
    let header = if is_interlocking_agent(agent) {
        format!("SEATS / INTERLOCK ({})", agent.seats.len())
    } else {
        format!("SEATS ({})", agent.seats.len())
    };
    section_header(ui, &header);
    if agent.seats.is_empty() {
        ui.label(mono_small("NO ACTIVE GOVERNANCE SEATS", DIM_SLATE));
        return;
    }
    for seat in &agent.seats {
        let marker = if seat.is_proposer { "*" } else { " " };
        let pct = seat.power_weight.clamp(0.0, 1.0) * 100.0;
        let label = format!(
            "{marker}{} [{}] {} {:>3.0}% [{}]",
            seat.org_name,
            org_kind_tag(seat.org_kind),
            seat_domain_tag(seat.domain),
            pct,
            selector_source_tag(seat.selector_source),
        );
        if mono_button(ui, &label, false) {
            actions.push(UiAction::OpenWindow {
                kind: UiWindowKind::Org,
                target: Some(UiTarget::Organisation(seat.org_id)),
                lock: false,
            });
        }
    }
}
