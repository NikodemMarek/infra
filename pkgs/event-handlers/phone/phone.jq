def lines: map(select(. != null and . != "")) | join("\n");

. as $e
| ($e.type // "") as $type
| (if $type == "review.requested" then
     {title: "Plan review: \($e.title)", message: "\($e.session) · r\($e.revision)", priority: 4}
   elif $type == "session.stalled" then
     {title: "\($e.session): stalled", message: "\($e.stall) for \($e.minutes) min", priority: 3}
   elif $type == "task.failed" then
     {title: "\($e.project): task failed", message: ([$e.title, $e.reason] | lines), priority: 3}
   elif ($type | startswith("backup.")) then
     {title: "\($e.project // $e.host // "backup"): \($type | split(".") | last | gsub("_"; " "))", message: ([$e.title, $e.body] | lines), priority: 4}
   else empty end)
