# rpsh-conformance: level=c1
# The order of a recursive listing, with and without name filters. Each
# directory holds one directory: pwsh visits siblings in the order the file
# system gives them.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
Set-Content 0.txt 1; Set-Content m.txt 1
New-Item -ItemType Directory b | Out-Null
New-Item -ItemType Directory b/c | Out-Null
Set-Content b/1.txt 1; Set-Content b/9.txt 1; Set-Content b/c/2.txt 1
function show { ($input | ForEach-Object { $_.FullName.Substring($dir.FullName.Length + 1) }) -join ' ' }
'R:' + (Get-ChildItem -Recurse | show)
'RF:' + (Get-ChildItem -Recurse -Filter *.txt | show)
'RI:' + (Get-ChildItem -Recurse -Include *.txt | show)
'RE:' + (Get-ChildItem -Recurse -Exclude nothing | show)
'RE2:' + (Get-ChildItem -Recurse -Exclude b | show)
'IE:' + (Get-ChildItem * -Include *.txt -Exclude 0* | show)
'W:' + (Get-ChildItem * | show)
'Rfile:' + (Get-ChildItem -Recurse -File | show)
'N:' + ((Get-ChildItem -Recurse -Name) -join ' ')
Set-Location ..; Remove-Item $dir.FullName -Recurse -Force
