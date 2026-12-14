{
  writeShellApplication,
  coreutils,
  jq,
  event-bus,
  jw,
}:
writeShellApplication {
  name = "event-handler-mr-review";
  runtimeInputs = [
    coreutils
    jq
    event-bus
  ];
  text = ''
    event=$(cat)
    export PATH="$PATH:${jw}/bin"

    jq -e '((.url | strings) // "") | startswith("https://")' <<<"$event" >/dev/null || exit 0

    url=$(jq -r '.url' <<<"$event")
    host=$(jq -r '(.host | strings) // ""' <<<"$event")
    project=$(jq -r '(.project | strings) // ""' <<<"$event")
    ref_field=$(jq -r '(.ref | strings) // ""' <<<"$event")

    fail() {
      jq -nc --arg project "''${project:-review}" --arg title "review $url" --arg reason "$1" '
        {type: "task.failed", project: $project, title: $title, reason: $reason}
      ' | event-pub task.failed >/dev/null
      exit 0
    }

    if ! dir=$(jw review "$url" </dev/null 2>/dev/null); then
      jw clone "https://$host/$project.git" </dev/null >/dev/null 2>&1 || fail "cannot clone $project"
      dir=$(jw review "$url" </dev/null 2>/dev/null) || fail "jw review failed"
    fi

    repo=$(basename "$(dirname "$dir")")
    repo=''${repo%.agents}

    ref=$url
    if [[ -n "$project" && -n "$ref_field" ]]; then
      ref="$project$ref_field"
    fi

    prompt=$(cat <<EOF
    review: $ref

    Review $url, on which the user is a requested reviewer. Its head is checked out in $dir (\`jw review\`): read the code there. First load the review-comments skill, read the repo's AGENTS.md and the playbooks your knowledge files point to for this repo or its organisation. Read the merge/pull request, its diff against its target, the discussion so far and the pipeline. Look for correctness, safety and error-path problems, plus readability: unclear names, magic numbers, duplication, long functions. Don't repeat points other reviewers already made. Prepare the review as draft comments with \`forge pr review\` for the user to publish; never publish, approve, merge or post a comment directly. Report the drafts in a compact list (file:line, one line each, most important first) and a one-line verdict (approve / request changes).
    EOF
    )

    jq -nc --arg repo "$repo" --arg prompt "$prompt" '{repo: $repo, prompt: $prompt}' | event-pub task.new >/dev/null
  '';
}
