use std::path::{Path, PathBuf};

use wasmtime::component::{Component, Linker, ResourceTable};
use wasmtime::error::Context as _;
use wasmtime::{Config, Engine, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::Guest;
use crate::example::grep::types::LineList;

const DEFAULT_FILTER_PATHS: &[&str] = &[
    "./wasm/filter_id.wasm",
    "../../grep-wasm/filter-id/target/wasm32-wasip3/release/filter_id.wasm",
    "grep-wasm/filter-id/target/wasm32-wasip3/release/filter_id.wasm",
];

struct HostState {
    ctx: WasiCtx,
    table: ResourceTable,
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

pub struct GrepContext {
    store: Store<HostState>,
    filter: Guest,
}

impl GrepContext {
    pub async fn new(path_to_filter: &Option<String>) -> anyhow::Result<GrepContext> {
        let engine = Engine::new(&Self::create_config())?;
        let state = HostState {
            ctx: WasiCtxBuilder::new().inherit_stdio().build(),
            table: ResourceTable::new(),
        };
        let mut store = Store::new(&engine, state);
        let mut linker = Linker::new(&engine);
        wasmtime_wasi::p3::add_to_linker(&mut linker)?;
        let filter_path = Self::resolve_filter_path(path_to_filter)?;
        let component = Component::from_file(&engine, &filter_path).with_context(|| {
            format!(
                "failed to load filter component from {}",
                filter_path.display()
            )
        })?;
        let filter = Guest::instantiate_async(&mut store, &component, &linker).await?;
        Ok(GrepContext { store, filter })
    }

    fn create_config() -> Config {
        let mut config = Config::new();
        config.wasm_component_model(true);
        config.wasm_component_model_async(true);
        config
    }

    fn resolve_filter_path(path_to_filter: &Option<String>) -> anyhow::Result<PathBuf> {
        if let Some(path) = path_to_filter {
            return Ok(PathBuf::from(path));
        }
        for candidate in DEFAULT_FILTER_PATHS {
            let path = Path::new(candidate);
            if path.is_file() {
                return Ok(path.to_path_buf());
            }
        }
        anyhow::bail!(
            "no filter component specified and none found at default paths ({})",
            DEFAULT_FILTER_PATHS.join(", ")
        )
    }

    pub async fn apply_filter(&mut self, input: &LineList) -> anyhow::Result<Option<LineList>> {
        Ok(self
            .filter
            .example_grep_filter()
            .call_apply(&mut self.store, input)
            .await?)
    }
}