# rpsh-conformance: level=c2
# State lookup, alias help and event queue filtering.
Set-Variable -Name SampleNumber -Value 42
(Get-Variable -Name Sampl*Number).Value
Set-Alias Show-Value Write-Output
(Get-Help Show-Value).Name
(Get-Command Show-Value).Definition
$null = New-Event -SourceIdentifier alpha -MessageData 'one'
$null = New-Event -SourceIdentifier beta -MessageData 'two'
(Get-Event -SourceIdentifier 'b*').MessageData
Remove-Event -SourceIdentifier alpha
(Get-Event).SourceIdentifier
(Get-ExecutionPolicy).ToString()
