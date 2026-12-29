# rpsh-conformance: level=c2
# Register-EngineEvent actions run when the next command, block or loop starts.
$job = Register-EngineEvent -SourceIdentifier ping -Action {
    $count++
    "run=$count source=$($Event.SourceIdentifier) sender=$Sender args=$($args -join ',') data=$($Event.MessageData) subscription=$($EventSubscriber.SubscriptionId) none=$($null -eq $EventArgs)"
}
"$($job.Id) $($job.Name) $($job.State) $($job.HasMoreData)"
$null = New-Event ping -Sender S -EventArguments 1, 2 -MessageData hello
"before $($job.State)"
Get-Date | Out-Null
"after $($job.State) $($job.HasMoreData) queued=$(@(Get-Event).Count)"
$null = New-Event ping
Receive-Job $job -Keep
'--'
Receive-Job -Id $job.Id
'--'
Receive-Job -Name ping
'--'
$limited = Register-EngineEvent pong -Action { "pong $($Event.EventIdentifier)" } -MaxTriggerCount 1
$null = New-Event pong
$null = New-Event pong
"$($limited.State) $($limited.HasMoreData) subscribers=$((Get-EventSubscriber).SourceIdentifier -join ',') queued=$((Get-Event).SourceIdentifier -join ',')"
Receive-Job $limited

$global:log = 'log'
$null = Register-EngineEvent tick -Action { $global:log += '+tick' }
$null = New-Event tick
"expression $log"
foreach ($i in 1) { "loop $log" }
$null = New-Event tick
& { "block $log" }
$null = New-Event tick
"x" | Out-Null
"pipeline $log"
function raise {
    $null = New-Event tick
    "inside $log"
}
raise
"outside $log"
Get-Variable log -ValueOnly

Get-EventSubscriber tick
'--'
$exiting = Register-EngineEvent PowerShell.Exiting -Action { }
"$($exiting.Id) $($exiting.Name) $($exiting.State)"
'--'
Get-EventSubscriber p*g | Unregister-Event
"$($job.State) $($job.HasMoreData)"
(Get-EventSubscriber).SourceIdentifier -join ','
Unregister-Event -SubscriptionId 3
try { Unregister-Event nope -ErrorAction Stop } catch { "$($_.FullyQualifiedErrorId) | $_" }
try { Unregister-Event -SubscriptionId 99 -ErrorAction Stop } catch { "$($_.FullyQualifiedErrorId) | $_" }
try { Get-EventSubscriber nope -ErrorAction Stop } catch { "$($_.FullyQualifiedErrorId) | $_" }
try { Get-EventSubscriber -SubscriptionId 99 -ErrorAction Stop } catch { "$($_.FullyQualifiedErrorId) | $_" }
try { Register-EngineEvent nothing } catch { "$($_.FullyQualifiedErrorId) | $_ | $($_.CategoryInfo)" }
(Get-Job).Name -join ','
"$((Get-Job -Id 2).State) $((Get-Job -Name ping).Id)"
