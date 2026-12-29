# rpsh-conformance: level=c2
# New-ModuleManifest writes the reference's commented template.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$id = '11111111-2222-3333-4444-555555555555'
function Show-Manifest($path) { Get-Content $path | Where-Object { $_ -notlike '# Generated on:*' } }
New-ModuleManifest min.psd1 -Guid $id -Author 'An Author'
Show-Manifest min.psd1
New-ModuleManifest full.psd1 -Guid 'AAAAAAAA-2222-3333-4444-555555555555' -Author "O'Brien" -CompanyName Acme -Copyright '(c) x' -RootModule a.psm1 -ModuleVersion '1.2.3' -Description "it's here" -FunctionsToExport Get-A, Get-B -AliasesToExport @() -CmdletsToExport '*' -VariablesToExport @() -PowerShellVersion '7.0' -RequiredModules @{ ModuleName = 'Microsoft.PowerShell.Utility'; ModuleVersion = '1.0' }, Microsoft.PowerShell.Management -NestedModules n1.psm1, n2.psm1 -RequiredAssemblies b.dll -FileList c.txt, d.txt -ModuleList x, y -Tags t1, t2 -ProjectUri 'http://localhost/p' -LicenseUri 'http://localhost/l' -IconUri 'http://localhost/i' -ReleaseNotes "notes`nline2" -CompatiblePSEditions Core -ScriptsToProcess s.ps1 -TypesToProcess t.ps1xml -FormatsToProcess f.ps1xml -DefaultCommandPrefix Pre -DscResourcesToExport r -HelpInfoUri 'http://localhost/h' -DotNetFrameworkVersion '4.5' -ClrVersion '4.0' -ProcessorArchitecture amd64 -PowerShellHostName h -PowerShellHostVersion '5.1' -Prerelease beta -RequireLicenseAcceptance -ExternalModuleDependencies Microsoft.PowerShell.Utility
Show-Manifest full.psd1
$text = New-ModuleManifest data.psd1 -Guid $id -Author a -PrivateData @{ key = $true } -PassThru
$text -ceq (Get-Content data.psd1 -Raw)
$start = $text.IndexOf('    } # End of PSData')
$text.Substring($start, $text.IndexOf('# HelpInfo') - $start)
foreach ($given in @{ NestedModules = 'n.psm1' }, @{ RequiredModules = 'Microsoft.PowerShell.Utility' }, @{ ModuleList = @{ ModuleName = 'A'; RequiredVersion = '2.0'; Guid = $id } }) {
    New-ModuleManifest each.psd1 -Guid $id -Author a @given
    Get-Content each.psd1 | Where-Object { $_ -like '*ToExport = *' -or $_ -like 'ModuleList*' }
}
$out = New-ModuleManifest quiet.psd1
"[$out]"
try { New-ModuleManifest bad.txt -ErrorAction Stop } catch { $_.FullyQualifiedErrorId; "$_"; $_.CategoryInfo.Category }
$data = Import-PowerShellDataFile full.psd1
$data.ModuleVersion
$data.PrivateData.PSData.Tags -join ','
Set-Location ..
Remove-Item $dir.FullName -Recurse -Force
