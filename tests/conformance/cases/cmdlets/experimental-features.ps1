# rpsh-conformance: level=c2
Get-ExperimentalFeature | ForEach-Object { "$($_.Name)|$($_.Enabled)|$($_.Source)|$($_.Description)" }
(Get-ExperimentalFeature -Name 'PSProfile*','PS*').Name
(Get-ExperimentalFeature 'psload*').GetType().FullName
@(Get-ExperimentalFeature 'no-such-*').Count
'PSProfile*' | Get-ExperimentalFeature | ForEach-Object Name
