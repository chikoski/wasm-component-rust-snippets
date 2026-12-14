use std::sync::Arc;

use wasmtime_wasi::WasiCtxBuilder;
use wasmtime_wasi::p1::WasiP1Ctx;
use wasmtime_wasi_threads::WasiThreadsCtx;

pub struct Preview1Host {
    pub wasi_ctx: WasiP1Ctx,
    pub wasi_threads: Option<Arc<WasiThreadsCtx<Preview1Host>>>,
}

impl Clone for Preview1Host {
    fn clone(&self) -> Self {
        let wasi_ctx = WasiCtxBuilder::new()
            .inherit_stdio()
            .inherit_env()
            .build_p1();
        Self {
            wasi_ctx,
            wasi_threads: self.wasi_threads.clone(),
        }
    }
}

impl Default for Preview1Host {
    fn default() -> Self {
        let wasi_ctx = WasiCtxBuilder::new()
            .inherit_stdio()
            .inherit_env()
            .build_p1();
        Self {
            wasi_ctx,
            wasi_threads: None,
        }
    }
}