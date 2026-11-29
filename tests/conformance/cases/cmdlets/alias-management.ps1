# rpsh-conformance: level=c2
# New-Alias and Remove-Alias manage session aliases.
New-Alias -Name rpsh-test -Value Get-Date
(Get-Alias rpsh-test).Name
(Get-Alias rpsh-test).Definition
(Get-Alias rpsh-test).GetType().FullName
Remove-Alias rpsh-test
Test-Path Alias:rpsh-test
$alias = New-Alias -Name rpsh-pass -Value Get-Verb -PassThru
$alias.GetType().FullName
$alias.Name
$alias.Definition
Remove-Alias -Name rpsh-pass
New-Alias rpsh-force Get-Date
New-Alias rpsh-force Get-Verb -Force
(Get-Alias rpsh-force).Definition
Remove-Alias rpsh-force
