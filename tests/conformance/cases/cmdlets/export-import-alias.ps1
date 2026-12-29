# rpsh-conformance: level=c1
# Export-Alias and Import-Alias round trip session aliases through a file.
# The header names the user, time and host, so only the entries are printed.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
function entries($path) { Get-Content $path | Select-Object -Skip 4 }
New-Alias zz-one Get-Date
New-Alias zz-two Get-Verb -Description 'two, "quoted"'
(Get-Alias zz-two).Description
Export-Alias -Path a.csv -Name zz-*
entries a.csv
Export-Alias a.ps1 zz-* -As Script
entries a.ps1
$passed = Export-Alias b.csv zz-one -PassThru
$passed.GetType().FullName
$passed.Name
Export-Alias b.csv gal -Append -Description appended
Get-Content b.csv | Where-Object { $_ -notlike '# *:*' }
Export-Alias c.csv nomatch-*
(Get-Content c.csv).Count
Export-Alias c.csv rpsh-missing -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
"$($Error[0])"
try { Export-Alias b.csv zz-one -NoClobber } catch { $_.FullyQualifiedErrorId }
try { Export-Alias missing/x.csv zz-one } catch { $_.FullyQualifiedErrorId }
Remove-Alias zz-one, zz-two
Import-Alias a.csv
(Get-Alias zz-*).DisplayName
(Get-Alias zz-two).Description
$Error.Clear()
Import-Alias a.csv -ErrorAction SilentlyContinue
$Error.Count
$Error[0].FullyQualifiedErrorId
"$($Error[0])"
(Import-Alias a.csv -Force -PassThru).Name
Set-Content t.csv '# comment', '', ' qa , Get-Date ,x""y,None', '"qb","Get-Date","d,e",None'
Import-Alias t.csv -PassThru | ForEach-Object { "[$($_.Name)|$($_.Definition)|$($_.Description)]" }
try { Import-Alias rpsh-missing.csv } catch { $_.FullyQualifiedErrorId }
Set-Content bad.csv 'qc,Get-Date,,None', 'x,y'
try { Import-Alias bad.csv } catch { $_.FullyQualifiedErrorId }
Test-Path Alias:qc
Set-Content bad.csv 'qd,Get-Date,,Bogus', 'qe,Get-Date,,None'
$Error.Clear()
(Import-Alias bad.csv -PassThru -ErrorAction SilentlyContinue).Name
$Error[0].FullyQualifiedErrorId
Set-Location ..
Remove-Item $dir.FullName -Recurse
