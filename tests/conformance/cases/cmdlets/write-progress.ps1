# rpsh-conformance: level=c1
# Without a console Write-Progress only validates its parameters.
'a'
Write-Progress -Activity x -Status y -PercentComplete 50 -Id 1
Write-Progress x -Completed
$result = Write-Progress x
$null -eq $result
foreach ($block in { Write-Progress x -PercentComplete 101 }, { Write-Progress x -PercentComplete -2 }, { Write-Progress x -Id -1 }) {
    try { & $block } catch { $_.FullyQualifiedErrorId; "$_" }
}
'b'
