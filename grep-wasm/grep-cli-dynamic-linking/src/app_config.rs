use std::path::{Path, PathBuf};

use crate::app_error::AppError;
use crate::args::Args;
use wasmtime::Config;

const DEFAULT_FILTER_PATHS: &[&str] = &[
    "./wasm/filter_id.wasm",
    "../filter-id/target/wasm32-wasip3/release/filter_id.wasm",
    "grep-wasm/filter-id/target/wasm32-wasip3/release/filter_id.wasm",
];

const DEFAULT_HOST_PATHS: &[&str] = &[
    "./wasm/grep-cli.wasm",
    "../grep-cli/target/wasm32-wasip3/release/grep-cli.wasm",
    "grep-wasm/grep-cli/target/wasm32-wasip3/release/grep-cli.wasm",
];

pub struct AppConfig {
    pub wasmtime_config: Config,
    pub filter_path: PathBuf,
    pub host_path: PathBuf,
    pub files: Vec<String>,
}

impl TryFrom<Args> for AppConfig {
    type Error = anyhow::Error;

    fn try_from(args: Args) -> anyhow::Result<AppConfig> {
        Ok(AppConfig {
            wasmtime_config: AppConfig::create_config(),
            filter_path: Self::resolve_path(
                args.filter.as_deref(),
                DEFAULT_FILTER_PATHS,
                AppError::FilterNotFound,
            )?,
            host_path: Self::resolve_path(
                args.host.as_deref(),
                DEFAULT_HOST_PATHS,
                AppError::HostNotFound,
            )?,
            files: args.files,
        })
    }
}

impl AppConfig {
    fn create_config() -> Config {
        let mut config = Config::default();
        config.wasm_component_model(true);
        config.wasm_component_model_async(true);
        config
    }

    fn resolve_path(
        explicit: Option<&str>,
        defaults: &[&str],
        not_found: AppError,
    ) -> anyhow::Result<PathBuf> {
        if let Some(path) = explicit {
            return Ok(PathBuf::from(path));
        }
        for candidate in defaults {
            let path = Path::new(candidate);
            if path.is_file() {
                return Ok(path.to_path_buf());
            }
        }
        Err(not_found.into())
    }
}
