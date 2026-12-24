# Game Rules, Player Integration, and Interaction Framework

## Game Rules (`GameRulesRegistry`)

Generic versioned rules supporting `Bool`, `Int`, `Float` (finite-checked), and `Text` (control-char
checked) with numeric/length bounds and all-or-nothing `apply_snapshot` validation.

## Player Controller (`PlayerRegistry`)

- Binds each `PlayerId` to a validated `hg_entity::EntityId` and optional `hg_physics::BodyId`.
- Platform-independent `PlayerInputCommand` validates ownership (`caller == cmd.player_id`),
  monotonic sequence numbers (replay rejection), finite bounded movement intent (`[-1.0, 1.0]`),
  and pitch bounds (`[-pi/2, pi/2]`).
- Delegates velocity/jump impulses directly to `hg_physics::PhysicsWorld` — no duplicate physics.

## Interaction System (`InteractionManager`)

- Targets must be typed `InteractionTarget::Entity(EntityId)` or `Resource(AssetId)`.
- Enforces finite range `[0, max_range_m]`, target availability, `InteractionPermission`
  (`Anyone`/`OwnerOnly`/`Denied`), and deterministic tick-based cooldowns.
- Supports authorized script cancellation without bypassing validation.
