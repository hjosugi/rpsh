# rpsh-conformance: level=c2
# A .psm1 file has its own session state and exports only what it declares.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
Set-Content lib.psm1 'param($x = ''dx'')', '$script:loads = 1 + $script:loads', '$Inner = ''inner''', 'function Get-Lib { "x=$x loads=$script:loads inner=$Inner caller=[$callerVar]" }', 'function Set-LibGlobal { $global:fromLib = ''set'' }', '''body output'''
Set-Content exp.psm1 'function Get-Pub { "pub $(Get-Priv)" }', 'function Get-Priv { ''priv'' }', '$Shared = ''shared''', '$Hidden = ''hidden''', 'Set-Alias gpub Get-Pub', 'Export-ModuleMember -Function Get-Pub -Variable Shared -Alias gpub'
$callerVar = 'script'
function Invoke-Caller { $callerVar = 'local'; Get-Lib }
$result = Import-Module ./lib.psm1
"[$result]"
Get-Lib
Invoke-Caller
"[$Inner]"
Set-LibGlobal
$fromLib
Import-Module ./lib.psm1 -Force -ArgumentList 'again'
Get-Lib
Import-Module ./exp.psm1
"$(Get-Pub) | $Shared | [$Hidden] | $(gpub)"
"[$(Get-Command Get-Priv -ErrorAction SilentlyContinue)]"
(Get-Module -Name exp, lib | ForEach-Object Name) -join ','
$module = Get-Module exp
"$($module.ExportedFunctions.Keys -join ',')/$($module.ExportedVariables.Keys -join ',')/$($module.ExportedAliases.Keys -join ',') $($module.ModuleType) $($module.Version)"
(Get-Alias gpub).ModuleName
(Get-Command Get-Pub).Source
Remove-Module exp
"[$(Get-Command Get-Pub -ErrorAction SilentlyContinue)][$Shared][$(Get-Command gpub -ErrorAction SilentlyContinue)]"
function Invoke-Import { Import-Module ./exp.psm1; "inside: $(Get-Pub)" }
Invoke-Import
"$(Get-Pub) $Shared"
$passed = Import-Module ./exp -Force -PassThru
"$($passed.GetType().Name) $($passed.Name)"
$null = New-Item -ItemType Directory folder
Set-Content folder/folder.psm1 'function Get-Folder { ''folder'' }'
Import-Module ./folder
Get-Folder
Set-Content names.psm1 'function Blorp-It { }', 'function Get-A-B { }', 'function plain { }'
Import-Module ./names.psm1
Import-Module ./names.psm1 -Force -DisableNameChecking
Set-Content early.psm1 'return', 'function Get-Never { }'
Import-Module ./early.psm1
"[$(Get-Command Get-Never -ErrorAction SilentlyContinue)]"
Set-Content boom.psm1 'function Get-Before { }', 'throw ''load boom'''
try { Import-Module ./boom.psm1 } catch { "$_"; $_.FullyQualifiedErrorId }
"[$(Get-Command Get-Before -ErrorAction SilentlyContinue)]"
Import-Module ./nothing.psm1 -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
Remove-Module nothing -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
Remove-Module nothing*
Set-Location ..
Remove-Item $dir.FullName -Recurse -Force
