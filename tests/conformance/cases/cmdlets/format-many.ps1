# rpsh-conformance: level=c1
# Every object is listed, and calculated properties have their values.
1..2 | ForEach-Object { [pscustomobject]@{ n = $_; longername = 'x' } } | Format-List
[pscustomobject]@{ a = 1 }, [pscustomobject]@{ bb = 2; a = 3 } | Format-List
$s = 1..2 | ForEach-Object { [pscustomobject]@{ a = $_; b = 2; c = 3; d = 4; e = 5 } } | Out-String
"$($s.Length) $(($s -split "`n").Count)"
1..2 | ForEach-Object { [pscustomobject]@{ num = $_ } } | Format-Table @{ n = 'x'; e = { $_.num * 2 } }, num
1..2 | ForEach-Object { [pscustomobject]@{ num = $_ } } | Format-List @{ Name = 'doubled'; Expression = { $_.num * 2 } }, @{ Label = 'again'; Expression = 'num' }
1..2 | ForEach-Object { [pscustomobject]@{ num = $_ } } | Select-Object @{ Label = 'x'; Expression = 'num' } | ForEach-Object { $_.x }
Format-List -InputObject ([pscustomobject]@{ a = 1 })
1, 2 | Out-String -NoNewline
Out-String -InputObject (1, 2)
