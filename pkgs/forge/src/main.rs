mod api;
mod cli;
mod cmd;
mod jj;
mod pr;
mod reply;
mod review;
mod target;
mod upload;
mod wait;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command, DraftCommand, PrCommand, RunCommand};
use crate::cmd::Result;
use crate::reply::Reply;

fn main() -> ExitCode {
    reply::report(run(Cli::parse()))
}

fn run(cli: Cli) -> Result<Reply> {
    let remote = cli.remote.as_deref();
    match cli.command {
        Command::Repo => Reply::json(&target::resolve(remote)?),
        Command::Pr {
            command:
                PrCommand::List {
                    head,
                    mine,
                    host,
                    limit,
                },
        } => {
            if mine {
                Reply::json(&pr::mine(&host, limit)?)
            } else {
                Reply::json(&pr::list(
                    &target::resolve(remote)?,
                    head.as_deref(),
                    limit,
                )?)
            }
        }
        Command::Pr {
            command: PrCommand::Requested { host },
        } => Reply::json(&pr::requested(&target::resolve_host(&host))?),
        Command::Pr {
            command: PrCommand::View { pr },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            Reply::json(&pr::view(&target, number)?)
        }
        Command::Pr {
            command:
                PrCommand::Create {
                    head,
                    base,
                    title,
                    body,
                    draft,
                },
        } => Reply::json(&pr::create(
            &target::resolve(remote)?,
            &head,
            &base,
            &title,
            body.as_deref(),
            draft,
        )?),
        Command::Pr {
            command:
                PrCommand::Edit {
                    pr,
                    title,
                    base,
                    body,
                    body_file,
                },
        } => {
            let body = match body_file {
                Some(path) => Some(
                    std::fs::read_to_string(&path)
                        .map_err(|e| format!("cannot read {}: {e}", path.display()))?,
                ),
                None => body,
            };
            let (target, number) = target::resolve_pr(remote, &pr)?;
            Reply::json(&pr::edit(
                &target,
                number,
                title.as_deref(),
                base.as_deref(),
                body.as_deref(),
            )?)
        }
        Command::Pr {
            command: PrCommand::Close { pr },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            Reply::json(&pr::close(&target, number)?)
        }
        Command::Pr {
            command: PrCommand::Reopen { pr },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            Reply::json(&pr::reopen(&target, number)?)
        }
        Command::Pr {
            command: PrCommand::Checks { pr },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            Reply::json(&pr::checks(&target, number)?)
        }
        Command::Pr {
            command:
                PrCommand::Wait {
                    pr,
                    wait_for,
                    timing,
                },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            Reply::try_from(&wait::pull_request(&target, number, wait_for, timing)?)
        }
        Command::Run {
            command:
                RunCommand::Wait {
                    run,
                    commit,
                    timing,
                },
        } => match (run, commit) {
            (Some(run), _) => {
                let (target, id) = target::resolve_run(remote, &run)?;
                Reply::try_from(&wait::run(&target, id, timing)?)
            }
            (None, sha) => {
                let sha = sha.expect("clap requires a run or --commit");
                Reply::try_from(&wait::commit(&target::resolve(remote)?, &sha, timing)?)
            }
        },
        Command::Pr {
            command: PrCommand::Comments { pr },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            Reply::json(&pr::comments(&target, number)?)
        }
        Command::Pr {
            command: PrCommand::JobLog { pr, job_id, tail },
        } => {
            let (target, _) = target::resolve_pr(remote, &pr)?;
            Ok(Reply::text(pr::job_log(&target, job_id, tail as usize)?))
        }
        Command::Pr {
            command: PrCommand::Drafts { pr },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            Reply::json(&review::drafts(&target, number)?)
        }
        Command::Pr {
            command:
                PrCommand::Draft {
                    command: DraftCommand::Edit { pr, id },
                },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            let body = std::io::read_to_string(std::io::stdin())
                .map_err(|e| format!("cannot read stdin: {e}"))?;
            Reply::json(&review::edit_draft(&target, number, &id, &body)?)
        }
        Command::Pr {
            command:
                PrCommand::Draft {
                    command: DraftCommand::Delete { pr, id },
                },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            Reply::json(&review::delete_draft(&target, number, &id)?)
        }
        Command::Pr {
            command: PrCommand::Review { pr, commit, drafts },
        } => {
            let (target, number) = target::resolve_pr(remote, &pr)?;
            let input = std::io::read_to_string(std::io::stdin())
                .map_err(|e| format!("cannot read stdin: {e}"))?;
            Reply::json(&review::submit(
                &target,
                number,
                commit.as_deref(),
                drafts.as_deref(),
                &input,
            )?)
        }
        Command::Upload { file } => Reply::json(&upload::upload(&target::resolve(remote)?, &file)?),
    }
}
