# rpsh-conformance: level=c1
# Variables that are missing or already there, and pipeline input.
Get-Variable nope -ErrorAction SilentlyContinue
try { Get-Variable nope -ErrorAction Stop } catch { $_.FullyQualifiedErrorId; $_.Exception.Message; $_.CategoryInfo.ToString() }
try { Remove-Variable nope -ErrorAction Stop } catch { $_.FullyQualifiedErrorId; $_.CategoryInfo.ToString() }
try { Clear-Variable nope -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
$o = 1
& { try { Remove-Variable o -ErrorAction Stop } catch { $_.Exception.Message } }
"$o"
try { New-Variable o 2 -ErrorAction Stop } catch { $_.FullyQualifiedErrorId; $_.Exception.Message }
New-Variable o 3 -Force; $o
function f { New-Variable o 9; $o }; f
Get-Variable nope, o -ErrorAction Ignore -ValueOnly
(Get-Variable HOME, PID, true -ErrorAction Stop).Count
'piped' | Set-Variable p; $p
1, 2 | Set-Variable q; "$q"; $q.GetType().Name
@() | Set-Variable e; $null -eq $e
'x' | New-Variable nv; $nv
'gci' | Get-Alias | ForEach-Object { $_.Name }
(@() | Get-Alias | Measure-Object).Count
