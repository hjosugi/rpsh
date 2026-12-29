# rpsh-conformance: level=c2
# New-PSRoleCapabilityFile and New-PSSessionConfigurationFile write the
# reference's commented templates.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$id = '11111111-2222-3333-4444-555555555555'
New-PSRoleCapabilityFile default.psrc -Guid $id -Author 'An Author'
Get-Content default.psrc
New-PSRoleCapabilityFile full.psrc -Guid $id -Author "O'Brien" -CompanyName Acme -Copyright '(c) x' -Description d -ModulesToImport m1, m2 -VisibleAliases a1 -VisibleCmdlets c1, c2 -VisibleFunctions f1 -VisibleExternalCommands e1, e2 -VisibleProviders p1 -ScriptsToProcess s1, s2 -TypesToProcess t1 -FormatsToProcess o1 -AssembliesToLoad x1, x2
Get-Content full.psrc
New-PSSessionConfigurationFile default.pssc -Guid $id -Author 'An Author'
Get-Content default.pssc
New-PSSessionConfigurationFile full.pssc -Guid $id -Author a -Description d -CompanyName c -Copyright y -SessionType Empty -TranscriptDirectory t -ScriptsToProcess s -VisibleAliases a -VisibleCmdlets b -VisibleFunctions f -VisibleExternalCommands e -VisibleProviders p -ModulesToImport m -TypesToProcess t -FormatsToProcess o -AssembliesToLoad x -LanguageMode FullLanguage -ExecutionPolicy Bypass -SchemaVersion '1.0.0.0' -RunAsVirtualAccount
Get-Content full.pssc
New-PSSessionConfigurationFile cased.pssc -Guid $id -Author a -SessionType restrictedremoteserver -LanguageMode nolanguage -ExecutionPolicy remotesigned -SchemaVersion '2.0'
Get-Content cased.pssc | Where-Object { $_ -cmatch '^(SessionType|LanguageMode|ExecutionPolicy|SchemaVersion)' }
$bytes = Get-Content default.pssc -AsByteStream
"$($bytes[0]) $($bytes[1]) $($bytes[2]) $($bytes[-1]) $($bytes[-2])"
foreach ($bad in { New-PSRoleCapabilityFile bad.txt -ErrorAction Ignore }, { New-PSSessionConfigurationFile bad.txt -ErrorAction Ignore }) {
    try { & $bad } catch { "$($_.FullyQualifiedErrorId) | $_ | $($_.CategoryInfo)" }
}
Set-Location ..
Remove-Item $dir.FullName -Recurse -Force
