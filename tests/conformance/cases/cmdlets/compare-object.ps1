# rpsh-conformance: level=c2
# Compare-Object filters and table output.
Compare-Object @(1, 2, 3) @(2, 3, 4) -IncludeEqual | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @(1, 2, 3) @(2, 3, 4) -ExcludeDifferent | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @(1, 2, 3) @(1, 2) -ExcludeDifferent -IncludeEqual | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @('a', 'b') @('A', 'c') -CaseSensitive | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @(1, 2, 3) @(2, 3, 4) | Out-String
Compare-Object -ReferenceObject @(1, 2) -DifferenceObject @(2, 3) | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @(1, 2, 3) @(2, 3, 4) -PassThru | ForEach-Object { "$_$($_.SideIndicator)" }
Compare-Object @(1, 2, 3) @(2, 3, 4) -PassThru -IncludeEqual | ForEach-Object { "$_$($_.SideIndicator)" }
