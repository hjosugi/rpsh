# rpsh-conformance: level=c1
# Select-String writes MatchInfo objects.
Set-Location ([IO.Path]::GetDirectoryName($PSCommandPath))
'abc', 'def', 'ghi' | Select-String b, d
'--2'
$m = 'abc' | Select-String b
"$m"; $m.Line; $m.LineNumber; $m.Pattern; $m.Filename; $m.Path; $m.GetType().Name
'--3'
'abcabc' | Select-String a -AllMatches | ForEach-Object { $_.Matches.Count; $_.Matches[1].Index; $_.Matches.Value -join ',' }
'a1b22' | Select-String '\d+' | ForEach-Object { $_.Matches[0].Value }
'v=12' | Select-String 'v=(\d+)' | ForEach-Object { $_.Matches[0].Groups[1].Value }
'--4'
Select-String -InputObject "one`ntwo" -Pattern two
'x', 'y', 'x' | Select-String x | ForEach-Object { $_.LineNumber }
'--5'
'abc' | Select-String -Pattern B -CaseSensitive
$null -eq ('abc' | Select-String x)
'abc', 'xbz' | Select-String b -Quiet
'abc', 'xbz' | Select-String b -Raw
'--6'
'p', 'q hit', 'r', 's' | Select-String hit -Context 1
$c = 'p', 'q hit', 'r' | Select-String hit -Context 1
"$c"; $c.Context.PreContext; $c.Context.PostContext
'--7'
('abc', 'b' | Select-String b | Out-String).Length
