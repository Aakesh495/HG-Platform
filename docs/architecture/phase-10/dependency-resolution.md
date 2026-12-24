# Dependency Resolution

Implemented in `engines/hg-mod-engine/src/dependency/mod.rs`.

## Guarantees

- Rejects duplicate `ModId` entries (`ModError::DuplicateMod`).
- Checks explicit `conflicts` SemVer ranges symmetrically (`ModError::Conflict`).
- Validates all required dependencies (`ModError::MissingDependency`, `ModError::DependencyVersionMismatch`).
- Optional dependencies are validated when present (mismatch fails explicitly) and recorded in `ResolutionPlan::skipped_optional` when absent.
- Uses **Kahn's topological sort with a `BTreeSet` ready queue**, guaranteeing identical lexicographically tie-broken load order regardless of input slice order.
- Detects cycles and runs DFS to report the exact cycle path (e.g., `cyc_a -> cyc_b -> cyc_a`).
