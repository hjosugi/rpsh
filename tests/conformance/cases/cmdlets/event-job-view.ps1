# rpsh-conformance: level=c2
# The default view of event jobs.
Register-EngineEvent first -Action { 1 }
'between'
Register-EngineEvent PowerShell.Exiting -Action { }
$null = New-Event first
'x' | Out-Null
Get-Job
Unregister-Event first
Get-Job
