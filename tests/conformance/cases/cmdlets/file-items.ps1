# rpsh-conformance: level=c1
# New-, Copy-, Move-, Rename- and Remove-Item, with Test-Path.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$i = New-Item -ItemType File x.txt
"$($i.Name) $($i.Length) $(Test-Path x.txt)"
New-Item -ItemType Directory d/e/f | ForEach-Object Name
Test-Path d/e/f
New-Item -Path . -Name n.txt -ItemType File -Value hi | ForEach-Object Name
Get-Content n.txt
Copy-Item n.txt m.txt
Get-Content m.txt
New-Item -ItemType Directory s | Out-Null
'1' > s/a
Copy-Item s t -Recurse
Get-Content t/a
Move-Item m.txt moved.txt
"$(Test-Path m.txt) $(Test-Path moved.txt)"
Rename-Item moved.txt renamed.txt
Test-Path renamed.txt
Remove-Item renamed.txt
Test-Path renamed.txt
Remove-Item s -Recurse -Force
Test-Path s
Test-Path nope
Test-Path x.txt -PathType Leaf
Test-Path . -PathType Container
Set-Location ..
Remove-Item -Recurse $dir.FullName
