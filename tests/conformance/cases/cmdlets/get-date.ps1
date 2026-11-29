# rpsh-conformance: level=c2
# Get-Date defaults to now.
(Get-Date).GetType().FullName
((Get-Date).Year -gt 2000)
((Get-Date -Format 'yyyy').Length -eq 4)
(Get-Date -Date '2024-01-02 03:04:05' -Format 'yyyy-MM-dd HH:mm:ss')
((Get-Date -Date '2024-01-02').Year)
Get-Date -Date '2024-01-02 03:04:05'
