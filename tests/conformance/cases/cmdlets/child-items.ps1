# rpsh-conformance: level=c1
# Get-ChildItem, Get-Item, Split-Path, Resolve-Path and the location stack.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = (Get-Location).Path
'1' > b.txt
'22' > a.log
New-Item -ItemType Directory z/y | Out-Null
'1' > z/y/c
'1' > .dot
Get-ChildItem | ForEach-Object Name
(Get-ChildItem *.txt).Name
(Get-ChildItem -Filter *.log).Name
Get-ChildItem -Recurse -File | ForEach-Object Name
Get-ChildItem -Name
@(Get-ChildItem).Count
@(Get-ChildItem -Force).Count
Get-ChildItem -File | Sort-Object Length -Descending | ForEach-Object Name
$f = Get-Item b.txt
"$($f.Name) $($f.BaseName) $($f.Extension) $($f.Length) $($f.PSIsContainer)"
(Get-Item .).PSIsContainer
(Get-ItemProperty b.txt).Name
Split-Path /a/b/c.txt
Split-Path /a/b/c.txt -Leaf
Split-Path /a/b/c.txt -Extension
Split-Path /a/b/c.txt -LeafBase
(Resolve-Path b.txt).Path -eq (Join-Path $root b.txt)
Push-Location z
(Get-Location).Path -eq (Join-Path $root z)
Pop-Location
(Get-Location).Path -eq $root
Set-Location ..
Remove-Item -Recurse -Force $dir.FullName
