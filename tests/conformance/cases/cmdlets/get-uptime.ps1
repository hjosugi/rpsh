# rpsh-conformance: level=c2
# Get-Uptime reports whole seconds since boot.
(Get-Uptime).GetType().FullName
((Get-Uptime).Ticks -gt 0)
((Get-Uptime).Ticks % 10000000 -eq 0)
(Get-Uptime -Since).GetType().FullName
((Get-Uptime -Since).Year -gt 2000)
(Get-Uptime).ToString().Contains(':')
((Get-Uptime).Days -ge 0)
((Get-Uptime).Hours -ge 0)
