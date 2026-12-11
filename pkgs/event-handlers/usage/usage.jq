def level: if . >= 95 then 95 elif . >= 80 then 80 else 0 end;
def num: if type == "number" then . else null end;

{five_hour: "5-hour", seven_day: "weekly"} as $label
| {five_hour: "%H:%M", seven_day: "%a %H:%M"} as $fmt
| . as $ev
| ($ev.limited // false) as $elimited
| [("five_hour", "seven_day")
   | . as $name
   | ($ev[$name] // {}) as $e
   | ($old[$name] // {}) as $o
   | ($o.resets_at // 0) as $or
   | select(($e.used_pct | type) == "number"
            and ($e.resets_at | type) == "number"
            and $e.resets_at > $now
            and $e.resets_at >= $or)
   | ($e.resets_at == $or) as $same
   | {name: $name,
      resets_at: $e.resets_at,
      used_pct: (if $same then [$e.used_pct, ($o.used_pct // 0)] | max else $e.used_pct end),
      prev: (if $same then ($o.used_pct // 0) | level else 0 end)}] as $ws
| ([$ws[] | select(.used_pct >= 100) | .resets_at]
   | if length > 0 then . else [$ws[].resets_at] end | min) as $fallback
| (($ev.limited_until | num) // $fallback) as $until
| ($old.limited_until | num) as $ou
| (if $ou != null and $ou > $now then $ou else null end) as $oactive
| (if $elimited and $until != null and $until > $now then [$until, $oactive] | map(select(. != null)) | max
   elif $elimited then $oactive
   elif $oactive != null and any($ws[]; .resets_at > $oactive) then null
   else $oactive end) as $limit_until
| (if $limit_until != null and ($oactive == null or $limit_until > $oactive) then
     [{urgency: "critical",
       text: ("Claude usage limited until "
         + ($limit_until | strflocaltime(if $limit_until - $now > 86400 then "%a %H:%M" else "%H:%M" end)))}]
   else [] end) as $limit
| [$ws[]
   | select((.used_pct | level) > .prev and ($elimited | not))
   | .name as $name
   | {urgency: "normal",
      text: ("Claude \($label[$name]) usage at \(.used_pct)%, resets " + (.resets_at | strflocaltime($fmt[$name])))}] as $threshold
| {notes: ($limit + $threshold),
   state: ({updated_at: $now}
     + ($old | {five_hour, seven_day} | with_entries(select(.value != null)))
     + ($ws | map({key: .name, value: {used_pct, resets_at}}) | from_entries)
     + {limited: ($limit_until != null)}
     + (if $limit_until != null then {limited_until: $limit_until} else {} end))}
