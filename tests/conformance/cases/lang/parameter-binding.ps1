# rpsh-conformance: level=c1
# Names may be shortened, switches take no positional word, and a parameter
# that needs a value says so.
function f { param($Name, $Number, [switch]$Sw) "N=$Name Num=$Number Sw=$Sw args=$($args -join ',')" }
f a b
f a b c
f -Sw x
f x -Sw y
f -Na z
f -Nu 3 q
f -Sw:$false x
f -Name:q
f -Unknown 1 2 3
f -Name -x
f -Name -5
f '-Name' v
try { f -N x } catch { $_.Exception.Message; $_.FullyQualifiedErrorId; $_.CategoryInfo.ToString() }
try { f -Name } catch { $_.Exception.Message; $_.FullyQualifiedErrorId; $_.CategoryInfo.ToString() }
try { f -Number -Sw } catch { $_.Exception.Message }
try { f -Name -Numb } catch { $_.FullyQualifiedErrorId }
function g([int]$A, [switch]$B) { "A=$A B=$B args=$args" }
g -B 1
g 1 2
$h = @{ Sw = $true; Na = 'splat' }
f @h
function u([long]$L, [bool]$B, [object[]]$O, [string[]]$Z) { "$($O.Count) $($null -eq $Z)" }
foreach ($p in '-L', '-B', '-O', '-Z') { try { Invoke-Expression "u $p" } catch { $_.Exception.Message } }
u -L 1
u -O 1, 2 -Z a
