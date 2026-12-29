# rpsh-conformance: level=c1
# A top-level JSON array is written element by element.
'[1,2]' | ConvertFrom-Json | ForEach-Object { "item $_" }
('[]' | ConvertFrom-Json | Measure-Object).Count
$x = '[[1,2],[3]]' | ConvertFrom-Json
"$($x.Count) $($x[0].Count)"
('[{"a":1},{"a":2}]' | ConvertFrom-Json | Where-Object a -eq 2).a
('[1,2]' | ConvertFrom-Json -NoEnumerate).Count
ConvertFrom-Json -InputObject '[3]'
('1' | ConvertFrom-Json).GetType().Name
('{"a":1}' | ConvertFrom-Json).a.GetType().Name
("[1,`n2]" -split "`n" | ConvertFrom-Json) -join ';'
('{"a":1}', '{"a":2}' | ConvertFrom-Json).a -join ';'
('{"a":1,"a":2}' | ConvertFrom-Json).a
$null -eq ('null' | ConvertFrom-Json)
