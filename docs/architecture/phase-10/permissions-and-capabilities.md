# Permissions and Capabilities

Implemented in `engines/hg-mod-engine/src/permissions/mod.rs`.

## Deny-by-Default Model

`ModPermissions` is owned immutably by the host. Mods cannot mutate their permissions or grant themselves privileges. Requested capabilities are validated against `ModEngineConfig::allowed_capabilities` during registration **and** checked again at every host API boundary (`ModPermissions::require`).

| Capability | Default Host Policy | Enforces |
|---|---|---|
| `read_own_data` | Allowed | Isolated private storage reads |
| `write_own_data` | Allowed | Isolated private storage writes |
| `read_declared_assets` | Allowed | `check_mod_asset_access` |
| `register_mod_assets` | Allowed | `register_package_assets` |
| `subscribe_events` | Allowed | Event dispatch & registration |
| `log` | Allowed | `hg_log` & declarative activation log |
| `send_mod_network` | **Denied by default** | Must be explicitly enabled by host |
| `host_query` | **Denied by default** | Gates `hg_get_tick` |

Unrestricted filesystem, OS process, environment variable, credential, and raw socket capabilities **do not exist** in `ModCapability`.
