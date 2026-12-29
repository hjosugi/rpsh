# rpsh-conformance: level=c1
# A missing file is one error among the others; the counts apply per file.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
Set-Content a.txt 1, 2, 3, 4, 5
Set-Content b.log x, y
'--1'
try { Get-Content nope -ErrorAction Stop } catch { $_.FullyQualifiedErrorId; $_.Exception.GetType().Name }
Get-Content nope -ErrorAction SilentlyContinue
'--2'
Get-Content a.txt, nope, b.log -ErrorAction SilentlyContinue -ErrorVariable ev
$ev.Count
'--3'
Get-Content a.txt, b.log -TotalCount 1
Get-Content a.txt, b.log -Tail 1
(Get-Content a.txt, b.log -Raw).Count
'--4'
Get-Content a.txt -ReadCount 2 | ForEach-Object { "[$_] $($_.GetType().Name)" }
Get-Content a.txt -ReadCount 0 | ForEach-Object { "[$_]" }
'--5'
Get-Content * -Include *.log
Get-Content * -Exclude *.log
'--6'
try { Clear-Content nope -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
Test-Path nope
Clear-Content b.log; (Get-Item b.log).Length
Set-Location ..
Remove-Item $dir.FullName -Recurse
