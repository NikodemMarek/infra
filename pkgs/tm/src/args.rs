use clap::{Args, Subcommand, ValueEnum};

#[derive(Debug, Subcommand)]
pub enum Request {
    #[command(about = "Add a task to the task file (text without the checkbox)")]
    Add(AddArgs),
    #[command(about = "Mark tasks as doing ([/])")]
    Start(RefsArgs),
    #[command(about = "Put doing tasks back to open ([ ])")]
    Stop(RefsArgs),
    #[command(about = "Mark tasks done")]
    Done(RefsArgs),
    #[command(about = "List tasks")]
    List(ListArgs),
    #[command(about = "Check the task file for format problems")]
    Lint(LintArgs),
}

#[derive(Debug, Args)]
pub struct AddArgs {
    #[arg(help = "One line: the description with #tags and @tokens")]
    #[arg(allow_hyphen_values = true)]
    pub text: String,
}

#[derive(Debug, Args)]
pub struct RefsArgs {
    #[arg(help = "Line number or a substring of an open (not done) task's description")]
    #[arg(required = true, value_name = "REF")]
    pub refs: Vec<String>,
}

#[derive(Debug, Args)]
pub struct ListArgs {
    #[arg(help = "Case-insensitive substring of the description")]
    pub query: Option<String>,
    #[arg(help = "Only tasks with this status (open = todo and doing)")]
    #[arg(short, long, value_enum)]
    pub status: Option<StatusFilter>,
    #[arg(help = "Tags (also match sub-tags); with several, all must match")]
    #[arg(long = "tag", value_name = "TAG")]
    pub tags: Vec<String>,
    #[arg(help = "Only tasks with a valid @due on or before YYYY-MM-DD")]
    #[arg(long, value_name = "DATE")]
    pub due_before: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum StatusFilter {
    Open,
    Todo,
    Doing,
    Done,
}

#[derive(Debug, Args)]
pub struct LintArgs {}
