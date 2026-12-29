# rpsh-conformance: level=c1
# Seeded random numbers, time spans, providers, drives and env items.
Get-Random -SetSeed 42 -Maximum 100
Get-Random -Maximum 100
(1..5 | Get-Random -Count 5 -SetSeed 1) -join ','
Get-Random -Minimum 1 -Maximum 2
(New-TimeSpan -Hours 25 -Minutes 1).ToString()
$t = New-TimeSpan -Days 1
"$($t.TotalHours) $($t.Days)"
Start-Sleep -Milliseconds 10
Start-Sleep 0
Invoke-Expression '1 + 2'
'$v = 3' | Invoke-Expression
$v
(Get-PSDrive -PSProvider Variable).Name
(Get-PSDrive -Name Env).Name
(Get-PSProvider Environment).Name
Set-Item env:RPSH_CASE bar
$env:RPSH_CASE
Clear-Item env:RPSH_CASE
"[$env:RPSH_CASE]"
(Get-Command Get-Content).CommandType
function f {}
(Get-Command f).CommandType
(Get-Host).Name
(Get-Culture).Name
(Get-UICulture).Name
