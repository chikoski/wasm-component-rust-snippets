use std::sync::Arc;

use tokio::sync::Mutex;
use wasmtime::component::ResourceTable;
use wasmtime_wasi::{FsPerms, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::FilterRuntime;
use crate::app_config::AppConfig;

pub struct BasicWasiView {
    table: ResourceTable,
    context: WasiCtx,
}

impl BasicWasiView {
    pub fn new() -> Self {
        Self {
            table: ResourceTable::new(),
            context: WasiCtxBuilder::new().inherit_stdio().build(),
        }
    }
}

impl WasiView for BasicWasiView {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.context,
            table: &mut self.table,
        }
    }
}

pub struct WasiViewImpl {
    table: ResourceTable,
    context: WasiCtx,
    pub filter: Arc<Mutex<FilterRuntime>>,
}

impl WasiView for WasiViewImpl {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.context,
            table: &mut self.table,
        }
    }
}

impl WasiViewImpl {
    pub fn new(config: &AppConfig, filter: Arc<Mutex<FilterRuntime>>) -> anyhow::Result<Self> {
        let mut cli_args = vec!["grep-cli".to_string()];
        cli_args.extend(config.files.iter().cloned());

        let mut builder = WasiCtxBuilder::new();
        builder
            .inherit_stdio()
            .args(&cli_args)
            .preopened_dir(".", ".", FsPerms::ReadOnly)?;
        let context = builder.build();
        let table = ResourceTable::new();
        Ok(WasiViewImpl {
            table,
            context,
            filter,
        })
    }
}
