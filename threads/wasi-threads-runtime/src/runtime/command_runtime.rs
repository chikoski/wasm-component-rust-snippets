use std::path::Path;

use wasmtime::component::{Component, Linker};
use wasmtime::{Config, Engine, Store};
use wasmtime_wasi::{p2, p3};

use crate::cli::Cli;
use crate::runtime::preview2_host::Preview2Host;

pub struct CommandRuntime {
    engine: Engine,
    linker: Linker<Preview2Host>,
    store: Store<Preview2Host>,
}

impl CommandRuntime {
    pub async fn try_run(cli: &Cli) -> anyhow::Result<()> {
        let mut config = Config::default();
        config.wasm_component_model(true);
        config.wasm_component_model_async(true);

        let mut runtime = CommandRuntime::try_from(&config)?;
        *runtime.store.data_mut() = Preview2Host::from_cli(cli)?;
        runtime.enable_wasi()?;

        let component = runtime.load_component(&cli.filename)?;
        runtime.run_component(&component).await
    }

    fn load_component(&self, filename: impl AsRef<Path>) -> anyhow::Result<Component> {
        Ok(Component::from_file(&self.engine, filename)?)
    }

    async fn run_component(&mut self, component: &Component) -> anyhow::Result<()> {
        if let Ok(command) =
            p3::bindings::Command::instantiate_async(&mut self.store, component, &self.linker).await
        {
            let res = self
                .store
                .run_concurrent(async move |accessor| {
                    command.wasi_cli_run().call_run(accessor).await
                })
                .await??;
            if res.is_err() {
                anyhow::bail!("component exited with error");
            }
            return Ok(());
        }

        let command =
            p2::bindings::Command::instantiate_async(&mut self.store, component, &self.linker)
                .await?;
        let res = command
            .wasi_cli_run()
            .call_run(&mut self.store)
            .await?;
        if res.is_err() {
            anyhow::bail!("component exited with error");
        }
        Ok(())
    }

    fn enable_wasi(&mut self) -> anyhow::Result<()> {
        p2::add_to_linker_async(&mut self.linker)?;
        p3::add_to_linker(&mut self.linker)?;
        Ok(())
    }
}

impl TryFrom<&Config> for CommandRuntime {
    type Error = wasmtime::Error;

    fn try_from(config: &Config) -> Result<Self, Self::Error> {
        let engine = Engine::new(config)?;
        let linker = Linker::new(&engine);
        let store = Store::new(&engine, Preview2Host::default());
        let runtime = CommandRuntime {
            engine,
            linker,
            store,
        };
        Ok(runtime)
    }
}

