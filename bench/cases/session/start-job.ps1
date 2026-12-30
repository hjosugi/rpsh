# End-to-end cost including child startup, waiting and disposal.
$job = Start-Job { 6 * 7 }
Wait-Job $job | Out-Null
Receive-Job $job
Remove-Job $job
