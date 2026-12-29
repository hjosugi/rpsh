# rpsh-conformance: level=c1
# Name filters of Get-ChildItem and Get-Item, and a piped New-Item value.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
Set-Content a.txt 1; Set-Content b.log 2; New-Item -ItemType Directory d | Out-Null; Set-Content d/c.txt 3; Set-Content d/e.log 4
'--1'; Get-ChildItem -Filter *.txt | % Name
'--2'; Get-ChildItem -Exclude *.txt | % Name
'--3'; Get-ChildItem -Include *.txt | % Name
'--4'; Get-ChildItem * -Include *.txt | % Name
'--5'; Get-ChildItem -Recurse -Include *.txt | % Name
'--6'; Get-ChildItem -Recurse -Exclude *.txt | % Name
'--7'; Get-ChildItem -Recurse -Filter *.log | % Name
'--8'; Get-Item * -Filter *.log | % Name
'--9'; Get-Item * -Exclude *.log | % Name
'--10'; 'v' | New-Item f.txt | % Length; Get-Content f.txt
'--11'; New-Item g.txt -Value abc | % Length
'--12'; Get-ChildItem -Name -Filter *.txt
'--13'; Get-ChildItem . -Filter *.TXT | % Name
'--14'; 'w' | New-Item -ItemType File h.txt | % Length
Set-Location ..; Remove-Item $dir.FullName -Recurse -Force
