# rpsh-conformance: level=c1
# Join-String: the property by position, -FormatString, nulls and $OFS.
'1:' + ('a','','b' | Join-String -Separator ',')
'2:' + ([pscustomobject]@{a=1},[pscustomobject]@{b=2},[pscustomobject]@{a=3} | Join-String a -Separator ',')
'3:' + (1,2 | Join-String -FormatString 'n={0}' -Separator ';')
'4:' + (@() | Join-String)
'5:' + (1,2 | Join-String -Property { $_ * 2 } -Separator ',' -OutputPrefix '[' -OutputSuffix ']')
'6:' + ((1,2),3 | Join-String -Separator ',')
'7:' + (1.5,$true | Join-String -Separator ',')
'8:' + (1,2 | Join-String -DoubleQuote -Separator ',')
'9:' + (@{k=1} | Join-String k)
$x = 1,2 | Join-String -FormatString '[{0:d3}]'; '10:' + $x
'11:' + ($null | Join-String -OutputPrefix 'p')
'12:' + (Join-String -InputObject 1,2 -Separator ',')
$OFS = '-'; '13:' + (1,2 | Join-String)
'15:' + ('a''b' | Join-String -SingleQuote)
'16:' + ('a"b' | Join-String -DoubleQuote)
'17:' + (@(1, 2) | Measure-Object).Count
(@(1, 2).Count | ForEach-Object { $_ })
