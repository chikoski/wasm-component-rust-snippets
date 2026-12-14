use std::path::Path;
use std::sync::Arc;

use wasmtime::{Config, Engine, Instance, Linker, Module, Store};
use wasmtime_wasi::p1;
use wasmtime_wasi_threads::WasiThreadsCtx;

use crate::cli::Cli;
use crate::runtime::preview1_host::Preview1Host;

pub struct ModuleRuntime {
    engine: Engine,
    linker: Linker<Preview1Host>,
    store: Store<Preview1Host>,
}

impl TryFrom<&Config> for ModuleRuntime {
    type Error = anyhow::Error;

    fn try_from(config: &Config) -> Result<Self, Self::Error> {
        let engine = Engine::new(config)?;
        let linker = Linker::new(&engine);
        let store = Store::new(&engine, Preview1Host::default());
        Ok(ModuleRuntime {
            engine,
            linker,
            store,
        })
    }
}

impl ModuleRuntime {
    pub async fn try_run(cli: &Cli) -> anyhow::Result<()> {
        let mut config = Config::default();
        config.wasm_threads(true);
        config.shared_memory(true);

        let mut runtime = ModuleRuntime::try_from(&config)?;
        let module = runtime.load_module(&cli.filename)?;
        runtime.enable_wasi(&module)?;
        let linker = Arc::new(runtime.linker);
        let threads_ctx = WasiThreadsCtx::new(module.clone(), linker.clone(), true)?;
        runtime.store.data_mut().wasi_threads = Some(Arc::new(threads_ctx));

        let instance = Self::instantiate(&linker, &mut runtime.store, &module).await?;
        Self::call_start(&mut runtime.store, &instance).await
    }

    fn load_module(&self, filename: impl AsRef<Path>) -> anyhow::Result<Module> {
        Ok(Module::from_file(&self.engine, filename)?)
    }

    async fn instantiate(
        linker: &Linker<Preview1Host>,
        store: &mut Store<Preview1Host>,
        module: &Module,
    ) -> anyhow::Result<Instance> {
        Ok(linker.instantiate_async(store, module).await?)
    }

    fn enable_wasi(&mut self, module: &Module) -> anyhow::Result<()> {
        p1::add_to_linker_async(&mut self.linker, |t| &mut t.wasi_ctx)?;
        wasmtime_wasi_threads::add_to_linker(
            &mut self.linker,
            &self.store,
            module,
            |t| {
                t.wasi_threads
                    .as_ref()
                    .expect("WasiThreadsCtx should be initialized")
            },
        )?;
        Ok(())
    }

    async fn call_start(store: &mut Store<Preview1Host>, instance: &Instance) -> anyhow::Result<()> {
        let start = instance.get_typed_func::<(), ()>(&mut *store, "_start")?;
        Ok(start.call_async(store, ()).await?)
    }
}
