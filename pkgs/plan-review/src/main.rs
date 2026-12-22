mod ask;
mod board;
mod client;
mod dashboard;
mod ids;
mod notice;
mod render;
mod server;
mod store;

use std::io::Read;
use std::path::PathBuf;
use std::process;

use clap::{Parser, Subcommand};

use store::Store;

#[derive(Parser)]
#[command(name = "plan-review")]
#[command(
    about = "plan-review: show an HTML plan to the user in the browser, collect their feedback and send it back to the session",
    long_about = "plan-review: show an HTML plan to the user in the browser, collect their feedback and send it back to the session.

publish snapshots the file as the next revision of its review and asks the user to open it (event review.requested). ask adds questions to the session's one standing questions page the same way. The session is $AGENT_SESSION."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "publish an .html file (at most 2 MiB) as the next revision of its review")]
    Publish {
        #[arg(help = "the plan, an .html file")]
        file: PathBuf,
        #[arg(help = "title shown to the user")]
        title: String,
    },
    #[command(
        about = "add questions to the session's questions page: JSON on stdin, prints the page URL and every open question with its id",
        long_about = "add questions to the session's standing questions page. The page URL never changes. Prints the URL, then one line per open question (not only the new ones): <id> <question> [<option> / ... / free text].

stdin: {\"questions\": [{\"question\": \"Merge !12 now?\", \"session\": \"s-1215-131042\", \"options\": [\"merge now\", \"wait\"], \"free_text\": true}]}

question is required; session (optional) is the session the question is about; options come with the recommended one first; free_text adds a text box. A question needs an option or free_text. Asking an open question again replaces it. The user's answers reach the session like any review feedback, keyed <id> (or <id>.text for typed text); answered questions leave the page.

--remove <id>... withdraws questions (e.g. answered elsewhere) and --list only prints the URL and the open questions; neither reads stdin."
    )]
    Ask {
        #[arg(long, num_args = 1.., value_name = "ID", help = "withdraw these questions instead of asking")]
        remove: Vec<String>,
        #[arg(
            long,
            conflicts_with = "remove",
            help = "print the open questions instead of asking"
        )]
        list: bool,
    },
    #[command(
        about = "turn a review.requested event on stdin into a desktop notification that opens the review (used by the event handler)"
    )]
    #[command(hide = true)]
    Intake,
    #[command(
        about = "turn a review.submitted event on stdin into the line for the session-message handler (used by the event handler)"
    )]
    #[command(hide = true)]
    Notice,
    #[command(
        about = "list the reviews, newest first: URL, open or sent, session, revision, title"
    )]
    List,
    #[command(
        about = "serve the review pages, the dashboard and the API on 127.0.0.1:4388 (run by the plan-review container)"
    )]
    #[command(hide = true)]
    Serve,
    #[command(
        about = "publish the events the server queued on the local event bus (run by the plan-review-follow unit)"
    )]
    #[command(hide = true)]
    Follow,
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli.command) {
        eprintln!("plan-review: {e}");
        process::exit(1);
    }
}

fn read_stdin() -> Result<String, String> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| format!("reading stdin: {e}"))?;
    Ok(input)
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Publish { file, title } => client::publish(&file, &title),
        Command::Ask { list: true, .. } => client::open(),
        Command::Ask { remove, .. } if remove.is_empty() => client::ask(&read_stdin()?),
        Command::Ask { remove, .. } => client::remove(&remove),
        Command::Intake => client::intake(&read_stdin()?),
        Command::Notice => {
            if let Some(line) = notice::notice(&read_stdin()?)? {
                println!("{line}");
            }
            Ok(())
        }
        Command::List => client::list(),
        Command::Serve => server::serve(&Store::from_env()?),
        Command::Follow => client::follow(),
    }
}
