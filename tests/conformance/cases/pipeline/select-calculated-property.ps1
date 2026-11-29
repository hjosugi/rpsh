# rpsh-conformance: level=c2
1, 2 | Select-Object @{Name = 'Double'; Expression = { $_ * 2 }} | ForEach-Object { $_.Double }
1, 2 | Select-Object -Property @{Name = 'Double'; Expression = { $_ * 2 }}, @{Name = 'Same'; Expression = { $_ }} | ForEach-Object { "$($_.Double):$($_.Same)" }
[pscustomobject]@{ A = 1; B = 2 } | Select-Object @{Name = 'X'; Expression = { $_.A + $_.B }} | ForEach-Object { $_.X }
(1 | Select-Object @{n = 'X'; e = {1, 2}}).X -join ','
((1 | Select-Object @{n = 'X'; e = {1, 2}}).X.GetType().FullName)
(1 | Select-Object @{n = 'X'; e = {}}).X -eq $null
1 | Select-Object @{n = 'X'; e = {$_}}, Y | ForEach-Object { "[$($_.X)][$($_.Y)]" }
