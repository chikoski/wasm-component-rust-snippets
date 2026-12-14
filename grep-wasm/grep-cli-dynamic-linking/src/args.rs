use clap::Parser;

#[derive(Parser, Debug)]
#[command(arg_required_else_help(true))]
pub struct Args {
    #[arg(short, long)]
    pub filter: Option<String>,
    #[arg(long)]
    pub host: Option<String>,
    pub files: Vec<String>,
}
