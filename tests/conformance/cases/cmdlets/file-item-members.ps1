# rpsh-conformance: level=c2
# The paths and names that file and directory objects report.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = (Get-Location).Path
function rr($x) { "$x".Replace($root, 'ROOT') }
$null = New-Item -ItemType Directory sub
Set-Content sub/b.txt 'xx'
Set-Content a.txt 'x'
Set-Content .hidden 'x'

rr (Get-Item a.txt).FullName
Get-ChildItem | ForEach-Object { rr $_.FullName }
Get-ChildItem sub | ForEach-Object { rr $_.FullName }
Get-ChildItem -Recurse -File | ForEach-Object { rr $_ }
Get-ChildItem a.txt | ForEach-Object { rr $_.FullName }

$i = Get-Item sub/b.txt
rr "$i"
rr $i.ToString()
rr $i.DirectoryName
rr $i.Directory.FullName
rr $i.PSPath
rr $i.PSParentPath
$i.PSChildName
"$($i.Name) $($i.BaseName) $($i.Extension) $($i.Length) $($i.Exists) $($i.PSIsContainer)"
$d = Get-Item sub
rr $d.Parent.FullName
"$($d.Name) $($d.BaseName) $($d.Exists) $($d.PSIsContainer) $($null -eq $d.DirectoryName)"
$h = Get-Item .hidden -Force
"base=[$($h.BaseName)] ext=[$($h.Extension)]"
rr (Get-Item './sub/../a.txt').FullName
$n = New-Item new.log
$full = rr $n
"$($n.Name) $($n.BaseName) $($n.Extension) $($n.Length) $full"
