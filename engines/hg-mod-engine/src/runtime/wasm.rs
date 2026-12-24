//! Sandboxed pure-Rust WebAssembly runtime powered by `wasmi`.
//!
//! ## Security Controls
//! - Shared [`wasmi::Engine`] configured with **fuel metering** (`consume_fuel(true)`).
//! - Isolated [`wasmi::Store`] per mod with strict [`wasmi::StoreLimits`] (`ResourceLimiter`)
//!   capping linear memory bytes, table elements, memories, and instances.
//! - **Zero WASI imports**: filesystem, network, env, process, clock, and random WASI modules
//!   are explicitly **not** registered and fail instantiation immediately.
//! - Explicit versioned `hg_mod_v1` host imports gated by [`ModPermissions::require`].
//! - Every trap, out-of-fuel, or capability violation is isolated inside [`ModError`] and
//!   cannot crash the host or sibling mods.
//!
//! ## Honest Sandbox Limitations
//! - `wasmi` uses cooperative **fuel metering** rather than preemptive OS-thread/epoch killing.
//!   All host functions are strictly bounded and non-blocking so a guest cannot stall inside a
//!   host call.
//! - WebAssembly sandboxing does not by itself eliminate timing side channels inside a shared
//!   host process.

use std::sync::Arc;

use wasmi::{
    Caller, Config, Engine as WasmEngine, Instance, Linker, Module, ResourceLimiter, Store,
    StoreLimits, StoreLimitsBuilder, TypedFunc,
};

use crate::config::ModEngineConfig;
use crate::diagnostics::sanitize_mod_log;
use crate::error::{ModError, ModResult};
use crate::events::ModEvent;
use crate::identity::ModId;
use crate::manifest::ModRuntimeKind;
use crate::package::ModPackage;
use crate::permissions::{ModCapability, ModPermissions};
use crate::runtime::{ModContext, ModRuntime, RuntimeUsageSnapshot};

/// Host import module name exposed to HG WASM mods.
pub const HOST_MODULE_NAME: &str = "hg_mod_v1";
/// Maximum byte slice a guest mod may read via `hg_log`.
pub const MAX_GUEST_LOG_BYTES: usize = 512;

/// Creates a shared, fuel-metered [`wasmi::Engine`] with conservative defaults.
pub fn create_shared_wasm_engine() -> ModResult<WasmEngine> {
    let mut cfg = Config::default();
    cfg.consume_fuel(true);
    Ok(WasmEngine::new(&cfg))
}

struct HostState {
    mod_id: ModId,
    permissions: ModPermissions,
    current_tick: u64,
    log_budget: usize,
    logs: Vec<String>,
    trap_count: u64,
    limits: StoreLimits,
}

impl ResourceLimiter for HostState {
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

/// Pure-Rust `wasmi` runtime instance managing a single mod's isolated `Store`.
pub struct WasmModRuntime {
    engine: Arc<WasmEngine>,
    max_memory_bytes: usize,
    max_table_elements: usize,
    fuel_per_call: u64,
    module: Option<Module>,
    store: Option<Store<HostState>>,
    instance: Option<Instance>,
    fn_init: Option<TypedFunc<(), i32>>,
    fn_on_event: Option<TypedFunc<i32, i32>>,
    fn_shutdown: Option<TypedFunc<(), ()>>,
    fuel_consumed: u64,
    last_call_fuel: u64,
    trap_count: u64,
    total_logs: u64,
    last_memory_bytes: u64,
    hot_reloadable: bool,
}

impl WasmModRuntime {
    /// Creates a new sandboxed WASM runtime bound to a shared [`wasmi::Engine`].
    pub fn new(engine: Arc<WasmEngine>, cfg: &ModEngineConfig) -> Self {
        Self {
            engine,
            max_memory_bytes: cfg.wasm_max_memory_bytes,
            max_table_elements: cfg.wasm_max_table_elements,
            fuel_per_call: cfg.wasm_fuel_per_call,
            module: None,
            store: None,
            instance: None,
            fn_init: None,
            fn_on_event: None,
            fn_shutdown: None,
            fuel_consumed: 0,
            last_call_fuel: 0,
            trap_count: 0,
            total_logs: 0,
            last_memory_bytes: 0,
            hot_reloadable: false,
        }
    }

    /// Invokes an optional exported zero-arg test/entry function `name` returning `i32` under
    /// fuel metering (useful for sandbox validation and benchmarks).
    pub fn call_i32_export(&mut self, mod_id: &ModId, name: &str) -> ModResult<i32> {
        let (store, instance) = match (self.store.as_mut(), self.instance.as_ref()) {
            (Some(s), Some(i)) => (s, i),
            _ => {
                return Err(ModError::Runtime {
                    mod_id: mod_id.clone(),
                    message: "WASM runtime is not loaded".to_owned(),
                });
            }
        };
        let func: TypedFunc<(), i32> =
            instance
                .get_typed_func(&mut *store, name)
                .map_err(|e| ModError::Runtime {
                    mod_id: mod_id.clone(),
                    message: format!("missing or invalid export '{name}': {e}"),
                })?;
        self.run_metered(mod_id, |s| func.call(s, ()))
    }

    fn run_metered<T, F>(&mut self, mod_id: &ModId, f: F) -> ModResult<T>
    where
        F: FnOnce(&mut Store<HostState>) -> Result<T, wasmi::Error>,
    {
        let budget = self.fuel_per_call;
        let Some(store) = self.store.as_mut() else {
            return Err(ModError::Runtime {
                mod_id: mod_id.clone(),
                message: "WASM store is not initialized".to_owned(),
            });
        };
        store.set_fuel(budget).map_err(|e| ModError::Runtime {
            mod_id: mod_id.clone(),
            message: format!("failed to set fuel budget: {e}"),
        })?;
        let result = f(store);
        let remaining = store.get_fuel().unwrap_or(0);
        let spent = budget.saturating_sub(remaining);
        self.last_call_fuel = spent;
        self.fuel_consumed = self.fuel_consumed.saturating_add(spent);
        self.update_memory_snapshot();

        match result {
            Ok(v) => Ok(v),
            Err(err) => {
                self.trap_count = self.trap_count.saturating_add(1);
                if let Some(s) = self.store.as_mut() {
                    s.data_mut().trap_count = self.trap_count;
                }
                if err
                    .as_trap_code()
                    .is_some_and(|code| code == wasmi::TrapCode::OutOfFuel)
                {
                    Err(ModError::OutOfFuel {
                        mod_id: mod_id.clone(),
                    })
                } else {
                    Err(ModError::Runtime {
                        mod_id: mod_id.clone(),
                        message: format!("WASM trap/error: {err}"),
                    })
                }
            }
        }
    }

    fn update_memory_snapshot(&mut self) {
        if let (Some(store), Some(instance)) = (self.store.as_mut(), self.instance.as_ref()) {
            let mem_bytes = instance
                .get_memory(&*store, "memory")
                .map(|m| m.data_size(&*store) as u64)
                .unwrap_or(0);
            self.last_memory_bytes = mem_bytes;
        }
    }

    fn build_linker(engine: &WasmEngine) -> ModResult<Linker<HostState>> {
        let mut linker = Linker::new(engine);

        // Read current simulation tick (requires HostQuery capability).
        linker
            .func_wrap(
                HOST_MODULE_NAME,
                "hg_get_tick",
                |caller: Caller<'_, HostState>| -> Result<i64, wasmi::Error> {
                    let st = caller.data();
                    if !st.permissions.has(ModCapability::HostQuery) {
                        return Err(wasmi::Error::new(format!(
                            "permission denied for mod '{}': missing host_query capability",
                            st.mod_id
                        )));
                    }
                    Ok(st.current_tick as i64)
                },
            )
            .map_err(|e| ModError::Runtime {
                mod_id: ModId::parse("sandbox_init").unwrap_or_else(|_| unreachable!()),
                message: format!("failed binding hg_get_tick: {e}"),
            })?;

        // Check whether a capability bit is granted (read-only introspection).
        linker
            .func_wrap(
                HOST_MODULE_NAME,
                "hg_has_capability",
                |caller: Caller<'_, HostState>, cap_id: i32| -> i32 {
                    let cap = match cap_id {
                        1 => Some(ModCapability::ReadOwnData),
                        2 => Some(ModCapability::WriteOwnData),
                        3 => Some(ModCapability::ReadDeclaredAssets),
                        4 => Some(ModCapability::RegisterModAssets),
                        5 => Some(ModCapability::SubscribeEvents),
                        6 => Some(ModCapability::Log),
                        7 => Some(ModCapability::SendModNetwork),
                        8 => Some(ModCapability::HostQuery),
                        _ => None,
                    };
                    match cap {
                        Some(c) if caller.data().permissions.has(c) => 1,
                        _ => 0,
                    }
                },
            )
            .map_err(|e| ModError::Runtime {
                mod_id: ModId::parse("sandbox_init").unwrap_or_else(|_| unreachable!()),
                message: format!("failed binding hg_has_capability: {e}"),
            })?;

        // Bounded, sanitized, rate-limited logging (requires Log capability).
        linker
            .func_wrap(
                HOST_MODULE_NAME,
                "hg_log",
                |mut caller: Caller<'_, HostState>,
                 ptr: i32,
                 len: i32|
                 -> Result<i32, wasmi::Error> {
                    if !caller.data().permissions.has(ModCapability::Log) {
                        return Err(wasmi::Error::new(format!(
                            "permission denied for mod '{}': missing log capability",
                            caller.data().mod_id
                        )));
                    }
                    if ptr < 0 || len < 0 || len as usize > MAX_GUEST_LOG_BYTES {
                        return Err(wasmi::Error::new("invalid log buffer pointer/length"));
                    }
                    if caller.data().logs.len() >= caller.data().log_budget {
                        return Ok(0);
                    }
                    let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory())
                    else {
                        return Err(wasmi::Error::new("guest missing exported linear memory"));
                    };
                    let mut buf = vec![0u8; len as usize];
                    memory
                        .read(&caller, ptr as usize, &mut buf)
                        .map_err(|_| wasmi::Error::new("guest log read out of bounds"))?;
                    let text = std::str::from_utf8(&buf)
                        .map_err(|_| wasmi::Error::new("guest log message must be valid UTF-8"))?;
                    let safe = sanitize_mod_log(text, MAX_GUEST_LOG_BYTES);
                    caller.data_mut().logs.push(safe);
                    Ok(1)
                },
            )
            .map_err(|e| ModError::Runtime {
                mod_id: ModId::parse("sandbox_init").unwrap_or_else(|_| unreachable!()),
                message: format!("failed binding hg_log: {e}"),
            })?;

        Ok(linker)
    }
}

impl ModRuntime for WasmModRuntime {
    fn kind(&self) -> ModRuntimeKind {
        ModRuntimeKind::Wasm
    }

    fn prepare(&mut self, package: &ModPackage, ctx: &ModContext) -> ModResult<()> {
        self.hot_reloadable = package.manifest.hot_reloadable;
        let bytes = package.wasm_bytes().ok_or_else(|| ModError::Runtime {
            mod_id: ctx.mod_id.clone(),
            message: "WASM package missing module bytes".to_owned(),
        })?;
        let module = Module::new(&self.engine, bytes).map_err(|e| ModError::Runtime {
            mod_id: ctx.mod_id.clone(),
            message: format!("invalid WASM module: {e}"),
        })?;
        // Reject any import outside the explicitly approved `hg_mod_v1` module (blocks WASI, env, etc.).
        for import in module.imports() {
            if import.module() != HOST_MODULE_NAME {
                return Err(ModError::CapabilityForbidden {
                    mod_id: ctx.mod_id.clone(),
                    reason: format!(
                        "disallowed WASM import '{}::{}' (only '{HOST_MODULE_NAME}' permitted)",
                        import.module(),
                        import.name()
                    ),
                });
            }
        }
        self.module = Some(module);
        Ok(())
    }

    fn load(&mut self, _package: &ModPackage, ctx: &mut ModContext) -> ModResult<()> {
        let module = self.module.as_ref().ok_or_else(|| ModError::Runtime {
            mod_id: ctx.mod_id.clone(),
            message: "WASM module not prepared before load".to_owned(),
        })?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(self.max_memory_bytes)
            .table_elements(self.max_table_elements)
            .memories(1)
            .instances(1)
            .tables(2)
            .build();
        let state = HostState {
            mod_id: ctx.mod_id.clone(),
            permissions: ctx.permissions.clone(),
            current_tick: ctx.current_tick,
            log_budget: ctx.log_budget,
            logs: Vec::new(),
            trap_count: 0,
            limits,
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| s);
        store
            .set_fuel(self.fuel_per_call)
            .map_err(|e| ModError::Runtime {
                mod_id: ctx.mod_id.clone(),
                message: format!("failed initializing WASM fuel: {e}"),
            })?;

        let linker = Self::build_linker(&self.engine)?;
        let instance = linker
            .instantiate_and_start(&mut store, module)
            .map_err(|e| ModError::Runtime {
                mod_id: ctx.mod_id.clone(),
                message: format!("WASM instantiation failed: {e}"),
            })?;

        let fn_init = instance
            .get_typed_func::<(), i32>(&mut store, "hg_init")
            .ok();
        let fn_on_event = instance
            .get_typed_func::<i32, i32>(&mut store, "hg_on_event")
            .ok();
        let fn_shutdown = instance
            .get_typed_func::<(), ()>(&mut store, "hg_shutdown")
            .ok();

        let spent = self
            .fuel_per_call
            .saturating_sub(store.get_fuel().unwrap_or(0));
        self.fuel_consumed = self.fuel_consumed.saturating_add(spent);
        self.last_call_fuel = spent;
        self.store = Some(store);
        self.instance = Some(instance);
        self.fn_init = fn_init;
        self.fn_on_event = fn_on_event;
        self.fn_shutdown = fn_shutdown;
        self.update_memory_snapshot();
        Ok(())
    }

    fn activate(&mut self, ctx: &mut ModContext) -> ModResult<()> {
        if let Some(s) = self.store.as_mut() {
            s.data_mut().current_tick = ctx.current_tick;
        }
        let Some(init_fn) = self.fn_init else {
            return Ok(());
        };
        let code = self.run_metered(&ctx.mod_id, |s| init_fn.call(s, ()))?;
        if code != 0 {
            return Err(ModError::Runtime {
                mod_id: ctx.mod_id.clone(),
                message: format!("hg_init returned non-zero error code {code}"),
            });
        }
        Ok(())
    }

    fn on_event(&mut self, event: &ModEvent, ctx: &mut ModContext) -> ModResult<()> {
        ctx.permissions
            .require(&ctx.mod_id, ModCapability::SubscribeEvents)?;
        if let Some(s) = self.store.as_mut() {
            s.data_mut().current_tick = ctx.current_tick;
        }
        let Some(ev_fn) = self.fn_on_event else {
            return Ok(());
        };
        let event_code = match event {
            ModEvent::ModInitialized { .. } => 1,
            ModEvent::GameInitialized => 2,
            ModEvent::Tick { .. } => 3,
            ModEvent::WorldLifecycle { .. } => 4,
            ModEvent::EntityLifecycle { .. } => 5,
            ModEvent::ResourceLifecycle { .. } => 6,
            ModEvent::Custom { .. } => 7,
            ModEvent::ModShutdown { .. } => 8,
        };
        let _ = self.run_metered(&ctx.mod_id, |s| ev_fn.call(s, event_code))?;
        Ok(())
    }

    fn unload(&mut self, ctx: &mut ModContext) -> ModResult<()> {
        if let Some(shutdown_fn) = self.fn_shutdown.take() {
            // Isolate shutdown traps so teardown always completes.
            let _ = self.run_metered(&ctx.mod_id, |s| shutdown_fn.call(s, ()));
        }
        if let Some(s) = self.store.as_ref() {
            self.total_logs = self.total_logs.saturating_add(s.data().logs.len() as u64);
        }
        self.fn_init = None;
        self.fn_on_event = None;
        self.instance = None;
        self.store = None;
        self.module = None;
        self.last_memory_bytes = 0;
        Ok(())
    }

    fn usage(&self) -> RuntimeUsageSnapshot {
        let pending_logs = self
            .store
            .as_ref()
            .map(|s| s.data().logs.len() as u64)
            .unwrap_or(0);
        RuntimeUsageSnapshot {
            memory_bytes: self.last_memory_bytes,
            fuel_consumed: self.fuel_consumed,
            last_call_fuel: self.last_call_fuel,
            trap_count: self.trap_count,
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

    fn supports_hot_reload(&self) -> bool {
        self.hot_reloadable
    }
}
