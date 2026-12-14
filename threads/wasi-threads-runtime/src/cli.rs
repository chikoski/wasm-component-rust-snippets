#[derive(clap::Parser, std::fmt::Debug)]
pub struct Cli {
    pub filename: String,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub args: Vec<String>,
}