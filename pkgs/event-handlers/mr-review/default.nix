{
  writeShellApplication,
  coreutils,
  jq,
  event-bus,
  forge,
}:
writeShellApplication {
  name = "event-handler-mr-review";
  runtimeInputs = [
    coreutils
    jq
    event-bus
    forge
  ];
  text = ''
    event=$(cat)

    jq -e '((.url | strings) // "") | startswith("https://")' <<<"$event" >/dev/null || exit 0

    url=$(jq -r '.url' <<<"$event")
    project=$(jq -r '(.project | strings) // ""' <<<"$event")
    ref_field=$(jq -r '(.ref | strings) // ""' <<<"$event")

    fail() {
      jq -nc --arg project "''${project:-review}" --arg title "review $url" --arg reason "$1" '
        {type: "task.failed", project: $project, title: $title, reason: $reason}
      ' | event-pub task.failed >/dev/null
      exit 0
    }

    view=$(forge pr view "$url" </dev/null 2>/dev/null) || fail "cannot read $url"
    host=$(jq -r '.host' <<<"$view")
    project=$(jq -r '.project' <<<"$view")
    sha=$(jq -r '.head_sha // ""' <<<"$view")
    [[ -n "$sha" ]] || fail "no head commit for $url"

    ref=$url
    if [[ -n "$ref_field" ]]; then
      ref="$project$ref_field"
    fi

    prompt=$(cat <<EOF
    review: $ref

    Review $url, on which the user is a requested reviewer. Its head ($sha) is checked out in your working copy: read the code there. First load the review-comments skill, read the repo's AGENTS.md and the playbooks your knowledge files point to for this repo or its organisation. Read the merge/pull request, its diff against its target, the discussion so far and the pipeline. Look for correctness, safety and error-path problems, plus readability: unclear names, magic numbers, duplication, long functions. Don't repeat points other reviewers already made. Prepare the review as draft comments with \`forge pr review\` for the user to publish; never publish, approve, merge or post a comment directly. Once \`forge pr review\` has succeeded, report the drafts in a compact list (file:line, one line each, most important first) and a one-line verdict (approve / request changes), then run \`jw done\` last. When you are resumed later, your clone is at trunk: \`jj git fetch\` and \`jj new $sha\` before reading code again.
    EOF
    )

    jq -nc --arg repo "https://$host/$project.git" --arg revision "$sha" --arg prompt "$prompt" --arg url "$url" \
      '{repo: $repo, revision: $revision, prompt: $prompt, url: $url, model: "sonnet"}' | event-pub task.new >/dev/null
  '';
}
