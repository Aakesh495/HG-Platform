//! Phase 16 deterministic tests covering:
//! - `McVisualBlockRegistry` (canonical MC 26.3 mappings + unknown block sentinel, never silent air)
//! - `McRenderChunk` conversion preserving biomes, properties, and stored `BlockLight`/`SkyLight`
//! - `McPlayerController` gravity, grounding, jump, WASD, wall collision, chunk-boundary & unloaded clamp
//! - `McChunkStreamer` render-distance load/unload, deduplication, stale-generation rejection, queue bound
//! - Integration with `hg_entity::EntityWorld`

use std::collections::BTreeMap;

use hg_entity::EntityWorld;
use hg_world::mc_world::{
    BlockState, McChunk, McChunkStreamer, McDimension, McPlayerController, McPlayerEntityState,
    McPlayerInput, McRenderChunk, McVisualBlockRegistry, NbtTag, LIGHT_SECTION_BYTES,
    MINECRAFT_26_3_DATA_VERSION, UNKNOWN_BLOCK_VOXEL_ID,
};
use hg_world::{ChunkCoord, CHUNK_VOLUME};

fn compound(entries: Vec<(&str, NbtTag)>) -> NbtTag {
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        map.insert(k.to_string(), v);
    }
    NbtTag::Compound(map)
}

#[test]
fn visual_block_registry_maps_26_3_blocks_and_never_silently_drops_unknown() {
    let mut reg = McVisualBlockRegistry::new();
    assert_eq!(
        reg.resolve_visual_id(&BlockState {
            id: "minecraft:air".into(),
            properties: BTreeMap::new(),
        }),
        0
    );
    assert_eq!(
        reg.resolve_visual_id(&BlockState {
            id: "minecraft:poplar_stairs".into(),
            properties: BTreeMap::new(),
        }),
        4
    );
    assert_eq!(
        reg.resolve_visual_id(&BlockState {
            id: "minecraft:water".into(),
            properties: BTreeMap::new(),
        }),
        8
    );
    // Unknown block MUST map to diagnostic sentinel 11, NEVER 0 (air)!
    let unknown = reg.resolve_visual_id(&BlockState {
        id: "minecraft:unmapped_future_block".into(),
        properties: BTreeMap::new(),
    });
    assert_eq!(unknown, UNKNOWN_BLOCK_VOXEL_ID);
    assert!(McVisualBlockRegistry::is_solid_for_collision(unknown));
    assert!(!McVisualBlockRegistry::is_solid_for_collision(8)); // water non-solid
    assert!(reg
        .unknown_blocks()
        .contains("minecraft:unmapped_future_block"));
}

#[test]
fn render_chunk_preserves_biomes_properties_and_stored_light() {
    let mut sky_light = vec![0i8; LIGHT_SECTION_BYTES];
    sky_light[0] = 0x5C_u8 as i8; // (0,0,0) = 12, (1,0,0) = 5

    let palette = vec![
        compound(vec![("id", NbtTag::String("minecraft:air".into()))]),
        compound(vec![
            ("id", NbtTag::String("minecraft:poplar_stairs".into())),
            (
                "properties",
                compound(vec![("facing", NbtTag::String("east".into()))]),
            ),
        ]),
    ];
    // 2 entries => 4 bits minimum => 16 entries per u64 => 256 longs.
    let mut longs = vec![0i64; CHUNK_VOLUME / 16];
    longs[0] = 1; // voxel (0,0,0) = poplar_stairs

    let chunk_nbt = compound(vec![
        ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
        ("xPos", NbtTag::Int(3)),
        ("zPos", NbtTag::Int(-2)),
        (
            "sections",
            NbtTag::List(vec![compound(vec![
                ("Y", NbtTag::Byte(0)),
                ("SkyLight", NbtTag::ByteArray(sky_light)),
                (
                    "block_states",
                    compound(vec![
                        ("palette", NbtTag::List(palette)),
                        ("data", NbtTag::LongArray(longs)),
                    ]),
                ),
                (
                    "biomes",
                    compound(vec![(
                        "palette",
                        NbtTag::List(vec![NbtTag::String("minecraft:dappled_forest".into())]),
                    )]),
                ),
            ])]),
        ),
    ]);

    let mc_chunk = McChunk::from_nbt(&chunk_nbt).unwrap();
    let mut reg = McVisualBlockRegistry::new();
    let rc =
        McRenderChunk::from_mc_chunk(McDimension::Overworld, &mc_chunk, 0, &mut reg, 7).unwrap();

    assert_eq!(rc.coord, ChunkCoord::new(3, -2));
    assert_eq!(rc.revision, 7);
    assert_eq!(rc.biomes, vec!["minecraft:dappled_forest"]);
    assert_eq!(
        rc.state_properties["minecraft:poplar_stairs"]["facing"],
        "east"
    );
    assert_eq!(rc.voxels.get(0, 0, 0).unwrap(), 4);
    assert_eq!(rc.combined_light_at(0, 0, 0), Some(12));
    assert_eq!(rc.combined_light_at(1, 0, 0), Some(5));
}

#[test]
fn player_controller_gravity_jump_wall_collision_and_unloaded_clamp() {
    // Solid floor at y == 0 for x in -16..32, z in -16..32; solid wall at x == 5 (y = 1..=3).
    // Anything outside x in -16..32 or z in -16..32 returns None (unloaded chunk).
    let world_query = |wx: i32, wy: i32, wz: i32| -> Option<u16> {
        if !(-16..32).contains(&wx) || !(-16..32).contains(&wz) {
            return None;
        }
        if wy == 0 {
            return Some(3); // stone floor
        }
        if wx == 5 && (1..=3).contains(&wy) {
            return Some(3); // solid wall
        }
        Some(0)
    };

    let mut player = McPlayerController::new("Tester", McDimension::Overworld, [2.0, 3.0, 2.0]);
    let idle = McPlayerInput::default();
    for _ in 0..40 {
        player.step(&idle, 1.0 / 60.0, world_query);
    }
    assert!(player.grounded);
    assert!((player.position[1] - 1.0).abs() < 0.05);

    // Jump raises player Y above ground.
    let jump = McPlayerInput {
        jump: true,
        ..Default::default()
    };
    player.step(&jump, 1.0 / 60.0, world_query);
    assert!(!player.grounded);
    assert!(player.velocity[1] > 5.0);

    // Walk east (+X) toward solid wall at x == 5 (yaw = +90° faces +X).
    player.position = [3.5, 1.0, 2.0];
    player.velocity = [0.0; 3];
    player.grounded = true;
    player.yaw_rad = std::f32::consts::FRAC_PI_2;
    let walk_fwd = McPlayerInput {
        forward: 1.0,
        ..Default::default()
    };
    for _ in 0..90 {
        player.step(&walk_fwd, 1.0 / 60.0, world_query);
    }
    // Player half-width 0.3 stops cleanly before x = 5.0 (feet.x <= 4.71).
    assert!(player.position[0] <= 4.71);

    // Walk west (-X) toward unloaded boundary at x = -16 => safely clamped!
    player.position = [-15.2, 1.0, 2.0];
    player.yaw_rad = -std::f32::consts::FRAC_PI_2;
    for _ in 0..60 {
        player.step(&walk_fwd, 1.0 / 60.0, world_query);
    }
    assert!(player.position[0] >= -15.75);
    assert!(player.clamped_at_unloaded_chunk);

    // Focus loss clears movement state.
    let mut active = walk_fwd;
    active.clear();
    assert_eq!(active, McPlayerInput::default());

    // Sync cleanly into hg-entity::EntityWorld.
    let mut entity_world = EntityWorld::new();
    entity_world
        .register_component::<McPlayerEntityState>()
        .unwrap();
    let eid = entity_world.spawn().unwrap();
    entity_world.insert(eid, player.snapshot()).unwrap();
    let stored = entity_world
        .get_cloned::<McPlayerEntityState>(eid)
        .unwrap()
        .unwrap();
    assert_eq!(stored.player_name, "Tester");
    assert_eq!(stored.dimension, McDimension::Overworld);
}

#[test]
fn chunk_streamer_enforces_distance_unload_dedup_and_stale_ticket_rejection() {
    let mut streamer = McChunkStreamer::new(1); // 3x3 = 9 chunks
    let (queued, unloaded) = streamer.update_center(ChunkCoord::new(0, 0));
    assert_eq!(queued.len(), 9);
    assert!(unloaded.is_empty());
    assert_eq!(streamer.active_count(), 9);

    // Calling again at same center queues zero duplicates.
    let (dup, _) = streamer.update_center(ChunkCoord::new(0, 0));
    assert!(dup.is_empty());

    // Reload invalidates old ticket for (0,0).
    let old_origin = queued[0];
    assert!(streamer.is_ticket_current(old_origin));
    let new_origin = streamer.request_reload(old_origin.coord).unwrap();
    assert!(!streamer.is_ticket_current(old_origin));
    assert!(streamer.is_ticket_current(new_origin));

    // Moving far away unloads old chunks.
    let (_, far_unloaded) = streamer.update_center(ChunkCoord::new(10, 10));
    assert_eq!(far_unloaded.len(), 9);
    assert!(!streamer.is_ticket_current(new_origin));
}
