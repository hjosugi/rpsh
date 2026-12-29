# rpsh-conformance: level=c1
# Set-Content, Add-Content, Get-Content and Clear-Content on text files.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
'one', 'two', 'three' | Set-Content f.txt
(Get-Content f.txt).Count
Get-Content f.txt -TotalCount 1
Get-Content f.txt -Tail 1
Get-Content -Path f.txt -Raw
Get-Content f.txt | Where-Object { $_ -match 't' }
Add-Content f.txt four
(Get-Content f.txt)[-1]
Set-Content -Path a.txt -Value x -NoNewline
(Get-Content a.txt -Raw).Length
Clear-Content f.txt
"[$(Get-Content f.txt)]"
Test-Path f.txt
"1" > .hidden
"2" >> .hidden
Get-Content .hidden
Set-Location ..
Remove-Item -Recurse -Force $dir.FullName
