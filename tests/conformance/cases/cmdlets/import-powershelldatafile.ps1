# rpsh-conformance: level=c1
# Import-PowerShellDataFile reads a constant hashtable and refuses code.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
Set-Content d.psd1 '# comment', '@{', "    Name = 'x'", '    List = @(1, 2,', '        3)', '    Nested = @{ A = $true; B = $null; C = -5; D = 1.5 }', '}'
$data = Import-PowerShellDataFile d.psd1
$data.GetType().FullName
$data.Name
$data.List.Count
$data.Nested.A
$null -eq $data.Nested.B
$data.Nested.C
$data.Nested.D
Set-Content str.psd1 '"text"'
Import-PowerShellDataFile str.psd1 -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
Set-Content bad.psd1 '@{ A = $env:HOME }'
try { Import-PowerShellDataFile bad.psd1 } catch { $_.FullyQualifiedErrorId; "$_" }
Import-PowerShellDataFile rpsh-missing.psd1 -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
try { Import-PowerShellDataFile *.psd1 } catch { $_.FullyQualifiedErrorId }
Set-Location ..
Remove-Item $dir.FullName -Recurse
