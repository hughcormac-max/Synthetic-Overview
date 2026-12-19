//! Per-node `life_support_fulfillment` and `consumer_fulfillment` tracking and aggregation.

use bevy_ecs::prelude::World;

use crate::assets::ClassAArchetype;
use crate::resources::{CommodityId, CommodityTier, ResourceCategory};
use crate::world::NodeEconomy;

use super::scratch::{EconNodeWork, commodity_flat_idx};

pub(super) const FOOD_T1_IDX: usize =
    commodity_flat_idx(CommodityId::new(ResourceCategory::Food, CommodityTier::T1));
pub(super) const WATER_T1_IDX: usize =
    commodity_flat_idx(CommodityId::new(ResourceCategory::Volatiles, CommodityTier::T1));
pub(super) const AID_T1_IDX: usize =
    commodity_flat_idx(CommodityId::new(ResourceCategory::Aid, CommodityTier::T1));

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)]
pub(super) struct FulfillmentTracker {
    pub housing_food_nom: f64,
    pub housing_food_act: f64,
    pub housing_water_nom: f64,
    pub housing_water_act: f64,
    pub housing_power_sum: f64,
    pub housing_power_w: f64,
    pub hospital_aid_nom: f64,
    pub hospital_aid_act: f64,
    pub hospital_power_sum: f64,
    pub hospital_power_w: f64,
    pub retail_goods_nom: f64,
    pub retail_goods_act: f64,
    pub school_goods_nom: f64,
    pub school_goods_act: f64,
    pub has_housing: bool,
    pub has_hospital: bool,
    pub has_retail: bool,
    pub has_school: bool,
}

pub(super) fn record_fulfillment_input(
    archetype: ClassAArchetype,
    cidx: usize,
    cat: ResourceCategory,
    nom: f64,
    take: f64,
    ft: &mut FulfillmentTracker,
) {
    match archetype {
        ClassAArchetype::Housing => {
            if cidx == FOOD_T1_IDX {
                ft.housing_food_nom += nom;
                ft.housing_food_act += take;
            } else if cidx == WATER_T1_IDX {
                ft.housing_water_nom += nom;
                ft.housing_water_act += take;
            }
        }
        ClassAArchetype::Hospital if cidx == AID_T1_IDX => {
            ft.hospital_aid_nom += nom;
            ft.hospital_aid_act += take;
        }
        ClassAArchetype::RetailHub if cat == ResourceCategory::Goods => {
            ft.retail_goods_nom += nom;
            ft.retail_goods_act += take;
        }
        ClassAArchetype::School if cat == ResourceCategory::Goods => {
            ft.school_goods_nom += nom;
            ft.school_goods_act += take;
        }
        _ => {}
    }
}

pub(super) fn finalize_fulfillment(
    nw: &EconNodeWork,
    ft: &FulfillmentTracker,
    avail_food: f64,
    avail_water: f64,
) -> (f32, f32) {
    let housing_f = compute_housing_fulfillment(ft);
    let hospital_f = if ft.has_hospital && ft.hospital_aid_nom > 0.0 {
        (ft.hospital_aid_act / ft.hospital_aid_nom).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let input_ls = match (ft.has_housing, ft.has_hospital) {
        (true, true) => 0.70 * housing_f + 0.30 * hospital_f,
        (true, false) => housing_f,
        (false, true) => hospital_f,
        (false, false) => {
            if avail_food > 0.0 || avail_water > 0.0 {
                1.0
            } else {
                0.0
            }
        }
    };

    let p0_power = if nw.has_p0_hint {
        f64::from(nw.p0_power_hint).clamp(0.0, 1.0)
    } else if ft.hospital_power_w > 0.0 {
        (ft.hospital_power_sum / ft.hospital_power_w).clamp(0.0, 1.0)
    } else if ft.housing_power_w > 0.0 {
        (ft.housing_power_sum / ft.housing_power_w).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let ls = (0.75 * input_ls + 0.25 * p0_power).clamp(0.0, 1.0) as f32;
    let cons = compute_consumer_fulfillment(ft);
    (ls, cons)
}

fn compute_housing_fulfillment(ft: &FulfillmentTracker) -> f64 {
    if !ft.has_housing {
        return 1.0;
    }
    let mut s = 0.0;
    let mut c = 0.0;
    if ft.housing_food_nom > 0.0 {
        s += (ft.housing_food_act / ft.housing_food_nom).clamp(0.0, 1.0);
        c += 1.0;
    }
    if ft.housing_water_nom > 0.0 {
        s += (ft.housing_water_act / ft.housing_water_nom).clamp(0.0, 1.0);
        c += 1.0;
    }
    if c > 0.0 { s / c } else { 1.0 }
}

fn compute_consumer_fulfillment(ft: &FulfillmentTracker) -> f32 {
    let retail_f = if ft.has_retail && ft.retail_goods_nom > 0.0 {
        (ft.retail_goods_act / ft.retail_goods_nom).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let school_f = if ft.has_school && ft.school_goods_nom > 0.0 {
        (ft.school_goods_act / ft.school_goods_nom).clamp(0.0, 1.0)
    } else {
        1.0
    };
    match (ft.has_retail, ft.has_school) {
        (true, true) => (0.60 * retail_f + 0.40 * school_f).clamp(0.0, 1.0) as f32,
        (true, false) => retail_f as f32,
        (false, true) => school_f as f32,
        (false, false) => 1.0,
    }
}

pub(super) fn update_no_stack_fulfillment(world: &World, nw: &mut EconNodeWork) {
    let p0 = if nw.has_p0_hint {
        f64::from(nw.p0_power_hint).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let food_ok = world.get::<NodeEconomy>(nw.entity).is_none_or(|e| {
        let f = e
            .stockpiles
            .get(CommodityId::new(ResourceCategory::Food, CommodityTier::T1));
        f.max_cap_kt <= 0.0 || f.current_kt > 0.0
    });
    let input_ls = if food_ok { 1.0 } else { 0.0 };
    nw.life_support_f = (0.75 * input_ls + 0.25 * p0).clamp(0.0, 1.0) as f32;
    nw.consumer_f = 1.0;
    nw.dirty_fulfillment = true;
}
