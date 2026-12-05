# rpsh-conformance: level=c2
('a', 'b', 'c' | Join-String -Separator ',')
([pscustomobject]@{ Name = 'x' }, [pscustomobject]@{ Name = 'y' } | Join-String -Property Name -Separator '+')
'a', 'b' | Join-String -Separator ',' -DoubleQuote
'a', 'b' | Join-String -Separator ',' -SingleQuote
'1', '2' | Join-String -Separator ',' -OutputPrefix '[' -OutputSuffix ']'
'a', 'b' | Join-String -FormatString '<{0}>' -Separator ','
# InputObject supplies the values when the pipeline is empty.
Join-String -InputObject 1, 2, 3
Join-String -InputObject 1, 2, 3 -Separator ','
Join-String -InputObject 1, 2 -OutputPrefix '[' -OutputSuffix ']'
Join-String -InputObject (1, 2), (3, 4)
([pscustomobject]@{ Name = 'x' }, [pscustomobject]@{ Name = 'y' } | Join-String -Property { $_.Name } -Separator '+')
([pscustomobject]@{ Name = 'x'; N = 1 }, [pscustomobject]@{ Name = 'y'; N = 2 } | Join-String -Property { "$($_.Name)$($_.N)" } -Separator ',')
'a', 'b' | Join-String -UseCulture -Separator ';'
