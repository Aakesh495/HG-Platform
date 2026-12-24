//! Deterministic 3D Sweep-and-Prune (SAP) broad-phase collision detection.

use crate::shape::Aabb3;

/// Entry tracked by the broad phase referencing a collider slot index.
#[derive(Debug, Clone, Copy)]
pub struct BroadPhaseEntry {
    /// Collider slot index.
    pub collider_idx: usize,
    /// Owning body slot index.
    pub body_idx: usize,
    /// Whether the owning body is static.
    pub is_static: bool,
    /// Cached world-space bounding box.
    pub aabb: Aabb3,
}

/// Deterministic X-axis Sweep-and-Prune broad phase producing sorted unique candidate pairs.
///
/// Design notes:
/// - Infinite planes are excluded from the finite AABB sweep list and paired explicitly
///   with non-static finite entries to avoid polluting AABB bounds with `±inf`.
/// - Static-vs-static pairs are skipped early.
/// - Zero `unsafe` code; reuses scratch buffers across simulation ticks.
#[derive(Debug, Default)]
pub struct BroadPhaseSap {
    sorted_entries: Vec<BroadPhaseEntry>,
    planes: Vec<(usize, usize)>,
}

impl BroadPhaseSap {
    /// Creates an empty broad-phase structure.
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds the sweep buffer from `finite` entries and `planes` (`(collider_idx, body_idx)`),
    /// appending candidate `(collider_a, collider_b)` index pairs into `out_pairs`.
    pub fn compute_pairs(
        &mut self,
        finite: &[BroadPhaseEntry],
        planes: &[(usize, usize)],
        out_pairs: &mut Vec<(usize, usize)>,
    ) {
        out_pairs.clear();
        self.sorted_entries.clear();
        self.sorted_entries.extend_from_slice(finite);
        self.planes.clear();
        self.planes.extend_from_slice(planes);

        // Deterministic sort by (min.x, collider_idx).
        self.sorted_entries.sort_by(|a, b| {
            a.aabb
                .min
                .x
                .total_cmp(&b.aabb.min.x)
                .then_with(|| a.collider_idx.cmp(&b.collider_idx))
        });

        let n = self.sorted_entries.len();
        for i in 0..n {
            let ea = self.sorted_entries[i];
            let max_x = ea.aabb.max.x;
            for eb in &self.sorted_entries[(i + 1)..] {
                if eb.aabb.min.x > max_x {
                    break;
                }
                if ea.body_idx == eb.body_idx || (ea.is_static && eb.is_static) {
                    continue;
                }
                if ea.aabb.intersects(eb.aabb) {
                    let pair = if ea.collider_idx < eb.collider_idx {
                        (ea.collider_idx, eb.collider_idx)
                    } else {
                        (eb.collider_idx, ea.collider_idx)
                    };
                    out_pairs.push(pair);
                }
            }
        }

        // Pair every infinite plane with every finite non-static entry.
        for &(plane_col, plane_body) in &self.planes {
            for e in &self.sorted_entries {
                if e.is_static || e.body_idx == plane_body {
                    continue;
                }
                let pair = if plane_col < e.collider_idx {
                    (plane_col, e.collider_idx)
                } else {
                    (e.collider_idx, plane_col)
                };
                out_pairs.push(pair);
            }
        }
    }

    /// Estimated heap bytes held by reusable broad-phase buffers.
    pub fn estimated_bytes(&self) -> u64 {
        let e = self.sorted_entries.capacity() * std::mem::size_of::<BroadPhaseEntry>();
        let p = self.planes.capacity() * std::mem::size_of::<(usize, usize)>();
        (e + p) as u64
    }
}
