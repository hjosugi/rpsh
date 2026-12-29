# rpsh-conformance: level=c2
# Outside Windows every scope is Unrestricted and nothing can be set, so this
# case changes no policy.
function show($e) { "$($e.FullyQualifiedErrorId) | $($e.CategoryInfo) | $($e.Exception.Message)" }

Get-ExecutionPolicy
$p = Get-ExecutionPolicy
"$p $($p.value__) $([int]$p) $($p.ToString()) $($p.GetType().Name)"
"$($p -eq 'unrestricted') $($p -ne 'Bypass') $($p -eq 0) $($p -eq 'nothing') $($p -lt 'Bypass') $('Unrestricted' -eq $p)"
Get-ExecutionPolicy -Scope Process
Get-ExecutionPolicy LocalMachine
$l = Get-ExecutionPolicy -List
$l.Count
$l | ForEach-Object { "$($_.Scope)=$($_.ExecutionPolicy) $($_.Scope.value__)" }
$p -eq $l[0].ExecutionPolicy

try { Set-ExecutionPolicy Bypass -Scope Process -Force } catch { show $_ }
try { Set-ExecutionPolicy Restricted -ErrorAction SilentlyContinue } catch { show $_ }
"env=[$env:PSExecutionPolicyPreference] now=$(Get-ExecutionPolicy -Scope Process)"
Set-ExecutionPolicy remotesigned -WhatIf
Set-ExecutionPolicy -ExecutionPolicy AllSigned -Scope CurrentUser -Force -WhatIf
try { Get-ExecutionPolicy -Scope Nope } catch { show $_ }
try { Set-ExecutionPolicy Sometimes -Force } catch { show $_ }
# Last, because a table is written when its width is known.
$l
