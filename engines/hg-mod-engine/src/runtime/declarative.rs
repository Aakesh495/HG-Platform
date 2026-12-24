//! Restricted data-driven runtime for declarative mods (zero executable code).

use std::collections::BTreeMap;

use crate::error::ModResult;
use crate::events::ModEvent;
use crate::manifest::ModRuntimeKind;
use crate::package::ModPackage;
use crate::permissions::ModCapability;
use crate::runtime::{ModContext, ModRuntime, RuntimeUsageSnapshot};

/// Pure data-driven mod runtime handling metadata, declarative content entries,
/// and approved event notifications without running any arbitrary code.
#[derive(Debug, Default)]
pub struct DeclarativeRuntime {
    content: BTreeMap<String, serde_json::Value>,
    estimated_bytes: u64,
    active: bool,
    events_seen: u64,
    logs: Vec<String>,
}

impl DeclarativeRuntime {
    /// Creates a new empty declarative runtime instance.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns read-only access to the validated declarative content map.
    pub fn content(&self) -> &BTreeMap<String, serde_json::Value> {
        &self.content
    }

    /// Total events delivered while active.
    pub const fn events_seen(&self) -> u64 {
        self.events_seen
    }
}

impl ModRuntime for DeclarativeRuntime {
    fn kind(&self) -> ModRuntimeKind {
        ModRuntimeKind::Declarative
    }

    fn prepare(&mut self, package: &ModPackage, _ctx: &ModContext) -> ModResult<()> {
        let content = package.manifest.entry_points.declarative_content.clone();
        let bytes = serde_json::to_vec(&content)
            .map(|v| v.len() as u64)
            .unwrap_or(0);
        self.content = content;
        self.estimated_bytes = bytes;
        Ok(())
    }

    fn load(&mut self, _package: &ModPackage, _ctx: &mut ModContext) -> ModResult<()> {
        Ok(())
    }

    fn activate(&mut self, ctx: &mut ModContext) -> ModResult<()> {
        self.active = true;
        if ctx.permissions.has(ModCapability::Log) && self.logs.len() < ctx.log_budget {
            self.logs
                .push(format!("declarative mod '{}' activated", ctx.mod_id));
        }
        Ok(())
    }

    fn on_event(&mut self, _event: &ModEvent, ctx: &mut ModContext) -> ModResult<()> {
        if !self.active {
            return Ok(());
        }
        ctx.permissions
            .require(&ctx.mod_id, ModCapability::SubscribeEvents)?;
        self.events_seen = self.events_seen.saturating_add(1);
        Ok(())
    }

    fn unload(&mut self, _ctx: &mut ModContext) -> ModResult<()> {
        self.active = false;
        self.content.clear();
        self.estimated_bytes = 0;
        self.logs.clear();
        Ok(())
    }

    fn usage(&self) -> RuntimeUsageSnapshot {
        RuntimeUsageSnapshot {
            memory_bytes: self.estimated_bytes,
            fuel_consumed: 0,
            last_call_fuel: 0,
            trap_count: 0,
            log_count: self.logs.len() as u64,
        }
    }

    fn drain_logs(&mut self) -> Vec<String> {
        std::mem::take(&mut self.logs)
    }

    fn supports_hot_reload(&self) -> bool {
        true
    }
}
