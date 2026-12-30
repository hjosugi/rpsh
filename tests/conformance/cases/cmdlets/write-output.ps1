# rpsh-conformance: level=c2
Write-Output 1 2 3
Write-Output 'a', 'b'
Write-Output (1..3) -NoEnumerate | ForEach-Object { $_.Count }
echo 'via alias'
1, 2 | Out-Host
'x' | Out-Default
Write-Host a b
Write-Host 'a', 'b'
Write-Host 'x'
Write-Host a b -Separator '-'
Write-Host 'a' 'b' -Separator ''
Write-Verbose 'hidden'
Write-Debug 'dbg'
Write-Output 'visible'
(1, 2 | Out-String -Stream | Measure-Object).Count
(1, 2 | Out-String -Stream) -join '|'
'--- out-string stream'
('a', 'b' | Out-String -Stream) -join '|'
('a`nb', 'c' | Out-String -Stream).Count
('a`nb', 'c' | Out-String -Stream) -join '|'
("a`nb" | Out-String -Stream).Count
(Out-String -Stream -InputObject (1, 2)).Count
(@() | Out-String -Stream).Count
('a', [pscustomobject]@{ x = 1 } | Out-String -Stream).Count
'--- write-error parameters'
$e = Write-Error 'boom' -Category InvalidData -ErrorId myid -TargetObject 42 2>&1
$e.CategoryInfo.ToString()
$e.FullyQualifiedErrorId
$e.TargetObject
$e.CategoryInfo.Category
$e.CategoryInfo.TargetName
$e.CategoryInfo.TargetType
$e.CategoryInfo.Activity
$e.CategoryInfo.Reason
$e2 = Write-Error 'plain' 2>&1
$e2.CategoryInfo.ToString()
$e2.FullyQualifiedErrorId
'--- write-information tags'
$r = Write-Information 'msg' -Tags t1, t2 6>&1
$r.GetType().Name
$r.MessageData
$r.Tags -join ','
$r.Tags[0].GetType().Name
$r.Tags.Count
$r.NativeThreadId.GetType().FullName
$r.NativeThreadId -gt 0
$r.ProcessId -eq $PID
$r2 = Write-Information 'bare' 6>&1
$r2.Tags.Count
$r2.MessageData
