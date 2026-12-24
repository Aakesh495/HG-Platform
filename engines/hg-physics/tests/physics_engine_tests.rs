use std::sync::{Arc, Mutex};
use std::time::Duration;

use hg_core::{Engine, EngineConfig, SubsystemBudgetLimit};
use hg_entity::{
    EntityEngineSubsystem, EntityScheduler, EntityTransform, EntityVelocity, EntityWorld,
    PhysicsBridge, ENTITY_ENGINE_SUBSYSTEM_ID,
};
use hg_physics::{
    collide_shapes, BodyKind, ColliderDescriptor, CollisionFilter, ConstraintKind, PhysicsConfig,
    PhysicsDiagnosticsSnapshot, PhysicsEngineSubsystem, PhysicsError, PhysicsMaterial,
    PhysicsTransform, PhysicsWorld, PhysicsWorldHook, PhysicsWorldId, PhysicsWorldState, Quat,
    QueryFilter, Ray, RigidBodyDescriptor, Shape, Vec3, PHYSICS_ENGINE_SUBSYSTEM_ID,
};

#[test]
fn rigid_body_types_forces_impulses_damping_and_validation() {
    let mut world = PhysicsWorld::new();
    world.initialize().unwrap();
    world.start().unwrap();

    // Invalid parameters and NaN rejected deterministically.
    assert!(matches!(
        world.add_body(RigidBodyDescriptor::dynamic_at(Vec3::ZERO, 0.0)),
        Err(PhysicsError::InvalidParameter { field: "mass", .. })
    ));
    assert!(matches!(
        world.add_body(RigidBodyDescriptor::dynamic_at(
            Vec3::new(f64::NAN, 0.0, 0.0),
            1.0
        )),
        Err(PhysicsError::NonFiniteValue { field: "position" })
    ));

    let s = world
        .add_body(RigidBodyDescriptor::static_at(Vec3::new(0.0, -5.0, 0.0)))
        .unwrap();
    let k = world
        .add_body(RigidBodyDescriptor {
            linear_velocity: Vec3::new(2.0, 0.0, 0.0),
            ..RigidBodyDescriptor::kinematic_at(Vec3::ZERO)
        })
        .unwrap();
    let d = world
        .add_body(RigidBodyDescriptor {
            gravity_scale: 1.0,
            linear_damping: 0.2,
            can_sleep: false,
            ..RigidBodyDescriptor::dynamic_at(Vec3::new(0.0, 10.0, 0.0), 2.0)
        })
        .unwrap();

    assert_eq!(world.body(s).unwrap().kind, BodyKind::Static);
    world
        .body_mut(d)
        .unwrap()
        .apply_force(Vec3::new(10.0, 0.0, 0.0))
        .unwrap();
    world
        .body_mut(d)
        .unwrap()
        .apply_force_at_point(Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 11.0, 0.0))
        .unwrap();
    world
        .body_mut(d)
        .unwrap()
        .apply_impulse(Vec3::new(0.0, 2.0, 0.0))
        .unwrap();
    assert!(world.body(d).unwrap().linear_velocity.y > 0.9);

    for _ in 0..30 {
        world.step_fixed(1.0 / 60.0);
    }

    assert_eq!(world.body(s).unwrap().position, Vec3::new(0.0, -5.0, 0.0));
    assert!(world.body(k).unwrap().position.x > 0.9);
    assert!(world.body(d).unwrap().position.x > 0.0);
    assert!(world.body(d).unwrap().angular_velocity.length() > 0.0);
    // Gravity pulled dynamic body downward compared to no-gravity baseline.
    assert!(world.body(d).unwrap().position.y < 10.0);
}

#[test]
fn rigid_body_sleeping_and_waking_on_impulse_or_impact() {
    let mut world = PhysicsWorld::with_config(
        PhysicsWorldId::from_raw(10),
        PhysicsConfig {
            gravity: Vec3::ZERO,
            sleep_linear_threshold: 0.1,
            sleep_angular_threshold: 0.1,
            sleep_time_threshold: 0.2,
            ..PhysicsConfig::default()
        },
    )
    .unwrap();
    world.initialize().unwrap();
    world.start().unwrap();

    let b = world
        .add_body(RigidBodyDescriptor {
            can_sleep: true,
            ..RigidBodyDescriptor::dynamic_at(Vec3::ZERO, 1.0)
        })
        .unwrap();
    for _ in 0..20 {
        world.step_fixed(1.0 / 60.0);
    }
    assert!(world.body(b).unwrap().sleeping);

    world
        .body_mut(b)
        .unwrap()
        .apply_impulse(Vec3::new(2.0, 0.0, 0.0))
        .unwrap();
    assert!(!world.body(b).unwrap().sleeping);
}

#[test]
fn narrowphase_covers_all_supported_shape_pairs_and_non_overlap() {
    let id_tf = PhysicsTransform::IDENTITY;
    let rot_tf = PhysicsTransform::new(
        Vec3::new(0.8, 0.0, 0.0),
        Quat::from_axis_angle(Vec3::Y, std::f64::consts::FRAC_PI_4).unwrap(),
    );

    let sphere = Shape::Sphere { radius: 0.6 };
    let aabb = Shape::Aabb {
        half_extents: Vec3::splat(0.5),
    };
    let obb = Shape::Obb {
        half_extents: Vec3::new(0.6, 0.4, 0.5),
    };
    let capsule = Shape::Capsule {
        half_height: 0.5,
        radius: 0.3,
    };
    let plane = Shape::Plane {
        normal: Vec3::Y,
        offset: -0.2,
    };

    assert!(collide_shapes(
        sphere,
        id_tf,
        sphere,
        PhysicsTransform::new(Vec3::new(0.8, 0.0, 0.0), Quat::IDENTITY)
    )
    .is_some());
    assert!(collide_shapes(
        sphere,
        id_tf,
        sphere,
        PhysicsTransform::new(Vec3::new(5.0, 0.0, 0.0), Quat::IDENTITY)
    )
    .is_none());
    assert!(collide_shapes(
        sphere,
        id_tf,
        aabb,
        PhysicsTransform::new(Vec3::new(0.9, 0.0, 0.0), Quat::IDENTITY)
    )
    .is_some());
    assert!(collide_shapes(sphere, id_tf, obb, rot_tf).is_some());
    assert!(collide_shapes(
        sphere,
        id_tf,
        capsule,
        PhysicsTransform::new(Vec3::new(0.7, 0.2, 0.0), Quat::IDENTITY)
    )
    .is_some());
    assert!(collide_shapes(sphere, id_tf, plane, id_tf).is_some());
    assert!(collide_shapes(
        aabb,
        id_tf,
        aabb,
        PhysicsTransform::new(Vec3::new(0.7, 0.0, 0.0), Quat::IDENTITY)
    )
    .is_some());
    assert!(collide_shapes(obb, id_tf, obb, rot_tf).is_some());
    assert!(collide_shapes(obb, id_tf, plane, id_tf).is_some());
    assert!(collide_shapes(
        capsule,
        id_tf,
        capsule,
        PhysicsTransform::new(Vec3::new(0.4, 0.0, 0.0), Quat::IDENTITY)
    )
    .is_some());
    assert!(collide_shapes(capsule, id_tf, obb, rot_tf).is_some());
    assert!(collide_shapes(capsule, id_tf, plane, id_tf).is_some());
    assert!(collide_shapes(plane, id_tf, plane, id_tf).is_none());
}

#[test]
fn collision_response_restitution_friction_sensors_and_energy_stability() {
    let mut world = PhysicsWorld::new();
    world.initialize().unwrap();
    world.start().unwrap();

    let ground = world
        .add_body(RigidBodyDescriptor::static_at(Vec3::ZERO))
        .unwrap();
    world
        .add_collider(
            ColliderDescriptor::new(
                ground,
                Shape::Plane {
                    normal: Vec3::Y,
                    offset: 0.0,
                },
            )
            .with_material(PhysicsMaterial::new(0.8, 0.7).unwrap()),
        )
        .unwrap();

    // Bouncing ball with high restitution (cannot exceed initial energy!).
    let ball = world
        .add_body(RigidBodyDescriptor {
            can_sleep: false,
            ..RigidBodyDescriptor::dynamic_at(Vec3::new(0.0, 3.0, 0.0), 1.0)
        })
        .unwrap();
    world
        .add_collider(
            ColliderDescriptor::new(ball, Shape::Sphere { radius: 0.5 })
                .with_material(PhysicsMaterial::new(0.8, 0.5).unwrap()),
        )
        .unwrap();

    // Sliding ball slowed by Coulomb friction.
    let slider = world
        .add_body(RigidBodyDescriptor {
            linear_velocity: Vec3::new(4.0, 0.0, 0.0),
            can_sleep: false,
            ..RigidBodyDescriptor::dynamic_at(Vec3::new(5.0, 0.5, 0.0), 1.0)
        })
        .unwrap();
    world
        .add_collider(
            ColliderDescriptor::new(slider, Shape::Sphere { radius: 0.5 })
                .with_material(PhysicsMaterial::new(0.0, 0.9).unwrap()),
        )
        .unwrap();

    // Sensor volume detects ball pass-through without deflecting it.
    let sensor_body = world
        .add_body(RigidBodyDescriptor::static_at(Vec3::new(0.0, 1.5, 0.0)))
        .unwrap();
    world
        .add_collider(
            ColliderDescriptor::new(sensor_body, Shape::Sphere { radius: 0.8 })
                .as_sensor(true)
                .with_filter(CollisionFilter::new(0b10, 0b11)),
        )
        .unwrap();

    let mut saw_bounce = false;
    let mut saw_sensor = false;
    let mut max_y_after_bounce = 0.0f64;
    let initial_y = 3.0f64;

    for _ in 0..240 {
        world.step_fixed(1.0 / 60.0);
        let b = world.body(ball).unwrap();
        assert!(b.position.is_finite());
        assert!(b.position.y >= 0.3); // no excessive ground tunneling
        if b.linear_velocity.y > 0.5 {
            saw_bounce = true;
        }
        if saw_bounce {
            max_y_after_bounce = max_y_after_bounce.max(b.position.y);
        }
        if !world.sensor_overlaps().is_empty() {
            saw_sensor = true;
        }
    }

    assert!(saw_bounce);
    assert!(saw_sensor);
    assert!(max_y_after_bounce <= initial_y + 0.05);
    assert!(world.body(slider).unwrap().linear_velocity.x < 1.0);
}

#[test]
fn constraints_queries_filtering_and_cascade_cleanup() {
    let mut world = PhysicsWorld::with_config(
        PhysicsWorldId::from_raw(42),
        PhysicsConfig {
            gravity: Vec3::ZERO,
            ..PhysicsConfig::default()
        },
    )
    .unwrap();
    world.initialize().unwrap();
    world.start().unwrap();

    let a = world
        .add_body(RigidBodyDescriptor::static_at(Vec3::ZERO))
        .unwrap();
    let b = world
        .add_body(RigidBodyDescriptor {
            can_sleep: false,
            ..RigidBodyDescriptor::dynamic_at(Vec3::new(4.0, 0.0, 0.0), 1.0)
        })
        .unwrap();
    let col_a = world
        .add_collider(
            ColliderDescriptor::new(a, Shape::Sphere { radius: 0.5 })
                .with_filter(CollisionFilter::new(0b01, 0b11)),
        )
        .unwrap();
    let _col_b = world
        .add_collider(
            ColliderDescriptor::new(
                b,
                Shape::Obb {
                    half_extents: Vec3::splat(0.5),
                },
            )
            .with_filter(CollisionFilter::new(0b10, 0b11)),
        )
        .unwrap();

    let con = world
        .add_constraint(
            a,
            b,
            ConstraintKind::Distance {
                anchor_a: Vec3::ZERO,
                anchor_b: Vec3::ZERO,
                rest_length: 2.0,
            },
        )
        .unwrap();
    world.step_fixed(1.0 / 60.0);
    let dist = world.body(b).unwrap().position.distance(Vec3::ZERO);
    assert!((dist - 2.0).abs() < 0.05);

    // Invalid ray direction rejected.
    assert!(matches!(
        Ray::new(Vec3::ZERO, Vec3::ZERO),
        Err(PhysicsError::InvalidParameter {
            field: "ray.direction",
            ..
        })
    ));

    let ray = Ray::new(Vec3::new(-5.0, 0.0, 0.0), Vec3::X).unwrap();
    let hit = world
        .raycast(
            ray,
            20.0,
            QueryFilter {
                layer_mask: 0b01,
                include_sensors: true,
                include_static: true,
            },
        )
        .unwrap()
        .expect("layer 0b01 sphere hit");
    assert_eq!(hit.collider, col_a);
    assert!((hit.distance - 4.5).abs() < 1e-6);

    let overlaps = world
        .overlap_shape(
            Shape::Sphere { radius: 0.7 },
            PhysicsTransform::IDENTITY,
            QueryFilter::default(),
        )
        .unwrap();
    assert_eq!(overlaps.len(), 1);
    assert_eq!(overlaps[0].body, a);

    let closest = world
        .closest_point(Vec3::new(0.0, 1.5, 0.0), QueryFilter::default())
        .unwrap()
        .unwrap();
    assert_eq!(closest.body, a);
    assert!((closest.distance - 1.0).abs() < 1e-6);

    // Removing body cascades to attached colliders and constraints.
    world.remove_body(b).unwrap();
    assert!(matches!(
        world.remove_constraint(con),
        Err(PhysicsError::StaleConstraint(_))
    ));
    assert_eq!(world.diagnostics_snapshot().collider_count, 1);
    assert_eq!(world.diagnostics_snapshot().constraint_count, 0);
}

#[test]
fn lifecycle_accumulator_determinism_and_world_isolation() {
    let make_world = |raw_id: u64| {
        let mut w = PhysicsWorld::with_config(
            PhysicsWorldId::from_raw(raw_id),
            PhysicsConfig {
                max_substeps: 3,
                fixed_dt_secs: 1.0 / 60.0,
                ..PhysicsConfig::default()
            },
        )
        .unwrap();
        w.initialize().unwrap();
        let b = w
            .add_body(RigidBodyDescriptor::dynamic_at(
                Vec3::new(1.0, 5.0, -2.0),
                1.5,
            ))
            .unwrap();
        (w, b)
    };

    let (mut w1, b1) = make_world(1);
    let (mut w2, b2) = make_world(2);
    assert!(matches!(
        w1.body(b2),
        Err(PhysicsError::WorldMismatch { .. })
    ));

    // Max substeps clamp prevents spiral of death.
    assert_eq!(w1.step(1.0).unwrap(), 3);
    assert_eq!(w2.step(1.0).unwrap(), 3);
    assert_eq!(w1.body(b1).unwrap().position, w2.body(b2).unwrap().position);
    assert_eq!(
        w1.body(b1).unwrap().linear_velocity,
        w2.body(b2).unwrap().linear_velocity
    );

    w1.pause().unwrap();
    assert_eq!(w1.state(), PhysicsWorldState::Paused);
    assert_eq!(w1.step(0.1).unwrap(), 0);
    w1.resume().unwrap();
    assert_eq!(w1.state(), PhysicsWorldState::Running);
    w1.reset().unwrap();
    assert_eq!(w1.diagnostics_snapshot().body_count, 0);
    w1.shutdown();
    assert_eq!(w1.state(), PhysicsWorldState::ShutDown);
    assert!(matches!(
        w1.add_body(RigidBodyDescriptor::dynamic_at(Vec3::ZERO, 1.0)),
        Err(PhysicsError::InvalidLifecycleState { .. })
    ));
}

struct MockWorldHook {
    world_id: PhysicsWorldId,
    events: Arc<Mutex<Vec<&'static str>>>,
}
impl PhysicsWorldHook for MockWorldHook {
    fn world_id(&self) -> PhysicsWorldId {
        self.world_id
    }
    fn on_physics_initialized(&mut self, _: &PhysicsWorld) -> hg_physics::PhysicsResult<()> {
        self.events.lock().unwrap().push("init");
        Ok(())
    }
    fn on_physics_stepped(&mut self, _: &PhysicsWorld, _: f64) -> hg_physics::PhysicsResult<()> {
        self.events.lock().unwrap().push("step");
        Ok(())
    }
    fn on_physics_closing(&mut self, _: &PhysicsWorld) {
        self.events.lock().unwrap().push("close");
    }
}

struct HgPhysicsToEntityBridge {
    physics: PhysicsWorld,
    pairs: Vec<(hg_entity::EntityId, hg_physics::BodyId)>,
}
impl PhysicsBridge for HgPhysicsToEntityBridge {
    fn sync_to_physics(
        &mut self,
        world: &EntityWorld,
        dt_secs: f32,
    ) -> hg_entity::EntityResult<()> {
        for &(eid, bid) in &self.pairs {
            if let Some(v) = world.get_cloned::<EntityVelocity>(eid)? {
                if let Ok(b) = self.physics.body_mut(bid) {
                    b.linear_velocity = Vec3::new(v.vx, v.vy, v.vz);
                }
            }
        }
        let _ = self.physics.step(dt_secs as f64);
        Ok(())
    }
    fn sync_from_physics(&mut self, world: &mut EntityWorld) -> hg_entity::EntityResult<()> {
        for &(eid, bid) in &self.pairs {
            if let Ok(b) = self.physics.body(bid) {
                world.insert(
                    eid,
                    EntityTransform {
                        x: b.position.x,
                        y: b.position.y,
                        z: b.position.z,
                    },
                )?;
                world.insert(
                    eid,
                    EntityVelocity {
                        vx: b.linear_velocity.x,
                        vy: b.linear_velocity.y,
                        vz: b.linear_velocity.z,
                    },
                )?;
            }
        }
        Ok(())
    }
}

#[test]
fn mounts_inside_hg_core_engine_and_bridges_hg_entity() {
    let wid = PhysicsWorldId::from_raw(55);
    let mut pw = PhysicsWorld::with_config(wid, PhysicsConfig::default()).unwrap();
    pw.add_body(RigidBodyDescriptor::dynamic_at(
        Vec3::new(0.0, 5.0, 0.0),
        1.0,
    ))
    .unwrap();

    let hook_events = Arc::new(Mutex::new(Vec::new()));
    let mut psub = PhysicsEngineSubsystem::new(pw);
    psub.set_world_hook(Box::new(MockWorldHook {
        world_id: wid,
        events: hook_events.clone(),
    }));

    // Also prove live hg_entity::PhysicsBridge adapter inside the same hg_core::Engine!
    let mut ew = EntityWorld::new();
    ew.register_component::<EntityTransform>().unwrap();
    ew.register_component::<EntityVelocity>().unwrap();
    let e = ew.spawn().unwrap();
    ew.insert(
        e,
        EntityTransform {
            x: 0.0,
            y: 10.0,
            z: 0.0,
        },
    )
    .unwrap();
    ew.insert(
        e,
        EntityVelocity {
            vx: 0.0,
            vy: 0.0,
            vz: 0.0,
        },
    )
    .unwrap();

    let mut bridge_pw = PhysicsWorld::new();
    bridge_pw.initialize().unwrap();
    bridge_pw.start().unwrap();
    let bb = bridge_pw
        .add_body(RigidBodyDescriptor::dynamic_at(
            Vec3::new(0.0, 10.0, 0.0),
            1.0,
        ))
        .unwrap();

    let mut esub = EntityEngineSubsystem::new(ew, EntityScheduler::new());
    esub.set_physics_bridge(Box::new(HgPhysicsToEntityBridge {
        physics: bridge_pw,
        pairs: vec![(e, bb)],
    }));

    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .register_subsystem(psub)
        .unwrap()
        .register_subsystem(esub)
        .unwrap()
        .build()
        .unwrap();
    engine
        .register_budget_subsystem(
            PHYSICS_ENGINE_SUBSYSTEM_ID,
            SubsystemBudgetLimit {
                soft_limit_bytes: 1024 * 1024,
                hard_limit_bytes: 4 * 1024 * 1024,
            },
        )
        .unwrap();
    engine
        .register_budget_subsystem(
            ENTITY_ENGINE_SUBSYSTEM_ID,
            SubsystemBudgetLimit {
                soft_limit_bytes: 1024 * 1024,
                hard_limit_bytes: 4 * 1024 * 1024,
            },
        )
        .unwrap();

    engine.initialize().unwrap();
    engine.start().unwrap();
    let _ = engine.step_frame(Duration::from_millis(50)).unwrap();

    let snap = engine
        .subsystems()
        .get::<PhysicsEngineSubsystem>()
        .unwrap()
        .diagnostics_snapshot();
    let json = serde_json::to_string(&snap).unwrap();
    let rt: PhysicsDiagnosticsSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(rt.body_count, 1);
    assert!(rt.step_count >= 1);

    let tf = engine
        .subsystems()
        .get::<EntityEngineSubsystem>()
        .unwrap()
        .world()
        .get_cloned::<EntityTransform>(e)
        .unwrap()
        .unwrap();
    assert!(tf.y < 10.0); // synced from PhysicsWorld gravity step

    let metrics = engine.diagnostics().registry().snapshot();
    assert!(metrics
        .iter()
        .any(|m| m.name == "hg.physics.body_count" && m.value == 1.0));
    assert!(metrics
        .iter()
        .any(|m| m.name == "hg.physics.estimated_memory_bytes" && m.value > 0.0));

    engine.shutdown().unwrap();
    let evs = hook_events.lock().unwrap().clone();
    assert!(evs.contains(&"init"));
    assert!(evs.contains(&"step"));
    assert!(evs.contains(&"close"));
}

#[test]
fn multipoint_manifolds_exact_capsule_obb_spring_hinge_and_box_stack() {
    use hg_physics::collide_shapes_manifold;

    // 1. Multi-point contact manifolds (4 corners for flat Aabb-Aabb and Obb-Plane).
    let box_s = Shape::Aabb {
        half_extents: Vec3::splat(0.5),
    };
    let (_, _, c_aa) = collide_shapes_manifold(
        box_s,
        PhysicsTransform::IDENTITY,
        box_s,
        PhysicsTransform::new(Vec3::new(0.0, 0.9, 0.0), Quat::IDENTITY),
    )
    .expect("overlapping AABBs");
    assert_eq!(c_aa, 4);

    let obb_s = Shape::Obb {
        half_extents: Vec3::splat(0.5),
    };
    let plane_s = Shape::Plane {
        normal: Vec3::Y,
        offset: 0.0,
    };
    let (_, _, c_op) = collide_shapes_manifold(
        obb_s,
        PhysicsTransform::new(Vec3::new(0.0, 0.45, 0.0), Quat::IDENTITY),
        plane_s,
        PhysicsTransform::IDENTITY,
    )
    .expect("flat OBB on plane");
    assert_eq!(c_op, 4);

    // 2. Exact mid-segment Capsule-OBB contact (small box tucked beside capsule at y=0.7 offset, far from endpoints ±3).
    let long_cap = Shape::Capsule {
        half_height: 3.0,
        radius: 0.25,
    };
    let tiny_obb = Shape::Obb {
        half_extents: Vec3::splat(0.1),
    };
    assert!(
        collide_shapes_manifold(
            long_cap,
            PhysicsTransform::IDENTITY,
            tiny_obb,
            PhysicsTransform::new(Vec3::new(0.32, 0.7, 0.0), Quat::IDENTITY),
        )
        .is_some(),
        "exact golden-section capsule-OBB must catch mid-segment contact"
    );

    // 3. Spring and Hinge constraints + warm-started 3-box resting stack.
    let mut world = PhysicsWorld::new();
    world.initialize().unwrap();
    world.start().unwrap();
    let ground = world
        .add_body(RigidBodyDescriptor::static_at(Vec3::ZERO))
        .unwrap();
    world
        .add_collider(ColliderDescriptor::new(ground, plane_s))
        .unwrap();

    // Spring suspends dynamic body beneath static anchor.
    let anchor = world
        .add_body(RigidBodyDescriptor::static_at(Vec3::new(10.0, 10.0, 0.0)))
        .unwrap();
    let bob = world
        .add_body(RigidBodyDescriptor {
            can_sleep: false,
            ..RigidBodyDescriptor::dynamic_at(Vec3::new(10.0, 7.0, 0.0), 1.0)
        })
        .unwrap();
    world
        .add_constraint(
            anchor,
            bob,
            ConstraintKind::Spring {
                anchor_a: Vec3::ZERO,
                anchor_b: Vec3::ZERO,
                rest_length: 2.0,
                stiffness: 60.0,
                damping: 8.0,
            },
        )
        .unwrap();

    // Hinge keeps pendulum body attached to static pivot along Z axis.
    let pivot = world
        .add_body(RigidBodyDescriptor::static_at(Vec3::new(-10.0, 5.0, 0.0)))
        .unwrap();
    let arm = world
        .add_body(RigidBodyDescriptor {
            can_sleep: false,
            angular_velocity: Vec3::new(1.5, 0.5, 1.0), // off-axis spin removed by hinge
            ..RigidBodyDescriptor::dynamic_at(Vec3::new(-9.0, 5.0, 0.0), 1.0)
        })
        .unwrap();
    world
        .add_constraint(
            pivot,
            arm,
            ConstraintKind::Hinge {
                anchor_a: Vec3::ZERO,
                anchor_b: Vec3::new(-1.0, 0.0, 0.0),
                axis_a: Vec3::Z,
                axis_b: Vec3::Z,
            },
        )
        .unwrap();

    // 3-box vertical stack with warm-starting.
    let mut stack = Vec::new();
    for i in 0..3 {
        let b = world
            .add_body(RigidBodyDescriptor::dynamic_at(
                Vec3::new(0.0, 0.5 + i as f64 * 1.01, 0.0),
                1.0,
            ))
            .unwrap();
        world
            .add_collider(
                ColliderDescriptor::new(
                    b,
                    Shape::Aabb {
                        half_extents: Vec3::splat(0.5),
                    },
                )
                .with_material(PhysicsMaterial::new(0.0, 0.8).unwrap()),
            )
            .unwrap();
        stack.push(b);
    }

    for _ in 0..180 {
        world.step_fixed(1.0 / 60.0);
    }

    // Spring bob stayed bounded near rest length (~2.16m with 1kg under 9.81/60).
    let spring_dist = world
        .body(bob)
        .unwrap()
        .position
        .distance(Vec3::new(10.0, 10.0, 0.0));
    assert!(spring_dist > 1.5 && spring_dist < 3.0);

    // Hinge arm stayed aligned and off-axis angular velocity was suppressed.
    let arm_b = world.body(arm).unwrap();
    assert!(arm_b.position.distance(Vec3::new(-10.0, 5.0, 0.0)) < 1.25);
    assert!(arm_b.angular_velocity.x.abs() < 0.05);
    assert!(arm_b.angular_velocity.y.abs() < 0.05);

    // Box stack stayed upright and above ground without interpenetration explosion.
    let y0 = world.body(stack[0]).unwrap().position.y;
    let y1 = world.body(stack[1]).unwrap().position.y;
    let y2 = world.body(stack[2]).unwrap().position.y;
    assert!(y0 > 0.4 && y0 < 0.65);
    assert!(y1 > y0 + 0.85 && y1 < y0 + 1.15);
    assert!(y2 > y1 + 0.85 && y2 < y1 + 1.15);

    // BVH raycast hits top box cleanly.
    let ray = Ray::new(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -1.0, 0.0)).unwrap();
    let hit = world
        .raycast(ray, 20.0, QueryFilter::default())
        .unwrap()
        .unwrap();
    assert_eq!(hit.body, stack[2]);
}
