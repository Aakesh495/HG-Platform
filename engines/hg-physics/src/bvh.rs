//! Zero-`unsafe`, deterministic AABB Bounding Volume Hierarchy (BVH) for spatial queries.

use crate::math::{Vec3, EPSILON};
use crate::query::Ray;
use crate::shape::Aabb3;

/// Leaf item stored inside [`Bvh`].
#[derive(Debug, Clone, Copy)]
pub struct BvhItem {
    /// External collider slot index.
    pub collider_idx: usize,
    /// World-space bounding box.
    pub aabb: Aabb3,
}

#[derive(Debug, Clone, Copy)]
struct BvhNode {
    bounds: Aabb3,
    left: u32,
    right: u32,
    item_idx: u32,
    is_leaf: bool,
}

/// Binary AABB Bounding Volume Hierarchy using longest-axis median splits.
///
/// Properties:
/// - Zero `unsafe` code; flat contiguous `Vec<BvhNode>` layout for cache locality.
/// - Deterministic split order (`centroid`, then `collider_idx`).
/// - Accelerates `raycast`, `overlap_shape`, and `closest_point` queries.
#[derive(Debug, Default)]
pub struct Bvh {
    nodes: Vec<BvhNode>,
    items: Vec<BvhItem>,
}

impl Bvh {
    /// Creates an empty BVH.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if no items are indexed.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Returns the number of indexed leaves.
    #[inline]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Rebuilds the BVH deterministically from `items` (reuses internal allocations).
    pub fn rebuild(&mut self, items: &[BvhItem]) {
        self.nodes.clear();
        self.items.clear();
        self.items.extend_from_slice(items);
        if self.items.is_empty() {
            return;
        }
        let n = self.items.len();
        self.nodes.reserve(n * 2);
        let _ = self.build_range(0, n);
    }

    fn build_range(&mut self, start: usize, end: usize) -> u32 {
        let mut bounds = self.items[start].aabb;
        for item in &self.items[(start + 1)..end] {
            bounds = Aabb3 {
                min: bounds.min.min(item.aabb.min),
                max: bounds.max.max(item.aabb.max),
            };
        }
        let count = end - start;
        if count == 1 {
            let idx = self.nodes.len() as u32;
            self.nodes.push(BvhNode {
                bounds,
                left: 0,
                right: 0,
                item_idx: start as u32,
                is_leaf: true,
            });
            return idx;
        }

        let ext = bounds.max - bounds.min;
        let axis = if ext.x >= ext.y && ext.x >= ext.z {
            0
        } else if ext.y >= ext.z {
            1
        } else {
            2
        };

        self.items[start..end].sort_by(|a, b| {
            let ca = a.aabb.center().axis(axis);
            let cb = b.aabb.center().axis(axis);
            ca.total_cmp(&cb)
                .then_with(|| a.collider_idx.cmp(&b.collider_idx))
        });

        let mid = start + count / 2;
        let node_idx = self.nodes.len() as u32;
        self.nodes.push(BvhNode {
            bounds,
            left: 0,
            right: 0,
            item_idx: 0,
            is_leaf: false,
        });
        let left = self.build_range(start, mid);
        let right = self.build_range(mid, end);
        self.nodes[node_idx as usize].left = left;
        self.nodes[node_idx as usize].right = right;
        node_idx
    }

    /// Visits every leaf whose AABB intersects `ray` within `[0, max_dist]`.
    /// The callback returns an updated tighter `max_dist` limit.
    pub fn query_ray(
        &self,
        ray: Ray,
        mut max_dist: f64,
        mut on_leaf: impl FnMut(usize, f64) -> f64,
    ) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = Vec::with_capacity(32);
        stack.push(0u32);
        while let Some(node_idx) = stack.pop() {
            let node = self.nodes[node_idx as usize];
            if node
                .bounds
                .raycast(ray.origin, ray.direction, max_dist)
                .is_none()
            {
                continue;
            }
            if node.is_leaf {
                let col_idx = self.items[node.item_idx as usize].collider_idx;
                let next_limit = on_leaf(col_idx, max_dist);
                if next_limit.is_finite() && next_limit < max_dist {
                    max_dist = next_limit;
                }
            } else {
                stack.push(node.right);
                stack.push(node.left);
            }
        }
    }

    /// Visits every leaf whose AABB overlaps `query_bounds`.
    pub fn query_aabb(&self, query_bounds: Aabb3, mut on_leaf: impl FnMut(usize)) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = Vec::with_capacity(32);
        stack.push(0u32);
        while let Some(node_idx) = stack.pop() {
            let node = self.nodes[node_idx as usize];
            if !node.bounds.intersects(query_bounds) {
                continue;
            }
            if node.is_leaf {
                on_leaf(self.items[node.item_idx as usize].collider_idx);
            } else {
                stack.push(node.right);
                stack.push(node.left);
            }
        }
    }

    /// Branch-and-bound closest-point search over indexed finite leaves.
    /// `eval_leaf` returns `Some(distance)` for accepted matching colliders.
    pub fn query_closest(
        &self,
        point: Vec3,
        mut best_dist: f64,
        mut eval_leaf: impl FnMut(usize) -> Option<f64>,
    ) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = Vec::with_capacity(32);
        stack.push(0u32);
        while let Some(node_idx) = stack.pop() {
            let node = self.nodes[node_idx as usize];
            if point_aabb_distance(point, node.bounds) > best_dist + EPSILON {
                continue;
            }
            if node.is_leaf {
                let col_idx = self.items[node.item_idx as usize].collider_idx;
                if let Some(d) = eval_leaf(col_idx) {
                    if d < best_dist {
                        best_dist = d;
                    }
                }
            } else {
                let ld = point_aabb_distance(point, self.nodes[node.left as usize].bounds);
                let rd = point_aabb_distance(point, self.nodes[node.right as usize].bounds);
                if ld <= rd {
                    if rd <= best_dist + EPSILON {
                        stack.push(node.right);
                    }
                    if ld <= best_dist + EPSILON {
                        stack.push(node.left);
                    }
                } else {
                    if ld <= best_dist + EPSILON {
                        stack.push(node.left);
                    }
                    if rd <= best_dist + EPSILON {
                        stack.push(node.right);
                    }
                }
            }
        }
    }

    /// Estimated heap bytes held by BVH nodes and leaf arrays.
    pub fn estimated_bytes(&self) -> u64 {
        let n = self.nodes.capacity() * std::mem::size_of::<BvhNode>();
        let i = self.items.capacity() * std::mem::size_of::<BvhItem>();
        (n + i) as u64
    }
}

#[inline]
fn point_aabb_distance(p: Vec3, aabb: Aabb3) -> f64 {
    let clamped = Vec3::new(
        p.x.clamp(aabb.min.x, aabb.max.x),
        p.y.clamp(aabb.min.y, aabb.max.y),
        p.z.clamp(aabb.min.z, aabb.max.z),
    );
    p.distance(clamped)
}
