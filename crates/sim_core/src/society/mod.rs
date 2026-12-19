//! Node-Primary `CohortGrid` demographics, decoupled cultural affinity matrix,
//! and crystallized 10-coordinate magnetic grain `Agent` components.

mod alloc;
mod clique;
pub mod cohort_grid;
mod max_flow;
pub mod transfers;

use bevy_ecs::prelude::{Component, Resource};
use serde::{Deserialize, Serialize};

use crate::governance::ActorLedger;
use crate::types::{AgentId, CultureId, SurfaceNodeId};

pub use self::cohort_grid::{
    COHORT_ACTIVE_CELLS, COHORT_AXIS_BUCKETS, COHORT_AXIS_COUNT, COHORT_GRID_LEN,
    COHORT_PAIR_COUNT, CohortAxis, CohortGrid, EmploymentStatus, MARGINAL_OFFSETS, PAIR_OFFSETS,
    Qualification, Sector,
};

/// Single global bilateral cultural affinity matrix (`N_cultures x N_cultures`, values in `0.0..=1.0`).
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct CultureAffinityMatrix {
    pub count: usize,
    pub values: Vec<f32>,
}

impl CultureAffinityMatrix {
    /// Builds an identity-initialized `count x count` cultural affinity matrix.
    pub fn identity(count: usize) -> Self {
        let mut values = vec![0.35_f32; count * count];
        for i in 0..count {
            values[i * count + i] = 1.0;
        }
        Self { count, values }
    }

    /// Reads bilateral affinity between `a` and `b`.
    pub fn affinity(&self, a: CultureId, b: CultureId) -> f32 {
        let ai = usize::from(a.0);
        let bi = usize::from(b.0);
        if ai >= self.count || bi >= self.count {
            return 0.0;
        }
        self.values[ai * self.count + bi]
    }
}

/// Exact 10-axis coordinate tuple binding a crystallized `Agent` to a single `CohortGrid` grain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AgentCoords {
    pub emp_status: u8,
    pub sector: u8,
    pub qual: u8,
    pub edu: u8,
    pub wealth: u8,
    pub attitude: u8,
    pub health: u8,
    pub age: u8,
    pub legal: u8,
    pub integration: u8,
}

/// Six continuous ideological preference axes in `[-1.0, +1.0]`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct IdeologyVector(pub [f32; 6]);

/// Three personal temperament weights blending ideology, self-interest, and selectorate pressure.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Temperament {
    pub conviction: f32,
    pub self_interest: f32,
    pub pragmatism: f32,
}

impl Default for Temperament {
    fn default() -> Self {
        Self {
            conviction: 0.40,
            self_interest: 0.30,
            pragmatism: 0.30,
        }
    }
}

/// Named crystallized individual human residing inside a `SurfaceNode`'s `CohortGrid`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct Agent {
    pub id: AgentId,
    pub name: String,
    pub home_node: SurfaceNodeId,
    pub coords: AgentCoords,
    pub ideology: IdeologyVector,
    pub temperament: Temperament,
    pub ledger: ActorLedger,
}
