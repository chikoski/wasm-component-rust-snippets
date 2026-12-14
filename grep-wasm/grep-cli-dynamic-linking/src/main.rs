use std::sync::Arc;

use clap::Parser;
use tokio::sync::Mutex;
use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::error::Context as _;
use wasmtime::{Engine, Store};
use wasmtime_wasi::p3::bindings::Command;

use app_config::AppConfig;
use args::Args;

use crate::wasi_view_impl::{BasicWasiView, WasiViewImpl};

mod app_config;
mod app_error;
mod args;
mod wasi_view_impl;

mod guest_bindings {
    wasmtime::component::bindgen!({
        path: "../wit",
        world: "guest",
        exports: {
            default: async,
        },
    });
}

mod host_bindings {
    wasmtime::component::bindgen!({
        path: "../wit",
        world: "host",
        with: {
            "example:grep/types": crate::guest_bindings::example::grep::types,
        },
        imports: {
            default: async | trappable,
        },
    });
}

pub struct FilterRuntime {
    store: Store<BasicWasiView>,
    guest: guest_bindings::Guest,
}

impl FilterRuntime {
    async fn new(engine: &Engine, component: &Component) -> anyhow::Result<Self> {
        let mut store = Store::new(engine, BasicWasiView::new());
        let mut linker = Linker::new(engine);
        wasmtime_wasi::p3::add_to_linker(&mut linker)?;
        let guest = guest_bindings::Guest::instantiate_async(&mut store, component, &linker).await?;
        Ok(Self { store, guest })
    }

    async fn apply(
        &mut self,
        input: &guest_bindings::example::grep::types::LineList,
    ) -> wasmtime::Result<Option<guest_bindings::example::grep::types::LineList>> {
        self.guest
            .example_grep_filter()
            .call_apply(&mut self.store, input)
            .await
    }
}

impl host_bindings::example::grep::types::Host for WasiViewImpl {}

impl host_bindings::example::grep::filter::Host for WasiViewImpl {
    async fn apply(
        &mut self,
        input: host_bindings::example::grep::filter::LineList,
    ) -> wasmtime::Result<Option<host_bindings::example::grep::filter::LineList>> {
        let mut filter = self.filter.lock().await;
        filter.apply(&input).await
    }
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    if let Err(e) = run(args).await {
        eprintln!("{}", e);
        std::process::exit(1);
    }
}

async fn run(args: Args) -> anyhow::Result<()> {
    let config = AppConfig::try_from(args)?;
    start(config).await
}

async fn start(config: AppConfig) -> anyhow::Result<()> {
    let engine = Engine::new(&config.wasmtime_config)?;

    let filter_component = Component::from_file(&engine, &config.filter_path).with_context(|| {
        format!(
            "failed to load filter component from {}",
            config.filter_path.display()
        )
    })?;
    let host_component = Component::from_file(&engine, &config.host_path).with_context(|| {
        format!(
            "failed to load host component from {}",
            config.host_path.display()
        )
    })?;

    let filter_runtime = FilterRuntime::new(&engine, &filter_component).await?;
    let filter_shared = Arc::new(Mutex::new(filter_runtime));

    let wasi_view = WasiViewImpl::new(&config, filter_shared)?;
    let mut store = Store::new(&engine, wasi_view);
    let mut linker = Linker::new(&engine);

    wasmtime_wasi::p3::add_to_linker(&mut linker)?;
    host_bindings::Host_::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;

    let command = Command::instantiate_async(&mut store, &host_component, &linker).await?;
    let result = store
        .run_concurrent(async move |accessor| command.wasi_cli_run().call_run(accessor).await)
        .await??;

    if result.is_err() {
        anyhow::bail!("grep-cli exited with error");
    }
    Ok(())
}
