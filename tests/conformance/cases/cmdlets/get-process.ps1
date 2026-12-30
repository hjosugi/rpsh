# rpsh-conformance: level=c2
# Get-Process resolves by id, deduplicates, and reports misses as
# non-terminating errors the way the reference does. Values that depend on
# the machine (handles, memory, cpu) stay out: only names and errors compare.
(Get-Process -Id 1).Id -eq 1
(Get-Process -Id 1, 1).Count
(Get-Process -Id 1).PSObject.Properties.Name -contains 'Id'
(Get-Process -Id 1).PSObject.Properties.Name -contains 'ProcessName'
(Get-Process -Id 1).PSObject.Properties.Name -contains 'SI'
(Get-Process -Id 1).PSObject.Properties.Name -contains 'Path'
(Get-Process -Id 1).PSObject.Properties.Name -contains 'Handles'
Get-Process -Id 999999
"after-id: $?"
Get-Process -Name no-such-proc-xyz
"after-name: $?"
Get-Process -Name '*no-such-proc-*'
"after-wildcard: $?"
Get-Process -Id 999999 -ErrorAction SilentlyContinue
"after-suppressed: $?"
(Get-Process -Id 1 -IncludeUserName).PSObject.Properties.Name -contains 'UserName'
(Get-Process -InputObject (Get-Process -Id 1)).Id -eq 1
Get-Process -Id 1 | Get-Process | Select-Object -ExpandProperty Id
