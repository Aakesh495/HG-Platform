//! Sandboxed pure-Rust `wasmi` scripting runtime implementing the `hg_script_v1` ABI.
//!
//! ## Security Properties
//! - Reuses a shared fuel-metered [`wasmi::Engine`] (from `hg-mod-engine`) — no duplicate VM.
//! - Zero WASI imports: any import outside `hg_script_v1` fails `prepare()` immediately.
//! - Per-script isolated [`wasmi::Store`] with [`wasmi::StoreLimits`] capping linear memory,
//!   table elements, memories (`1`), instances (`1`), and tables (`2`).
//! - Bounded, non-blocking, capability-checked host functions.
//! - Typed trap handling (`OutOfFuel`, `StackOverflow`, and general traps isolated per script).
//!
//! ## Honest Limitations
//! - `wasmi` uses cooperative fuel metering; it cannot preempt a blocking host call. All host
//!   imports here are strictly in-memory, bounded, and non-blocking.
//! - Shared-process WASM execution does not eliminate timing side channels.
//! - Reported memory usage is a logical linear-memory estimate, not OS-enforced RSS.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hg_mod_engine::sanitize_mod_log;
use wasmi::{
    Caller, Engine as WasmEngine, Instance, Linker, Module, ResourceLimiter, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc,
};

use crate::api::{
    status, MAX_DEFERRED_PAYLOAD_BYTES, MAX_DEFERRED_REQUESTS_PER_CALL, MAX_DEFERRED_TAG_BYTES,
    MAX_KEY_BYTES, MAX_LOG_BYTES, MAX_RESOURCE_KEY_BYTES, MAX_STORAGE_VALUE_BYTES,
    SCRIPT_API_VERSION_CODE, SCRIPT_HOST_MODULE,
};
use crate::error::{ScriptError, ScriptResult};
use crate::events::ScriptEvent;
use crate::manifest::ScriptRuntimeKind;
use crate::permissions::{ScriptCapability, ScriptPermissions};
use crate::runtime::{DeferredTaskRequest, ScriptContext, ScriptRuntime, ScriptRuntimeUsage};
use crate::script::ScriptId;
use crate::storage::validate_storage_key;

struct ScriptHostState {
    script_id: ScriptId,
    permissions: ScriptPermissions,
    current_tick: u64,
    log_budget: usize,
    logs: Vec<String>,
    config_snapshot: BTreeMap<String, String>,
    storage: BTreeMap<String, String>,
    storage_bytes: u64,
    storage_quota_bytes: u64,
    storage_dirty: bool,
    approved_resources: BTreeSet<String>,
    deferred_requests: Vec<DeferredTaskRequest>,
    deferred_this_call: usize,
    capability_denials: u64,
    trap_count: u64,
    limits: StoreLimits,
}

impl ResourceLimiter for ScriptHostState {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool, wasmi::errors::LimiterError> {
        self.limits.memory_growing(current, desired, maximum)
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool, wasmi::errors::LimiterError> {
        self.limits.table_growing(current, desired, maximum)
    }

    fn instances(&self) -> usize {
        self.limits.instances()
    }

    fn tables(&self) -> usize {
        self.limits.tables()
    }

    fn memories(&self) -> usize {
        self.limits.memories()
    }
}

fn read_guest_utf8(
    caller: &Caller<'_, ScriptHostState>,
    ptr: i32,
    len: i32,
    max_len: usize,
) -> Option<String> {
    if ptr < 0 || len < 0 || (len as usize) > max_len {
        return None;
    }
    let memory = caller.get_export("memory").and_then(|e| e.into_memory())?;
    let mut buf = vec![0u8; len as usize];
    memory.read(caller, ptr as usize, &mut buf).ok()?;
    String::from_utf8(buf).ok()
}

fn write_guest_bytes(
    caller: &mut Caller<'_, ScriptHostState>,
    ptr: i32,
    cap: i32,
    data: &[u8],
) -> i32 {
    if ptr < 0 || cap < 0 {
        return status::INVALID_INPUT;
    }
    if data.len() > cap as usize {
        return status::BUFFER_TOO_SMALL;
    }
    let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
        return status::INVALID_INPUT;
    };
    if memory.write(&mut *caller, ptr as usize, data).is_err() {
        return status::INVALID_INPUT;
    }
    data.len() as i32
}

fn estimate_storage_bytes(map: &BTreeMap<String, String>) -> u64 {
    map.iter()
        .map(|(k, v)| k.len() as u64 + v.len() as u64 + 8)
        .sum()
}

fn tag_code(tag: &str) -> i32 {
    // Stable deterministic FNV-1a 32-bit hash folded to non-negative i32.
    let mut h: u32 = 0x811c_9dc5;
    for b in tag.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    (h & 0x7fff_ffff) as i32
}

/// Pure-Rust `wasmi` runtime executing one isolated HG script instance.
pub struct WasmScriptRuntime {
    engine: Arc<WasmEngine>,
    module: Option<Module>,
    store: Option<Store<ScriptHostState>>,
    instance: Option<Instance>,
    fn_init: Option<TypedFunc<(), i32>>,
    fn_on_tick: Option<TypedFunc<i64, i32>>,
    fn_on_event: Option<TypedFunc<i32, i32>>,
    fn_on_deferred: Option<TypedFunc<i32, i32>>,
    fn_shutdown: Option<TypedFunc<(), ()>>,
    fuel_consumed: u64,
    last_call_fuel: u64,
    trap_count: u64,
    capability_denials: u64,
    total_logs: u64,
    last_memory_bytes: u64,
    hot_reloadable: bool,
}

impl WasmScriptRuntime {
    /// Creates a new sandboxed script runtime bound to a shared [`wasmi::Engine`].
    pub fn new(engine: Arc<WasmEngine>, hot_reloadable: bool) -> Self {
        Self {
            engine,
            module: None,
            store: None,
            instance: None,
            fn_init: None,
            fn_on_tick: None,
            fn_on_event: None,
            fn_on_deferred: None,
            fn_shutdown: None,
            fuel_consumed: 0,
            last_call_fuel: 0,
            trap_count: 0,
            capability_denials: 0,
            total_logs: 0,
            last_memory_bytes: 0,
            hot_reloadable,
        }
    }

    fn sync_host_counters(&mut self) {
        if let Some(s) = self.store.as_ref() {
            self.capability_denials = s.data().capability_denials;
            self.trap_count = s.data().trap_count;
        }
    }

    fn update_memory_snapshot(&mut self) {
        if let (Some(store), Some(instance)) = (self.store.as_mut(), self.instance.as_ref()) {
            self.last_memory_bytes = instance
                .get_memory(&*store, "memory")
                .map(|m| m.data_size(&*store) as u64)
                .unwrap_or(0);
        }
    }

    fn run_metered<T, F>(&mut self, script_id: &ScriptId, budget: u64, f: F) -> ScriptResult<T>
    where
        F: FnOnce(&mut Store<ScriptHostState>) -> Result<T, wasmi::Error>,
    {
        let Some(store) = self.store.as_mut() else {
            return Err(ScriptError::Runtime {
                script_id: script_id.clone(),
                message: "script WASM store is not initialized".to_owned(),
            });
        };
        store.data_mut().deferred_this_call = 0;
        store
            .set_fuel(budget.max(1))
            .map_err(|e| ScriptError::Runtime {
                script_id: script_id.clone(),
                message: format!("failed setting script fuel budget: {e}"),
            })?;
        let res = f(store);
        let remaining = store.get_fuel().unwrap_or(0);
        let spent = budget.max(1).saturating_sub(remaining);
        self.last_call_fuel = spent;
        self.fuel_consumed = self.fuel_consumed.saturating_add(spent);
        self.sync_host_counters();
        self.update_memory_snapshot();

        match res {
            Ok(v) => Ok(v),
            Err(err) => {
                self.trap_count = self.trap_count.saturating_add(1);
                if let Some(s) = self.store.as_mut() {
                    s.data_mut().trap_count = self.trap_count;
                }
                match err.as_trap_code() {
                    Some(wasmi::TrapCode::OutOfFuel) => Err(ScriptError::OutOfFuel {
                        script_id: script_id.clone(),
                    }),
                    Some(wasmi::TrapCode::StackOverflow) => Err(ScriptError::Trap {
                        script_id: script_id.clone(),
                        message: "stack overflow trapped".to_owned(),
                    }),
                    _ => Err(ScriptError::Trap {
                        script_id: script_id.clone(),
                        message: format!("{err}"),
                    }),
                }
            }
        }
    }

    fn build_linker(
        engine: &WasmEngine,
        script_id: &ScriptId,
    ) -> ScriptResult<Linker<ScriptHostState>> {
        let mut linker = Linker::new(engine);
        let bind_err = |name: &str, e: wasmi::errors::LinkerError| ScriptError::Runtime {
            script_id: script_id.clone(),
            message: format!("failed binding {name}: {e}"),
        };

        // 1. hg_script_api_version() -> i32
        linker
            .func_wrap(SCRIPT_HOST_MODULE, "hg_script_api_version", || -> i32 {
                SCRIPT_API_VERSION_CODE
            })
            .map_err(|e| bind_err("hg_script_api_version", e))?;

        // 2. hg_script_get_tick() -> i64
        linker
            .func_wrap(
                SCRIPT_HOST_MODULE,
                "hg_script_get_tick",
                |mut caller: Caller<'_, ScriptHostState>| -> Result<i64, wasmi::Error> {
                    if !caller.data().permissions.has(ScriptCapability::ReadTick) {
                        caller.data_mut().capability_denials =
                            caller.data().capability_denials.saturating_add(1);
                        return Err(wasmi::Error::new(format!(
                            "permission denied for script '{}': missing read_tick",
                            caller.data().script_id
                        )));
                    }
                    Ok(caller.data().current_tick as i64)
                },
            )
            .map_err(|e| bind_err("hg_script_get_tick", e))?;

        // 3. hg_script_get_id(out_ptr, out_cap) -> i32
        linker
            .func_wrap(
                SCRIPT_HOST_MODULE,
                "hg_script_get_id",
                |mut caller: Caller<'_, ScriptHostState>, out_ptr: i32, out_cap: i32| -> i32 {
                    if !caller
                        .data()
                        .permissions
                        .has(ScriptCapability::ReadIdentity)
                    {
                        caller.data_mut().capability_denials =
                            caller.data().capability_denials.saturating_add(1);
                        return status::PERMISSION_DENIED;
                    }
                    let id_bytes = caller.data().script_id.as_str().as_bytes().to_vec();
                    write_guest_bytes(&mut caller, out_ptr, out_cap, &id_bytes)
                },
            )
            .map_err(|e| bind_err("hg_script_get_id", e))?;

        // 4. hg_script_has_capability(cap_id) -> i32
        linker
            .func_wrap(
                SCRIPT_HOST_MODULE,
                "hg_script_has_capability",
                |caller: Caller<'_, ScriptHostState>, cap_id: i32| -> i32 {
                    match ScriptCapability::from_abi_id(cap_id) {
                        Some(cap) if caller.data().permissions.has(cap) => 1,
                        _ => 0,
                    }
                },
            )
            .map_err(|e| bind_err("hg_script_has_capability", e))?;

        // 5. hg_script_log(level, ptr, len) -> i32
        linker
            .func_wrap(
                SCRIPT_HOST_MODULE,
                "hg_script_log",
                |mut caller: Caller<'_, ScriptHostState>, level: i32, ptr: i32, len: i32| -> i32 {
                    if !caller.data().permissions.has(ScriptCapability::Log) {
                        caller.data_mut().capability_denials =
                            caller.data().capability_denials.saturating_add(1);
                        return status::PERMISSION_DENIED;
                    }
                    if caller.data().logs.len() >= caller.data().log_budget {
                        return status::LIMIT_EXCEEDED;
                    }
                    let Some(msg) = read_guest_utf8(&caller, ptr, len, MAX_LOG_BYTES) else {
                        return status::INVALID_INPUT;
                    };
                    let tag = match level {
                        0 => "DEBUG",
                        1 => "INFO",
                        2 => "WARN",
                        _ => "ERROR",
                    };
                    let clean = sanitize_mod_log(&msg, MAX_LOG_BYTES);
                    caller.data_mut().logs.push(format!("[{tag}] {clean}"));
                    status::OK
                },
            )
            .map_err(|e| bind_err("hg_script_log", e))?;

        // 6. hg_script_config_get(key_ptr, key_len, out_ptr, out_cap) -> i32
        linker
            .func_wrap(
                SCRIPT_HOST_MODULE,
                "hg_script_config_get",
                |mut caller: Caller<'_, ScriptHostState>,
                 key_ptr: i32,
                 key_len: i32,
                 out_ptr: i32,
                 out_cap: i32|
                 -> i32 {
                    if !caller.data().permissions.has(ScriptCapability::ReadConfig) {
                        caller.data_mut().capability_denials =
                            caller.data().capability_denials.saturating_add(1);
                        return status::PERMISSION_DENIED;
                    }
                    let Some(key) = read_guest_utf8(&caller, key_ptr, key_len, MAX_KEY_BYTES)
                    else {
                        return status::INVALID_INPUT;
                    };
                    if validate_storage_key(&caller.data().script_id, &key).is_err() {
                        return status::INVALID_INPUT;
                    }
                    let Some(val) = caller.data().config_snapshot.get(&key).cloned() else {
                        return status::NOT_FOUND;
                    };
                    write_guest_bytes(&mut caller, out_ptr, out_cap, val.as_bytes())
                },
            )
            .map_err(|e| bind_err("hg_script_config_get", e))?;

        // 7. hg_script_storage_get(key_ptr, key_len, out_ptr, out_cap) -> i32
        linker
            .func_wrap(
                SCRIPT_HOST_MODULE,
                "hg_script_storage_get",
                |mut caller: Caller<'_, ScriptHostState>,
                 key_ptr: i32,
                 key_len: i32,
                 out_ptr: i32,
                 out_cap: i32|
                 -> i32 {
                    if !caller.data().permissions.has(ScriptCapability::ReadStorage) {
                        caller.data_mut().capability_denials =
                            caller.data().capability_denials.saturating_add(1);
                        return status::PERMISSION_DENIED;
                    }
                    let Some(key) = read_guest_utf8(&caller, key_ptr, key_len, MAX_KEY_BYTES)
                    else {
                        return status::INVALID_INPUT;
                    };
                    if validate_storage_key(&caller.data().script_id, &key).is_err() {
                        return status::INVALID_INPUT;
                    }
                    let Some(val) = caller.data().storage.get(&key).cloned() else {
                        return status::NOT_FOUND;
                    };
                    write_guest_bytes(&mut caller, out_ptr, out_cap, val.as_bytes())
                },
            )
            .map_err(|e| bind_err("hg_script_storage_get", e))?;

        // 8. hg_script_storage_set(key_ptr, key_len, val_ptr, val_len) -> i32
        linker
            .func_wrap(
                SCRIPT_HOST_MODULE,
                "hg_script_storage_set",
                |mut caller: Caller<'_, ScriptHostState>,
                 key_ptr: i32,
                 key_len: i32,
                 val_ptr: i32,
                 val_len: i32|
                 -> i32 {
                    if !caller
                        .data()
                        .permissions
                        .has(ScriptCapability::WriteStorage)
                    {
                        caller.data_mut().capability_denials =
                            caller.data().capability_denials.saturating_add(1);
                        return status::PERMISSION_DENIED;
                    }
                    let Some(key) = read_guest_utf8(&caller, key_ptr, key_len, MAX_KEY_BYTES)
                    else {
                        return status::INVALID_INPUT;
                    };
                    if validate_storage_key(&caller.data().script_id, &key).is_err() {
                        return status::INVALID_INPUT;
                    }
                    // Reject secret-like keys at guest boundary too.
                    let mut check_map = BTreeMap::new();
                    check_map.insert(key.clone(), ());
                    if crate::storage::validate_secret_free_keys(
                        &caller.data().script_id,
                        &check_map,
                    )
                    .is_err()
                    {
                        return status::INVALID_INPUT;
                    }
                    let Some(val) =
                        read_guest_utf8(&caller, val_ptr, val_len, MAX_STORAGE_VALUE_BYTES)
                    else {
                        return status::INVALID_INPUT;
                    };
                    let st = caller.data_mut();
                    let prev_entry_bytes = st
                        .storage
                        .get(&key)
                        .map(|old| key.len() as u64 + old.len() as u64 + 8)
                        .unwrap_or(0);
                    let new_entry_bytes = key.len() as u64 + val.len() as u64 + 8;
                    let projected = st
                        .storage_bytes
                        .saturating_sub(prev_entry_bytes)
                        .saturating_add(new_entry_bytes);
                    if projected > st.storage_quota_bytes {
                        return status::LIMIT_EXCEEDED;
                    }
                    st.storage.insert(key, val);
                    st.storage_bytes = projected;
                    st.storage_dirty = true;
                    status::OK
                },
            )
            .map_err(|e| bind_err("hg_script_storage_set", e))?;

        // 9. hg_script_resource_exists(key_ptr, key_len) -> i32 (1 = exists, 0 = absent, <0 err)
        linker
            .func_wrap(
                SCRIPT_HOST_MODULE,
                "hg_script_resource_exists",
                |mut caller: Caller<'_, ScriptHostState>, key_ptr: i32, key_len: i32| -> i32 {
                    if !caller
                        .data()
                        .permissions
                        .has(ScriptCapability::LookupResource)
                    {
                        caller.data_mut().capability_denials =
                            caller.data().capability_denials.saturating_add(1);
                        return status::PERMISSION_DENIED;
                    }
                    let Some(key) =
                        read_guest_utf8(&caller, key_ptr, key_len, MAX_RESOURCE_KEY_BYTES)
                    else {
                        return status::INVALID_INPUT;
                    };
                    if caller.data().approved_resources.contains(&key) {
                        1
                    } else {
                        0
                    }
                },
            )
            .map_err(|e| bind_err("hg_script_resource_exists", e))?;

        // 10. hg_script_defer_task(tag_ptr, tag_len, payload_ptr, payload_len) -> i32
        linker
            .func_wrap(
                SCRIPT_HOST_MODULE,
                "hg_script_defer_task",
                |mut caller: Caller<'_, ScriptHostState>,
                 tag_ptr: i32,
                 tag_len: i32,
                 payload_ptr: i32,
                 payload_len: i32|
                 -> i32 {
                    if !caller
                        .data()
                        .permissions
                        .has(ScriptCapability::ScheduleDeferredTask)
                    {
                        caller.data_mut().capability_denials =
                            caller.data().capability_denials.saturating_add(1);
                        return status::PERMISSION_DENIED;
                    }
                    if caller.data().deferred_this_call >= MAX_DEFERRED_REQUESTS_PER_CALL {
                        return status::LIMIT_EXCEEDED;
                    }
                    let Some(tag) =
                        read_guest_utf8(&caller, tag_ptr, tag_len, MAX_DEFERRED_TAG_BYTES)
                    else {
                        return status::INVALID_INPUT;
                    };
                    let Some(payload) = read_guest_utf8(
                        &caller,
                        payload_ptr,
                        payload_len,
                        MAX_DEFERRED_PAYLOAD_BYTES,
                    ) else {
                        return status::INVALID_INPUT;
                    };
                    if tag.is_empty() || tag.chars().any(char::is_control) {
                        return status::INVALID_INPUT;
                    }
                    let st = caller.data_mut();
                    st.deferred_this_call += 1;
                    st.deferred_requests
                        .push(DeferredTaskRequest { tag, payload });
                    status::OK
                },
            )
            .map_err(|e| bind_err("hg_script_defer_task", e))?;

        Ok(linker)
    }
}

impl ScriptRuntime for WasmScriptRuntime {
    fn kind(&self) -> ScriptRuntimeKind {
        ScriptRuntimeKind::Wasm
    }

    fn prepare(&mut self, module_bytes: &[u8], ctx: &ScriptContext) -> ScriptResult<()> {
        let module = Module::new(&self.engine, module_bytes).map_err(|e| ScriptError::Runtime {
            script_id: ctx.script_id.clone(),
            message: format!("invalid WASM script module: {e}"),
        })?;
        // Reject every import outside `hg_script_v1` (blocks WASI, env, hg_mod_v1, etc.).
        for import in module.imports() {
            if import.module() != SCRIPT_HOST_MODULE {
                return Err(ScriptError::CapabilityForbidden {
                    script_id: ctx.script_id.clone(),
                    reason: format!(
                        "disallowed WASM import '{}::{}' (only '{SCRIPT_HOST_MODULE}' permitted)",
                        import.module(),
                        import.name()
                    ),
                });
            }
        }
        self.module = Some(module);
        Ok(())
    }

    fn load(&mut self, ctx: &mut ScriptContext) -> ScriptResult<()> {
        let module = self.module.as_ref().ok_or_else(|| ScriptError::Runtime {
            script_id: ctx.script_id.clone(),
            message: "WASM script module not prepared before load".to_owned(),
        })?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(ctx.max_memory_bytes)
            .table_elements(ctx.max_table_elements)
            .memories(1)
            .instances(1)
            .tables(2)
            .build();
        let storage_bytes = estimate_storage_bytes(&ctx.storage_snapshot);
        let state = ScriptHostState {
            script_id: ctx.script_id.clone(),
            permissions: ctx.permissions.clone(),
            current_tick: ctx.current_tick,
            log_budget: ctx.log_budget,
            logs: Vec::new(),
            config_snapshot: ctx.config_snapshot.clone(),
            storage: ctx.storage_snapshot.clone(),
            storage_bytes,
            storage_quota_bytes: ctx.storage_quota_bytes,
            storage_dirty: false,
            approved_resources: ctx.approved_resources.clone(),
            deferred_requests: Vec::new(),
            deferred_this_call: 0,
            capability_denials: 0,
            trap_count: 0,
            limits,
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| s);
        store
            .set_fuel(ctx.fuel_per_call.max(1))
            .map_err(|e| ScriptError::Runtime {
                script_id: ctx.script_id.clone(),
                message: format!("failed initializing script fuel: {e}"),
            })?;

        let linker = Self::build_linker(&self.engine, &ctx.script_id)?;
        let instance = linker
            .instantiate_and_start(&mut store, module)
            .map_err(|e| ScriptError::Runtime {
                script_id: ctx.script_id.clone(),
                message: format!("WASM script instantiation failed: {e}"),
            })?;

        let fn_init = instance
            .get_typed_func::<(), i32>(&mut store, "hg_script_init")
            .ok();
        let fn_on_tick = instance
            .get_typed_func::<i64, i32>(&mut store, "hg_script_on_tick")
            .ok();
        let fn_on_event = instance
            .get_typed_func::<i32, i32>(&mut store, "hg_script_on_event")
            .ok();
        let fn_on_deferred = instance
            .get_typed_func::<i32, i32>(&mut store, "hg_script_on_deferred")
            .ok();
        let fn_shutdown = instance
            .get_typed_func::<(), ()>(&mut store, "hg_script_shutdown")
            .ok();

        let spent = ctx
            .fuel_per_call
            .max(1)
            .saturating_sub(store.get_fuel().unwrap_or(0));
        self.fuel_consumed = self.fuel_consumed.saturating_add(spent);
        self.last_call_fuel = spent;
        self.store = Some(store);
        self.instance = Some(instance);
        self.fn_init = fn_init;
        self.fn_on_tick = fn_on_tick;
        self.fn_on_event = fn_on_event;
        self.fn_on_deferred = fn_on_deferred;
        self.fn_shutdown = fn_shutdown;
        self.sync_host_counters();
        self.update_memory_snapshot();
        Ok(())
    }

    fn activate(&mut self, ctx: &mut ScriptContext) -> ScriptResult<()> {
        if let Some(s) = self.store.as_mut() {
            s.data_mut().current_tick = ctx.current_tick;
        }
        let Some(init_fn) = self.fn_init else {
            return Ok(());
        };
        let code = self.run_metered(&ctx.script_id, ctx.fuel_per_call, |s| init_fn.call(s, ()))?;
        if code != 0 {
            return Err(ScriptError::Runtime {
                script_id: ctx.script_id.clone(),
                message: format!("hg_script_init returned non-zero code {code}"),
            });
        }
        Ok(())
    }

    fn on_tick(
        &mut self,
        tick: u64,
        fuel_budget: u64,
        ctx: &mut ScriptContext,
    ) -> ScriptResult<()> {
        ctx.current_tick = tick;
        if let Some(s) = self.store.as_mut() {
            s.data_mut().current_tick = tick;
        }
        let Some(tick_fn) = self.fn_on_tick else {
            return Ok(());
        };
        let _ = self.run_metered(&ctx.script_id, fuel_budget, |s| {
            tick_fn.call(s, tick as i64)
        })?;
        Ok(())
    }

    fn on_event(
        &mut self,
        event: &ScriptEvent,
        fuel_budget: u64,
        ctx: &mut ScriptContext,
    ) -> ScriptResult<()> {
        ctx.permissions
            .require(&ctx.script_id, ScriptCapability::SubscribeEvents)?;
        if let Some(s) = self.store.as_mut() {
            s.data_mut().current_tick = ctx.current_tick;
        }
        let Some(ev_fn) = self.fn_on_event else {
            return Ok(());
        };
        let _ = self.run_metered(&ctx.script_id, fuel_budget, |s| {
            ev_fn.call(s, event.abi_code())
        })?;
        Ok(())
    }

    fn on_deferred(
        &mut self,
        tag: &str,
        _payload: &str,
        fuel_budget: u64,
        ctx: &mut ScriptContext,
    ) -> ScriptResult<()> {
        if let Some(s) = self.store.as_mut() {
            s.data_mut().current_tick = ctx.current_tick;
        }
        let Some(def_fn) = self.fn_on_deferred else {
            return Ok(());
        };
        let code = tag_code(tag);
        let _ = self.run_metered(&ctx.script_id, fuel_budget, |s| def_fn.call(s, code))?;
        Ok(())
    }

    fn call_export_i32(
        &mut self,
        name: &str,
        fuel_budget: u64,
        ctx: &mut ScriptContext,
    ) -> ScriptResult<i32> {
        let (store, instance) = match (self.store.as_mut(), self.instance.as_ref()) {
            (Some(s), Some(i)) => (s, i),
            _ => {
                return Err(ScriptError::Runtime {
                    script_id: ctx.script_id.clone(),
                    message: "script runtime is not loaded".to_owned(),
                });
            }
        };
        store.data_mut().current_tick = ctx.current_tick;
        let func: TypedFunc<(), i32> =
            instance
                .get_typed_func(&mut *store, name)
                .map_err(|e| ScriptError::Runtime {
                    script_id: ctx.script_id.clone(),
                    message: format!("missing or invalid export '{name}': {e}"),
                })?;
        self.run_metered(&ctx.script_id, fuel_budget, |s| func.call(s, ()))
    }

    fn unload(&mut self, ctx: &mut ScriptContext) -> ScriptResult<()> {
        if let Some(shutdown_fn) = self.fn_shutdown.take() {
            // Isolate shutdown traps so teardown always completes cleanly.
            let _ = self.run_metered(&ctx.script_id, ctx.fuel_per_call, |s| {
                shutdown_fn.call(s, ())
            });
        }
        if let Some(s) = self.store.as_ref() {
            self.total_logs = self.total_logs.saturating_add(s.data().logs.len() as u64);
            self.capability_denials = s.data().capability_denials;
        }
        self.fn_init = None;
        self.fn_on_tick = None;
        self.fn_on_event = None;
        self.fn_on_deferred = None;
        self.instance = None;
        self.store = None;
        self.module = None;
        self.last_memory_bytes = 0;
        Ok(())
    }

    fn usage(&self) -> ScriptRuntimeUsage {
        let pending_logs = self
            .store
            .as_ref()
            .map(|s| s.data().logs.len() as u64)
            .unwrap_or(0);
        let denials = self
            .store
            .as_ref()
            .map(|s| s.data().capability_denials)
            .unwrap_or(self.capability_denials);
        ScriptRuntimeUsage {
            logical_memory_bytes: self.last_memory_bytes,
            fuel_consumed: self.fuel_consumed,
            last_call_fuel: self.last_call_fuel,
            trap_count: self.trap_count,
            capability_denials: denials,
            log_count: self.total_logs.saturating_add(pending_logs),
        }
    }

    fn drain_logs(&mut self) -> Vec<String> {
        let Some(store) = self.store.as_mut() else {
            return Vec::new();
        };
        let drained = std::mem::take(&mut store.data_mut().logs);
        self.total_logs = self.total_logs.saturating_add(drained.len() as u64);
        drained
    }

    fn drain_deferred_requests(&mut self) -> Vec<DeferredTaskRequest> {
        let Some(store) = self.store.as_mut() else {
            return Vec::new();
        };
        std::mem::take(&mut store.data_mut().deferred_requests)
    }

    fn take_dirty_storage(&mut self) -> Option<BTreeMap<String, String>> {
        let store = self.store.as_mut()?;
        if !store.data().storage_dirty {
            return None;
        }
        store.data_mut().storage_dirty = false;
        Some(store.data().storage.clone())
    }

    fn supports_hot_reload(&self) -> bool {
        self.hot_reloadable
    }
}
