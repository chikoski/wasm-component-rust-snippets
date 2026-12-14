use wasmtime::component::ResourceTable;
use wasmtime_wasi::{DirPerms, FilePerms, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::cli::Cli;

pub struct Preview2Host {
    wasi_ctx: WasiCtx,
    resource_table: ResourceTable,
}

impl Preview2Host {
    pub fn from_cli(cli: &Cli) -> anyhow::Result<Self> {
        let mut args = vec![cli.filename.clone()];
        args.extend(cli.args.iter().cloned());
        let mut builder = WasiCtxBuilder::new();
        builder
            .inherit_stdio()
            .inherit_env()
            .args(&args)
            .preopened_dir(".", ".", DirPerms::READ, FilePerms::READ)?;
        Ok(Self {
            wasi_ctx: builder.build(),
            resource_table: ResourceTable::default(),
        })
    }
}

impl Default for Preview2Host {
    fn default() -> Self {
        let wasi_ctx = WasiCtxBuilder::new().inherit_stdio().inherit_env().build();
        let resource_table = ResourceTable::default();
        Self {
            wasi_ctx,
            resource_table,
        }
    }
}

impl WasiView for Preview2Host {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi_ctx,
            table: &mut self.resource_table,
        }
    }
}