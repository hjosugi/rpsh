# rpsh-conformance: level=c2
# Start-Job runs a script block in a child process. Primitive values come back
# with their types, and nested arrays as ArrayList.
$job = Start-Job { param($number, $word) $number * 2; "$word!"; 1.5; $true; , @(1, 'a'); $null; [long] 5 } -ArgumentList 21, 'x'
"$($job.Id) $($job.Name) $($job.PSJobTypeName) [$($job.Location)]"
"[$($job.Command)]"
$waited = Wait-Job $job
"$($waited.Id) $($job.State) $($job.HasMoreData)"
$kept = Receive-Job $job -Keep
$kept.Count
foreach ($item in $kept) { if ($null -eq $item) { 'null' } else { "$($item.GetType().FullName): $item" } }
"$((Receive-Job $job).Count) $($job.HasMoreData)"
"again [$(Receive-Job $job)]"
$named = Start-Job -Name named { 'n' }
"$($named.Id) $($named.Name)"
$named | Wait-Job | Receive-Job
Get-Job | ForEach-Object { "$($_.Id) $($_.Name) $($_.State)" }
Remove-Job $job, $named
"left $(@(Get-Job).Count)"

# The job starts in the caller's location with its environment, and changes
# inside the job stay there.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = (Get-Location).Path
$env:RPSH_JOB_CASE = 'inherited'
$job = Start-Job { "$((Get-Location).Path -eq $args[0]) $env:RPSH_JOB_CASE $($args.Count) $($args[1])"; $env:RPSH_JOB_CASE = 'child'; Set-Location / } -ArgumentList $root, b
$job | Receive-Job -Wait -AutoRemoveJob
"$env:RPSH_JOB_CASE $((Get-Location).Path -eq $root) $(@(Get-Job).Count)"
Set-Location ..
Remove-Item $root -Recurse -Force

# A running job has to be stopped before it is removed.
$slow = Start-Job { Start-Sleep 60 }
"$($slow.State) $($slow.HasMoreData) [$(Receive-Job $slow)]"
try { Remove-Job $slow -ErrorAction Stop } catch { "$($_.FullyQualifiedErrorId) | $_ | $($_.CategoryInfo)" }
"waited [$(Wait-Job $slow -Timeout 1)] $($slow.State)"
"stopped [$(Stop-Job $slow)] $($slow.State) $($slow.HasMoreData)"
"$((Stop-Job $slow -PassThru).State)"
Remove-Job $slow
$slow = Start-Job { Start-Sleep 60 }
Remove-Job $slow -Force
"left $(@(Get-Job).Count)"

$failed = Start-Job { throw 'boom' }
Wait-Job $failed | Out-Null
"$($failed.State) $($failed.HasMoreData)"
$exited = Start-Job { exit 3 }
Wait-Job $exited | Out-Null
"$($exited.State) $($exited.HasMoreData)"
Remove-Job *
"left $(@(Get-Job).Count)"

# Jobs are returned in the order they are named, not the order they end.
$first = Start-Job { Start-Sleep 2; 'a' }
$second = Start-Job { 'b' }
(Wait-Job $first, $second).Name -join ','
(Wait-Job -Id $second.Id, $first.Id).Name -join ','
Receive-Job $second, $first
Remove-Job *

foreach ($attempt in { Receive-Job -Id 999 -ErrorAction Stop }, { Wait-Job -Name nope -ErrorAction Stop }, { Stop-Job -Id 999 -ErrorAction Stop }, { Remove-Job -Name nope -ErrorAction Stop }, { Get-Job -Id 999 -ErrorAction Stop }) {
    try { & $attempt } catch { "$($_.FullyQualifiedErrorId) | $_ | $($_.CategoryInfo) | $($_.TargetObject)" }
}
Remove-Job -Name nope -ErrorAction SilentlyContinue
"after $?"
Start-Job { 1 } | Wait-Job
