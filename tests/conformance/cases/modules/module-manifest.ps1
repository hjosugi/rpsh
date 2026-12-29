# rpsh-conformance: level=c2
# Test-ModuleManifest and Import-Module read the same manifest.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = (Get-Location).Path
$leaf = $dir.Name
New-Item -ItemType Directory Mod | Out-Null
Set-Content Mod/Mod.psm1 @'
function Get-A { 'a' }
function Get-B { 'b' }
$va = 'va'
Set-Alias ga Get-A
Export-ModuleMember -Function Get-A, Get-B -Variable va -Alias ga
'@
Set-Content Mod/Mod.psd1 @'
@{
    RootModule        = 'Mod.psm1'
    ModuleVersion     = '1.2.3'
    GUID              = '11111111-2222-3333-4444-555555555555'
    Author            = 'me'
    Description       = 'desc'
    PowerShellVersion = '7.0'
    FunctionsToExport = 'Get-A', 'Get-Nothing'
    VariablesToExport = '*'
    AliasesToExport   = '*'
    CmdletsToExport   = @()
    PrivateData       = @{ PSData = @{ Tags = 't1'; ProjectUri = 'http://localhost/p'; ReleaseNotes = 'first' } }
}
'@
Set-Content W.psm1 @'
function Get-W1 { 'w1' }
function Get-W2 { 'w2' }
Set-Alias gw Get-W1
'@
Set-Content star.psd1 "@{ ModuleVersion = '1.0'; RootModule = 'W.psm1'; FunctionsToExport = '*'; AliasesToExport = '*' }"
Set-Content wild.psd1 "@{ ModuleVersion = '1.0'; RootModule = 'W'; FunctionsToExport = 'Get-W*'; VariablesToExport = 'wv'; AliasesToExport = 'gw' }"
Set-Content none.psd1 "@{ ModuleVersion = '1.0'; RootModule = 'W.psm1'; FunctionsToExport = @(); AliasesToExport = @() }"
Set-Content empty.psd1 "@{ ModuleVersion = '2.0'; FunctionsToExport = 'X-Y' }"
Set-Content new.psd1 "@{ ModuleVersion = '2.0'; PowerShellVersion = '99.0' }"
Set-Content missing.psd1 "@{ ModuleVersion = '2.0'; RootModule = 'missing.psm1' }"
Set-Content bogus.psd1 "@{ ModuleVersion = '2.0'; Bogus = 1 }"

function Show-Module($m) {
    $base = $m.ModuleBase.Substring($m.ModuleBase.IndexOf($leaf) + $leaf.Length)
    "$($m.Name) $($m.ModuleType) $($m.Version) [$($m.Author)] [$($m.Description)] root=$($m.RootModule) base=$base file=$(Split-Path $m.Path -Leaf)"
    "  functions=$($m.ExportedFunctions.Keys -join ',') variables=$($m.ExportedVariables.Keys -join ',') aliases=$($m.ExportedAliases.Keys -join ',') commands=$($m.ExportedCommands.Keys -join ',')"
}

$tested = Test-ModuleManifest ./Mod/Mod.psd1
Show-Module $tested
"$($tested.Guid) $($tested.PowerShellVersion) $($tested.Tags -join ',') $($tested.ProjectUri) $($tested.ReleaseNotes) $($tested.PrivateData.PSData.Tags)"
"[$(Get-Module Mod)] [$(Get-Command Get-A -ErrorAction SilentlyContinue)]"
foreach ($name in 'star', 'wild', 'none', 'empty') {
    Show-Module (Test-ModuleManifest "./$name.psd1")
}
(Test-ModuleManifest -Path ./Mod/*.psd1).Name
('star.psd1' | Test-ModuleManifest).Name

Import-Module ./Mod
Show-Module (Get-Module Mod)
"$(Get-A) $(ga) $va [$(Get-Command Get-B -ErrorAction SilentlyContinue)]"
(Get-Module Mod).ExportedCommands.Values | ForEach-Object { "$($_.CommandType) $($_.Name) $($_.ModuleName) $($_.Version)" }
Remove-Module Mod
"[$(Get-Command Get-A -ErrorAction SilentlyContinue)] [$va]"
foreach ($name in 'star', 'wild', 'none', 'empty') {
    $imported = Import-Module "./$name.psd1" -PassThru
    Show-Module $imported
    "  [$(Get-Command Get-W1 -ErrorAction SilentlyContinue)] [$(Get-Command gw -ErrorAction SilentlyContinue)]"
    Remove-Module $name
}
foreach ($name in 'new', 'missing', 'bogus') {
    try {
        Import-Module "./$name.psd1" -ErrorAction Stop
    } catch {
        $_.FullyQualifiedErrorId
        $_.CategoryInfo.Category
        "$_".Replace($root, 'ROOT')
    }
}
try {
    Test-ModuleManifest ./nothing.psd1 -ErrorAction Stop
} catch {
    "$($_.FullyQualifiedErrorId) $($_.CategoryInfo.Category)"
    "$_"
}
Set-Location ..
Remove-Item $root -Recurse -Force
