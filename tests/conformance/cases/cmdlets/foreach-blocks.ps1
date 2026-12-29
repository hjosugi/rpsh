# rpsh-conformance: level=c1
# Unnamed blocks of ForEach-Object, and what Out-Host keeps back.
1..3 | ForEach-Object { 'b' } { "p$_" } { 'e' }
1..2 | ForEach-Object { 'begin' } { "q$_" }
1..2 | ForEach-Object -Begin { 'B' } { "r$_" }
1..2 | ForEach-Object -End { 'E' } { "s$_" }
ForEach-Object -InputObject (1, 2, 3) -Process { $_.Count }
1..3 | Where-Object { $false; $false }
'--'
1..3 | Where-Object { $false }
$x = 'a' | Out-Host; "[$x]"
function f { 'log' | Out-Host; 'value' }
$r = f; "[$r]"
$y = 1, 2 | Out-Default; "[$y]"
Out-Host -InputObject hi
Out-Default -InputObject 5
