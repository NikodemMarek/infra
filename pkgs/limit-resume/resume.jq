def num: if type == "number" then . else null end;
def windows: [(.five_hour, .seven_day) | select(type == "object")];
def exhausted: [windows[] | select(((.used_pct | num) // 0) >= 100) | .resets_at | num];
def resets: [windows[] | .resets_at | num];

($usage | [(.limited_until | num)] + exhausted | map(select(. != null))) as $marks
| ($usage | resets | map(select(. != null))) as $resets
| select(.status == "limited" and .reaped == null and (.status_at | num) != null)
| .status_at as $marked
| ([$marks[] | select(. > $marked)] | max) as $blocking
| ([$resets[] | select(. > $marked)] | min) as $earliest
| ($blocking // $earliest // ($marked + 18000)) as $resume_at
| [.name, ($marked | tostring), ($now >= $resume_at + 60)]
| @tsv
