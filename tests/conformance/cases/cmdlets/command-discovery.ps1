# rpsh-conformance: level=c2
# Implemented built-in cmdlets are discoverable through Get-Command.
(Get-Command Compare-Object).CommandType
(Get-Command Tee-Object).Name
(Get-Command Get-Member).CommandType
(Get-Command Join-String).Name
(Get-Command Select-String).Name
(Get-Command Get-FileHash).Name
(Get-Command -CommandType Cmdlet | ForEach-Object Name) -contains 'Tee-Object'
