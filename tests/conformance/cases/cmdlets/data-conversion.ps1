# rpsh-conformance: level=c1
# ConvertTo-Json, ConvertFrom-Json, ConvertFrom-Csv and Import-Csv.
1, 2, 3 | ConvertTo-Json -Compress
@(1) | ConvertTo-Json -Compress
ConvertTo-Json -InputObject @(1) -Compress
ConvertTo-Json -InputObject @(1, 2) -Compress
[ordered]@{ name = 'n'; ok = $true; nil = $null; num = 1.5 } | ConvertTo-Json
$o = '{"a":[1,2],"b":{"c":"d"}}' | ConvertFrom-Json
"$($o.a.Count) $($o.b.c)"
$h = '{"a":1}' | ConvertFrom-Json -AsHashtable
"$($h['a']) $($h.Count)"
'[{"n":1},{"n":2}]' | ConvertFrom-Json | ForEach-Object n
'a,b', '1,2', '3,4' | ConvertFrom-Csv | ForEach-Object { $_.a + '-' + $_.b }
$dir = New-TemporaryDirectory
'a,b', '1,2' | Set-Content (Join-Path $dir.FullName c.csv)
(Import-Csv (Join-Path $dir.FullName c.csv)).b
Remove-Item -Recurse $dir.FullName
