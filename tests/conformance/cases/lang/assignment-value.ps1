# rpsh-conformance: level=c1
# An assignment in parentheses or on the right of another is a value, and
# `[type]$name` keeps its type for later assignments.
($z = 5)
($z = 1, 2, 3).Count
$a = $b = 3
"$a$b"
if (($k = 7) -gt 1) { "k=$k" }
while (($n -lt 2) -and ($m = 1)) { $n++ }
"$n $m"
($a += 4)
(($one = @(1))).GetType().Name
$lines = ($seen = 1..3 | ForEach-Object { $_ * 2 })
"$lines|$seen"

[int]$x = '5'
$x + 1
$x = '12'
$x.GetType().Name
$x++
$x += '4'
$x
try { $x = 'abc' } catch { $_.FullyQualifiedErrorId; $_.CategoryInfo.ToString(); $_.Exception.Message }
"[$x]"
[string]$s = $null
"[$s] $($s.GetType().Name)"
$s = 1, 2
"[$s]"
[int]$i = $null
$i
[array]$list = 1
$list.GetType().Name
[object[]]$o = 'x'
$o.Count
[bool]$flag = 0
"$flag"
try { $flag = 'false' } catch { $_.Exception.Message }
[double]$d = '1.5'
$d * 2
[long]$total = 0
foreach ($v in 1..3) { $total += $v }
"$total $($total.GetType().Name)"
function twice([int]$n) { $n = '4'; $n + $n }
twice 1
function f { [int]$local = 1 }
f
$local = 'free'
$local
