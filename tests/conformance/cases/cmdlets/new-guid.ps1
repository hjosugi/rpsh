# rpsh-conformance: level=c2
# New-Guid returns a version 7 Guid, or a supplied one.
New-Guid -Empty | Out-String
(New-Guid -Empty).ToString()
New-Guid -InputObject '00000000-0000-0000-0000-000000000001' | Out-String
(New-Guid -InputObject '{00000000-0000-0000-0000-00000000000A}').ToString()
(New-Guid -InputObject '00000000000000000000000000000001').Guid
(New-Guid).GetType().FullName
(New-Guid).ToString().Length
(New-Guid).ToString().Substring(14, 1)
(New-Guid).Guid.GetType().FullName
