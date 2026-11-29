# rpsh-conformance: level=c2
# Get-Verb returns the approved verbs in group and verb order.
(Get-Verb | Measure-Object).Count
(Get-Verb Add).GetType().FullName
(Get-Verb Add).Verb
(Get-Verb Add).AliasPrefix
(Get-Verb Add).Group
(Get-Verb Add).Description
Get-Verb Add | Out-String
Get-Verb Add, Clear | Out-String
Get-Verb Add | Format-List | Out-String
(Get-Verb -Group Security | Select-Object -Property Verb).Verb -join ','
(Get-Verb -Verb 'A*').Verb -join ','
(Get-Verb -Group Common, Data | Measure-Object).Count
Get-Verb Add, Clear | Select-Object -ExpandProperty Verb
(Get-Verb -Verb Add -Group Security | Measure-Object).Count
("Common" | Get-Verb | Measure-Object).Count
