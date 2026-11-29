# rpsh-conformance: level=c2
# Select-Object binds positional property names, including wildcards.
$o = [pscustomobject]@{ A = 1; B = 2; C = 3 }
($o | Select-Object A, B | ForEach-Object { $_.psobject.Properties.Name }) -join ','
($o | Select-Object A | ForEach-Object { $_.psobject.Properties.Name }) -join ','
($o | Select-Object 'A*' | ForEach-Object { $_.psobject.Properties.Name }) -join ','
