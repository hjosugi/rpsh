# rpsh-conformance: level=c2
# ExcludeProperty removes properties from the projection.
$o = [pscustomobject]@{ A = 1; B = 2; C = 3 }
($o | Select-Object -Property * -ExcludeProperty B | ForEach-Object { $_.psobject.Properties.Name }) -join ','
($o | Select-Object -ExcludeProperty B | ForEach-Object { $_.psobject.Properties.Name }) -join ','
($o | Select-Object -Property A, B -ExcludeProperty B | ForEach-Object { $_.psobject.Properties.Name }) -join ','
([pscustomobject]@{ A = 1; Ab = 2; B = 3 } | Select-Object -Property * -ExcludeProperty 'A*' | ForEach-Object { $_.psobject.Properties.Name }) -join ','
('a', 'A', 'b' | Select-Object -Unique -CaseInsensitive) -join ','
('a', 'A', 'b' | Select-Object -Unique) -join ','
($o | Select-Object A, B, C -ExcludeProperty C | ForEach-Object { "$($_.A)$($_.B)" })
