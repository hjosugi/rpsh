# rpsh-conformance: level=c2
# New-Module runs a script block in its own session state and exports from it.
$g = 'global-g'
$m = New-Module -Name Demo -ScriptBlock {
    param($prefix = 'p')
    $count = 0
    $secret = 'module secret'
    function Step-Count { $script:count++; "$prefix$script:count" }
    function Get-Seen { "g=$g secret=$secret" }
    Set-Alias stc Step-Count
    'body output is dropped'
}
"$($m.GetType().FullName) $($m.Name) $($m.ModuleType) [$($m.Version)] $m"
"$($m.ExportedFunctions.Keys -join ',') cmds=$($m.ExportedCommands.Count) vars=$($m.ExportedVariables.Count) aliases=$($m.ExportedAliases.Count)"
"$(Step-Count) $(Step-Count)"
Get-Seen
"[$secret][$count]"
(Get-Command Step-Count).ModuleName
(Get-Command Step-Count).Module.Name
(Get-Module | ForEach-Object Name) -contains 'Demo'
$m2 = New-Module -ScriptBlock {
    function A-One { 'a1' }
    function B-Two { 'b2' }
    $v = 1
    $w = 2
    Set-Alias aa A-One
    Export-ModuleMember -Function A-* -Variable v -Alias aa
    function A-Late { 'late' }
}
$m2.Name.StartsWith('__DynamicModule_')
"$($m2.ExportedFunctions.Keys -join ',') / $($m2.ExportedVariables.Keys -join ',') / $($m2.ExportedAliases.Keys -join ',')"
"$(A-One) $(aa) v=$v w=[$w]"
"[$(Get-Command B-Two -ErrorAction SilentlyContinue)][$(Get-Command A-Late -ErrorAction SilentlyContinue)]"
$returned = New-Module -ScriptBlock { 'ret1'; 'ret2' } -ReturnResult
$returned -join '+'
New-Module { param($n) function Get-N { $n } } -ArgumentList 5 | Out-Null
Get-N
$live = New-Module {
    $x = 5
    function Set-X($value) { $script:x = $value }
    Export-ModuleMember -Variable x -Function Set-X
}
"x=$x"
Set-X 9
"x=$x"
$x = 11
& $live { "module sees $x" }
New-Module -Name ByObject { function Get-Object { 'object' } } | Import-Module
Get-Object
(Get-Module ByObject).Name
Remove-Module ByObject
"[$(Get-Command Get-Object -ErrorAction SilentlyContinue)]"
(New-Module { function Get-Nothing { }; Export-ModuleMember }).ExportedCommands.Count
try { Export-ModuleMember -Function x } catch { $_.FullyQualifiedErrorId; "$_"; $_.CategoryInfo.Category }
New-Module -Name Shown { function Show-It { } }
New-Module -Name Several { function Get-One { }; function Get-Two { } }
'after the table'
