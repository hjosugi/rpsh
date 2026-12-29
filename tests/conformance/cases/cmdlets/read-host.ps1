# rpsh-conformance: level=c1 host=interactive
# Read-Host with redirected input: each line taken is shown, then returned.
$a = Read-Host
"a=[$a] $($a.GetType().Name)"
$b = Read-Host 'Name'
"b=[$b]"
$c = Read-Host -Prompt 'one', 'two'
"c=[$c]"
$d = Read-Host word another
"d=[$d] $($d.Length)"
$e = Read-Host -Prompt $null
"e=[$e]"
$f = Read-Host p:
"f=[$f]"
$g = Read-Host
"g-null=$($null -eq $g)"
$h = Read-Host 'after end'
"h-null=$($null -eq $h)"
