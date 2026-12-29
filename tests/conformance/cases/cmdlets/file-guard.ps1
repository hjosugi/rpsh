# rpsh-conformance: level=c2
# What the file cmdlets protect unless -Force, -Recurse or a new name is given.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = (Get-Location).Path
function rr($x) { "$x".Replace($root, 'ROOT') }
function report($record) { rr "$($record.FullyQualifiedErrorId) | $($record.Exception.Message)" }
function left { (Get-ChildItem -Recurse -Force -Name | Sort-Object) -join ',' }
$null = New-Item -ItemType Directory sub
$null = New-Item -ItemType Directory empty
Set-Content sub/k.txt k
Set-Content f.txt original
Set-Content g.txt other
Set-Content .h hidden
Set-Content ro.txt locked
chmod a-w ro.txt

try { New-Item f.txt -ErrorAction Stop } catch { report $_ }
try { New-Item -ItemType Directory sub -ErrorAction Stop } catch { report $_ }
try { Rename-Item f.txt g.txt -ErrorAction Stop } catch { report $_ }
try { Move-Item f.txt g.txt -ErrorAction Stop } catch { report $_ }
try { Copy-Item f.txt f.txt -ErrorAction Stop } catch { report $_ }
try { Copy-Item f.txt . -ErrorAction Stop } catch { report $_ }
try { Remove-Item sub -ErrorAction Stop } catch { report $_ }
try { Remove-Item .h -ErrorAction Stop } catch { report $_ }
try { Remove-Item ro.txt -ErrorAction Stop } catch { report $_ }
try { Remove-Item missing -ErrorAction Stop } catch { report $_ }
Set-Location sub
$root = (Get-Location).Path
try { Remove-Item .. -Recurse -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
Set-Location ..
$root = (Get-Location).Path
left
"$(Get-Content f.txt) $(Get-Content g.txt)"

Remove-Item missing -ErrorAction SilentlyContinue
report $Error[0]
Remove-Item .h*
Remove-Item *.none
Remove-Item empty
Remove-Item g.txt -Confirm:$false -WhatIf:$false
left
Remove-Item .h, ro.txt -Force
$null = New-Item f.txt -Force -Value new
"$(Get-Content f.txt)"
Set-Content .h hidden
Set-Content g.txt other
Move-Item g.txt f.txt -Force
"$(Get-Content f.txt)"
(New-Item -Type dir made).Name
(New-Item -ItemType d made2).Name
Remove-Item * -Recurse
left
