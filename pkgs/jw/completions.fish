function __jw_repos
    set -l state @stateDir@
    set -q state[1]; or set state (set -q XDG_STATE_HOME; and echo $XDG_STATE_HOME; or echo ~/.local/state)/jw
    test -f $state/repos.json; or return
    string match -rg '^\s*"([^"]+)":' <$state/repos.json
end

function __jw_sessions
    set -l d @sessionsRoot@/*/.jj
    set -q d[1]; or return
    path dirname $d | path basename | string match -r '^(?:s-\d{4}-\d{6}(?:-\d+)?|r-[A-Za-z0-9][A-Za-z0-9._-]*-\d+)$'
end

function __jw_shpool_sessions
    shpool --no-daemonize list 2>/dev/null | string match -rg '^(\S+)' | tail -n +2
end

complete -c jw -f
complete -c jw -n __fish_use_subcommand -a 'cd c prune reap poll info agent a resume r review attach msg session done'
complete -c jw -n '__fish_seen_subcommand_from prune' -l yes -d "don't ask; answer yes to every question"
complete -c jw -n '__fish_seen_subcommand_from reap' -l dry-run -d "snapshot and fetch, print what would be removed; stop, remove and write nothing"
complete -c jw -n '__fish_seen_subcommand_from agent a' -s r -l revision -r -d 'revision to start from (default: trunk())'
complete -c jw -n '__fish_seen_subcommand_from agent a' -s d -l detach -d 'start the session in the background'
complete -c jw -n '__fish_seen_subcommand_from agent a' -l reports-to -r -d 'the session this one reports to'
complete -c jw -n '__fish_seen_subcommand_from agent a' -l agent -x -a 'coder tester verifier' -d 'run a headless worker as the Claude agent NAME'
complete -c jw -n '__fish_seen_subcommand_from agent a' -l interactive -d 'run interactively in shpool even with --reports-to'
complete -c jw -n '__fish_seen_subcommand_from agent a' -l ask-permissions -d 'run the --agent worker without bypass mode (deny and report)'
complete -c jw -n '__fish_seen_subcommand_from agent a' -a '(__jw_repos)'
complete -c jw -n '__fish_seen_subcommand_from resume r' -s d -l detach -d 'start the session in the background'
complete -c jw -n '__fish_seen_subcommand_from resume r' -l session -r -d 'resume the last session of the agent session NAME'
complete -c jw -n '__fish_seen_subcommand_from resume r' -a '(__jw_repos)'
complete -c jw -n '__fish_seen_subcommand_from cd c' -a '(__jw_sessions)'
complete -c jw -n '__fish_seen_subcommand_from attach' -a '(__jw_shpool_sessions)'
complete -c jw -n '__fish_seen_subcommand_from session; and not __fish_seen_subcommand_from get set status list results ack take' -a 'get set status list results ack take'
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from take' -l discard -d "drop the worker's work instead of integrating it"
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from status; and not __fish_seen_subcommand_from busy idle waiting' -a 'busy idle waiting'
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from status' -l waiting-for -r -d 'what the session waits for (with waiting)'
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from status' -l cache-expires-at -r -d 'when the prompt cache goes cold (epoch seconds)'
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from list' -l reports-to -r -d 'only the sessions that report to the session NAME'
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from get set results' -s s -l session -r -d 'session name (default: $AGENT_SESSION)'
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from set' -l kind -r -d 'what started the session'
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from set' -l title -r
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from set' -l description -r
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from set' -l workspace -r -F
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from set' -l url -r -d 'https link to the work item'
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from set' -l mr -r -d 'https url of a merge request to add'
complete -c jw -n '__fish_seen_subcommand_from session; and __fish_seen_subcommand_from set' -l claude-session -x -d 'the Claude session id to resume'
