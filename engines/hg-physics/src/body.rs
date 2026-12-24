//! World-scoped generational body identifiers, rigid-body dynamics state, and materials.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::{PhysicsError, PhysicsResult};
use crate::math::{validate_finite, Mat3, PhysicsTransform, Quat, Vec3, EPSILON};

static NEXT_PHYSICS_WORLD_ID: AtomicU64 = AtomicU64::new(1);

/// Unique identifier for an HG Physics World instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PhysicsWorldId(u64);

impl PhysicsWorldId {
    /// Allocates a process-unique world identifier.
    pub fn next() -> Self {
        Self(NEXT_PHYSICS_WORLD_ID.fetch_add(1, Ordering::Relaxed))
    }

    /// Creates an explicit deterministic world identifier (useful in tests).
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns the raw numeric identifier.
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Generational, world-scoped handle referencing a rigid body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BodyId {
    world_id: PhysicsWorldId,
    index: u32,
    generation: NonZeroU32,
}

impl BodyId {
    /// Constructs a handle from explicit parts.
    pub const fn from_parts(world_id: PhysicsWorldId, index: u32, generation: NonZeroU32) -> Self {
        Self {
            world_id,
            index,
            generation,
        }
    }

    /// Returns the owning physics world ID.
    pub const fn world_id(self) -> PhysicsWorldId {
        self.world_id
    }

    /// Returns the slot index within its owning world.
    pub const fn index(self) -> u32 {
        self.index
    }

    /// Returns the non-zero generation distinguishing reused slots.
    pub const fn generation(self) -> NonZeroU32 {
        self.generation
    }
}

/// Rigid-body motion category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyKind {
    /// Immovable geometry (infinite mass, zero velocity).
    Static,
    /// Fully simulated body driven by gravity, forces, impulses, and contacts.
    Dynamic,
    /// User-driven moving body with infinite effective mass against dynamic bodies.
    Kinematic,
}

/// Physical surface properties controlling bounce and sliding resistance.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicsMaterial {
    /// Coefficient of restitution in `[0.0, 1.0]` (`0` = inelastic, `1` = perfectly elastic).
    pub restitution: f64,
    /// Coulomb friction coefficient (`>= 0.0`).
    pub friction: f64,
}

impl Default for PhysicsMaterial {
    fn default() -> Self {
        Self {
            restitution: 0.2,
            friction: 0.5,
        }
    }
}

impl PhysicsMaterial {
    /// Creates and validates a physical surface material.
    pub fn new(restitution: f64, friction: f64) -> PhysicsResult<Self> {
        validate_finite(restitution, "restitution")?;
        validate_finite(friction, "friction")?;
        if !(0.0..=1.0).contains(&restitution) {
            return Err(PhysicsError::InvalidParameter {
                field: "restitution",
                message: format!("restitution {restitution} must be within [0.0, 1.0]"),
            });
        }
        if friction < 0.0 {
            return Err(PhysicsError::InvalidParameter {
                field: "friction",
                message: format!("friction {friction} must be >= 0.0"),
            });
        }
        Ok(Self {
            restitution,
            friction,
        })
    }

    /// Combines two surface materials deterministically (conservative minimum restitution, geometric-mean friction).
    #[inline]
    pub fn combine(a: Self, b: Self) -> Self {
        Self {
            restitution: a.restitution.min(b.restitution),
            friction: (a.friction * b.friction).sqrt(),
        }
    }
}

/// Validated creation parameters for a [`RigidBody`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RigidBodyDescriptor {
    /// Body category (`Static`, `Dynamic`, or `Kinematic`).
    pub kind: BodyKind,
    /// Initial world position in meters.
    pub position: Vec3,
    /// Initial unit orientation quaternion.
    pub rotation: Quat,
    /// Initial linear velocity in `m/s`.
    pub linear_velocity: Vec3,
    /// Initial angular velocity in `rad/s`.
    pub angular_velocity: Vec3,
    /// Mass in kilograms (`> 0` for `Dynamic`; ignored/set infinite for `Static`/`Kinematic`).
    pub mass: f64,
    /// Principal local inertia tensor diagonal (`kg*m^2`; each `> 0` for `Dynamic`).
    pub local_inertia: Vec3,
    /// Per-body gravity multiplier (`1.0` = normal gravity, `0.0` = weightless).
    pub gravity_scale: f64,
    /// Linear damping factor (`>= 0.0`, applied exponentially as `1 / (1 + d * dt)`).
    pub linear_damping: f64,
    /// Angular damping factor (`>= 0.0`).
    pub angular_damping: f64,
    /// Whether this body may enter sleep mode after remaining below speed thresholds.
    pub can_sleep: bool,
    /// Optional external entity correlation tag (e.g., future HG Entity Engine packed key).
    pub user_tag: u64,
}

impl Default for RigidBodyDescriptor {
    fn default() -> Self {
        Self {
            kind: BodyKind::Dynamic,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass: 1.0,
            local_inertia: Vec3::splat(1.0),
            gravity_scale: 1.0,
            linear_damping: 0.05,
            angular_damping: 0.05,
            can_sleep: true,
            user_tag: 0,
        }
    }
}

impl RigidBodyDescriptor {
    /// Creates a default static body descriptor at `position`.
    pub fn static_at(position: Vec3) -> Self {
        Self {
            kind: BodyKind::Static,
            position,
            mass: 0.0,
            local_inertia: Vec3::ZERO,
            gravity_scale: 0.0,
            can_sleep: true,
            ..Self::default()
        }
    }

    /// Creates a default dynamic body descriptor at `position` with `mass`.
    pub fn dynamic_at(position: Vec3, mass: f64) -> Self {
        Self {
            kind: BodyKind::Dynamic,
            position,
            mass,
            ..Self::default()
        }
    }

    /// Creates a default kinematic body descriptor at `position`.
    pub fn kinematic_at(position: Vec3) -> Self {
        Self {
            kind: BodyKind::Kinematic,
            position,
            mass: 0.0,
            local_inertia: Vec3::ZERO,
            gravity_scale: 0.0,
            can_sleep: false,
            ..Self::default()
        }
    }

    /// Validates all fields, returning a normalized rotation copy or structured error.
    pub fn validate(mut self) -> PhysicsResult<Self> {
        self.position.validate("position")?;
        self.rotation = self.rotation.validate_normalized("rotation")?;
        self.linear_velocity.validate("linear_velocity")?;
        self.angular_velocity.validate("angular_velocity")?;
        validate_finite(self.mass, "mass")?;
        self.local_inertia.validate("local_inertia")?;
        validate_finite(self.gravity_scale, "gravity_scale")?;
        validate_finite(self.linear_damping, "linear_damping")?;
        validate_finite(self.angular_damping, "angular_damping")?;

        if self.linear_damping < 0.0 {
            return Err(PhysicsError::InvalidParameter {
                field: "linear_damping",
                message: "linear_damping must be >= 0.0".to_owned(),
            });
        }
        if self.angular_damping < 0.0 {
            return Err(PhysicsError::InvalidParameter {
                field: "angular_damping",
                message: "angular_damping must be >= 0.0".to_owned(),
            });
        }
        if self.kind == BodyKind::Dynamic {
            if self.mass <= EPSILON {
                return Err(PhysicsError::InvalidParameter {
                    field: "mass",
                    message: format!("dynamic body mass must be > {EPSILON}, got {}", self.mass),
                });
            }
            if self.local_inertia.x <= EPSILON
                || self.local_inertia.y <= EPSILON
                || self.local_inertia.z <= EPSILON
            {
                return Err(PhysicsError::InvalidParameter {
                    field: "local_inertia",
                    message: "dynamic body local_inertia components must all be > 0".to_owned(),
                });
            }
        } else if self.mass < 0.0 {
            return Err(PhysicsError::InvalidParameter {
                field: "mass",
                message: "mass cannot be negative".to_owned(),
            });
        }
        Ok(self)
    }
}

/// Simulated rigid-body state owned inside [`crate::world::PhysicsWorld`].
#[derive(Debug, Clone, PartialEq)]
pub struct RigidBody {
    /// Motion category.
    pub kind: BodyKind,
    /// Current world-space position (`m`).
    pub position: Vec3,
    /// Current unit orientation quaternion.
    pub rotation: Quat,
    /// Linear velocity (`m/s`).
    pub linear_velocity: Vec3,
    /// Angular velocity (`rad/s`).
    pub angular_velocity: Vec3,
    /// Mass in kilograms (`0.0` denotes infinite mass for static/kinematic bodies).
    pub mass: f64,
    /// Inverse mass (`0.0` for static/kinematic bodies).
    pub inv_mass: f64,
    /// Principal local inverse inertia diagonal.
    pub inv_inertia_local: Vec3,
    /// Per-body gravity multiplier.
    pub gravity_scale: f64,
    /// Linear velocity damping (`>= 0.0`).
    pub linear_damping: f64,
    /// Angular velocity damping (`>= 0.0`).
    pub angular_damping: f64,
    /// Accumulated continuous force cleared after each fixed step.
    pub force_acc: Vec3,
    /// Accumulated continuous torque cleared after each fixed step.
    pub torque_acc: Vec3,
    /// Whether this body is permitted to sleep.
    pub can_sleep: bool,
    /// Current sleeping state.
    pub sleeping: bool,
    /// Accumulated time spent below sleep velocity thresholds (seconds).
    pub sleep_timer: f64,
    /// External correlation tag (e.g., entity identifier).
    pub user_tag: u64,
}

impl RigidBody {
    /// Builds a validated rigid body from `desc`.
    pub fn from_descriptor(desc: RigidBodyDescriptor) -> PhysicsResult<Self> {
        let d = desc.validate()?;
        let (mass, inv_mass, inv_inertia_local) = if d.kind == BodyKind::Dynamic {
            (
                d.mass,
                1.0 / d.mass,
                Vec3::new(
                    1.0 / d.local_inertia.x,
                    1.0 / d.local_inertia.y,
                    1.0 / d.local_inertia.z,
                ),
            )
        } else {
            (0.0, 0.0, Vec3::ZERO)
        };
        Ok(Self {
            kind: d.kind,
            position: d.position,
            rotation: d.rotation,
            linear_velocity: d.linear_velocity,
            angular_velocity: d.angular_velocity,
            mass,
            inv_mass,
            inv_inertia_local,
            gravity_scale: d.gravity_scale,
            linear_damping: d.linear_damping,
            angular_damping: d.angular_damping,
            force_acc: Vec3::ZERO,
            torque_acc: Vec3::ZERO,
            can_sleep: d.can_sleep && d.kind == BodyKind::Dynamic,
            sleeping: false,
            sleep_timer: 0.0,
            user_tag: d.user_tag,
        })
    }

    /// Returns the world transform (`position`, `rotation`).
    #[inline]
    pub const fn transform(&self) -> PhysicsTransform {
        PhysicsTransform::new(self.position, self.rotation)
    }

    /// Computes the world-space inverse inertia tensor `R * I^-1 * R^T`.
    #[inline]
    pub fn inv_inertia_world(&self) -> Mat3 {
        if self.kind != BodyKind::Dynamic {
            return Mat3::from_diagonal(Vec3::ZERO);
        }
        self.rotation
            .to_mat3()
            .transform_diag_inertia(self.inv_inertia_local)
    }

    /// Wakes the body up and resets its sleep accumulator.
    #[inline]
    pub fn wake_up(&mut self) {
        self.sleeping = false;
        self.sleep_timer = 0.0;
    }

    /// Forces the body to sleep (dynamic bodies only) and zeroes its velocities and accumulators.
    pub fn sleep(&mut self) {
        if self.kind == BodyKind::Dynamic && self.can_sleep {
            self.sleeping = true;
            self.sleep_timer = 0.0;
            self.linear_velocity = Vec3::ZERO;
            self.angular_velocity = Vec3::ZERO;
            self.force_acc = Vec3::ZERO;
            self.torque_acc = Vec3::ZERO;
        }
    }

    /// Accumulates a continuous world-space force at the center of mass (wakes body).
    pub fn apply_force(&mut self, force: Vec3) -> PhysicsResult<()> {
        force.validate("force")?;
        if self.kind != BodyKind::Dynamic {
            return Ok(());
        }
        if force.length_sq() > EPSILON * EPSILON {
            self.wake_up();
        }
        self.force_acc += force;
        Ok(())
    }

    /// Accumulates a continuous world-space torque (wakes body).
    pub fn apply_torque(&mut self, torque: Vec3) -> PhysicsResult<()> {
        torque.validate("torque")?;
        if self.kind != BodyKind::Dynamic {
            return Ok(());
        }
        if torque.length_sq() > EPSILON * EPSILON {
            self.wake_up();
        }
        self.torque_acc += torque;
        Ok(())
    }

    /// Accumulates a force at a world-space point (inducing both force and torque).
    pub fn apply_force_at_point(&mut self, force: Vec3, world_point: Vec3) -> PhysicsResult<()> {
        force.validate("force")?;
        world_point.validate("world_point")?;
        if self.kind != BodyKind::Dynamic {
            return Ok(());
        }
        self.apply_force(force)?;
        let r = world_point - self.position;
        self.apply_torque(r.cross(force))?;
        Ok(())
    }

    /// Immediately applies a linear velocity impulse (`kg*m/s`) at center of mass.
    pub fn apply_impulse(&mut self, impulse: Vec3) -> PhysicsResult<()> {
        impulse.validate("impulse")?;
        if self.kind != BodyKind::Dynamic {
            return Ok(());
        }
        if impulse.length_sq() > EPSILON * EPSILON {
            self.wake_up();
        }
        self.linear_velocity += impulse * self.inv_mass;
        Ok(())
    }

    /// Immediately applies an angular impulse (`kg*m^2/s`).
    pub fn apply_angular_impulse(&mut self, angular_impulse: Vec3) -> PhysicsResult<()> {
        angular_impulse.validate("angular_impulse")?;
        if self.kind != BodyKind::Dynamic {
            return Ok(());
        }
        if angular_impulse.length_sq() > EPSILON * EPSILON {
            self.wake_up();
        }
        self.angular_velocity += self.inv_inertia_world().mul_vec3(angular_impulse);
        Ok(())
    }

    /// Computes total kinetic energy (`0.5 * m * v^2 + 0.5 * w^T * I * w` approx using local inertia).
    pub fn kinetic_energy(&self) -> f64 {
        if self.kind != BodyKind::Dynamic {
            return 0.0;
        }
        let lin = 0.5 * self.mass * self.linear_velocity.length_sq();
        let w_local = self.rotation.conjugate().rotate_vec3(self.angular_velocity);
        let ix = if self.inv_inertia_local.x > 0.0 {
            1.0 / self.inv_inertia_local.x
        } else {
            0.0
        };
        let iy = if self.inv_inertia_local.y > 0.0 {
            1.0 / self.inv_inertia_local.y
        } else {
            0.0
        };
        let iz = if self.inv_inertia_local.z > 0.0 {
            1.0 / self.inv_inertia_local.z
        } else {
            0.0
        };
        let ang = 0.5
            * (ix * w_local.x * w_local.x
                + iy * w_local.y * w_local.y
                + iz * w_local.z * w_local.z);
        lin + ang
    }
}
