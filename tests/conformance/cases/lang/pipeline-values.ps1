# rpsh-conformance: level=c1
# Commands and pipelines stand wherever a value is written.
$h = @{}
$h.a = Write-Output 3
$h.b = 1..3 | ForEach-Object { $_ * 2 }
"$($h.a) $($h.b)"
$list = 0, 0
$list[0] = Write-Output 5
"$list"
$t = @{ d = Write-Output 7; e = 1, 2 | Measure-Object | ForEach-Object { $_.Count } }
"$($t.d) $($t.e)"
function two { return Write-Output 1 2 }
(two).Count
function doubled { return 1..3 | ForEach-Object { $_ * 2 } }
"$(doubled)"
foreach ($x in Write-Output a b) { $x }
foreach ($y in Get-Variable h) { $y.Name }
$acc = @()
$acc += Write-Output 1 2
$acc.Count
$acc += & {}
$acc.Count
$nothing = @(1)
$nothing += Get-Variable nope -ErrorAction Ignore
$nothing.Count
$n = 10
$n -= Write-Output 3
$n
try { throw Write-Output boom } catch { $_.Exception.Message }
$v = if ($true) { Write-Output yes }
$v
$x = Get-Variable nope -ErrorAction SilentlyContinue
"$($null -eq $x) $($Error[0].FullyQualifiedErrorId)"
$Error[0].CategoryInfo.ToString()
$Error[0].Exception.Message
