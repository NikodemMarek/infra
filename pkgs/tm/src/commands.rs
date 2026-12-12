use crate::args::{LintArgs, Request};
use crate::store::{Result, Store};

macro_rules! out {
    ($out:expr, $($arg:tt)*) => {
        let _ = writeln!($out, $($arg)*);
    };
}

mod add;
mod lint;
mod list;
mod state;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub stdout: String,
    pub stderr: Vec<String>,
    pub failed: bool,
}

pub fn execute(request: Request, json: bool) -> Output {
    let mut stdout = String::new();
    let mut store = match Store::open() {
        Ok(store) => store,
        Err(e) => {
            return Output {
                stdout,
                stderr: vec![e],
                failed: true,
            }
        }
    };
    let result = run(&mut store, request, json, &mut stdout);
    let mut stderr = store.warnings;
    match result {
        Ok(failed) => Output {
            stdout,
            stderr,
            failed,
        },
        Err(e) => {
            stderr.push(e);
            Output {
                stdout: String::new(),
                stderr,
                failed: true,
            }
        }
    }
}

fn run(store: &mut Store, request: Request, json: bool, out: &mut String) -> Result<bool> {
    match request {
        Request::Add(args) => add::add(store, &args.text, out)?,
        Request::Start(args) => state::start(store, &args.refs, out)?,
        Request::Stop(args) => state::stop(store, &args.refs, out)?,
        Request::Done(args) => state::done(store, &args.refs, out)?,
        Request::List(args) => list::list(store, args, json, out)?,
        Request::Lint(LintArgs {}) => return lint::lint(store, out),
    }
    Ok(false)
}
