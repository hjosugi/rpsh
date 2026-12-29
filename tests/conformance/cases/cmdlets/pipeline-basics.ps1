# rpsh-conformance: level=c1
# ForEach-Object, Where-Object, Measure-Object, Group-Object, Out-*.
1, 2, 3 | ForEach-Object { $_ * 2 }
'ab', 'cde' | ForEach-Object Length
'ab' | ForEach-Object -MemberName ToUpper
1..3 | ForEach-Object -Begin { $s = 0 } -Process { $s += $_ } -End { $s }
1..6 | Where-Object { $_ % 2 -eq 0 }
'apple', 'banana' | Where-Object Length -eq 5
$m = 1..10 | Measure-Object -Sum -Average -Maximum -Minimum
"$($m.Count) $($m.Sum) $($m.Average) $($m.Maximum) $($m.Minimum)"
'a b', 'c' | Measure-Object -Word -Line -Character | Out-String
'a', 'b', 'a' | Group-Object | Out-String
'a', 'bb', 'a' | Group-Object -NoElement | Out-String
1..12 | Group-Object { 'x' } | Out-String
1..6 | Group-Object { $_ % 2 } | Out-String
'a', 'b', 'a' | Group-Object | Format-Table Name, Count | Out-String
[pscustomobject]@{ k = 'x'; v = 1 }, [pscustomobject]@{ k = 'y'; v = 2 } | Group-Object k | Out-String
$g = 'x', 'y', 'x' | Group-Object -AsHashTable -AsString
"$($g.x.Count)"
'x' | Out-Null
$s = 'a', 'b' | Out-String
"[$s]"
'h' | Out-Host
'd' | Out-Default
