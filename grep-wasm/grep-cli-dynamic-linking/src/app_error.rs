use thiserror::Error;

#[derive(Error, Debug)]
pub enum AppError {
    #[error("No filter component found. Pass --filter <path> or place it at a default path.")]
    FilterNotFound,
    #[error("No host component found. Pass --host <path> or place it at a default path.")]
    HostNotFound,
}