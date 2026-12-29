# rpsh-conformance: level=c2
# The event queue: New-Event, Get-Event, Remove-Event and Wait-Event.
$first = New-Event -SourceIdentifier alpha -Sender me -EventArguments 1, 'two' -MessageData note
"$($first.EventIdentifier) $($first.SourceIdentifier) $($first.Sender) [$($first.SourceArgs -join ',')] $($first.MessageData) $($first.SourceArgs.Count)"
$second = New-Event beta
"$($second.SourceArgs.Count) $($null -eq $second.Sender) $($null -eq $second.MessageData) $($null -eq $second.SourceEventArgs) $second"
$null = New-Event ALPHA
"ids=$((Get-Event).EventIdentifier -join ',')"
"alpha=$((Get-Event alpha).EventIdentifier -join ',') two=$((Get-Event -EventIdentifier 2).SourceIdentifier) wild=$(@(Get-Event a*).Count) none=$(@(Get-Event z*).Count)"
foreach ($bad in { Get-Event nope -ErrorAction Stop }, { Get-Event -EventIdentifier 99 -ErrorAction Stop }, { Remove-Event nope -ErrorAction Stop }, { Remove-Event -EventIdentifier 99 -ErrorAction Stop }) {
    try { & $bad } catch { "$($_.FullyQualifiedErrorId) | $_ | $($_.CategoryInfo)" }
}
Get-Event nope -ErrorAction SilentlyContinue
"$((Wait-Event alpha).EventIdentifier) [$(Wait-Event nope -Timeout 1)]"
Remove-Event alpha
"left=$((Get-Event).SourceIdentifier -join ',')"
Get-Event | Remove-Event
"left=$(@(Get-Event).Count)"
$later = New-Event gamma
Remove-Event -EventIdentifier $later.EventIdentifier
"$($later.EventIdentifier) left=$(@(Get-Event).Count)"
