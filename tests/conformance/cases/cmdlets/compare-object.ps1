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
Compare-Object @(1, 2, 3, 4, 5) @(2, 9, 3, 4, 5) -IncludeEqual -SyncWindow 0 | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @(1, 2, 3, 4, 5) @(2, 9, 3, 4, 5) -IncludeEqual -SyncWindow 1 | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
$a = @([pscustomobject]@{ Name = 'a'; Id = 1 }, [pscustomobject]@{ Name = 'b'; Id = 2 })
$b = @([pscustomobject]@{ Name = 'A'; Id = 1 }, [pscustomobject]@{ Name = 'c'; Id = 3 })
Compare-Object $a $b -Property Name -PassThru | ForEach-Object { "$($_.Name)$($_.Id)$($_.SideIndicator)" }
Compare-Object @(1, 2) @(1, 2, 3) -ExcludeDifferent -IncludeEqual:$false | Measure-Object | ForEach-Object { $_.Count }
Compare-Object @('b', 'a') @('A') -IncludeEqual | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @('a') @('b', 'A') -IncludeEqual | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @('i') @('I') -IncludeEqual -Culture tr-TR | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @('i') @('I') -IncludeEqual -Culture en-US | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @('i') @('I') -IncludeEqual -CaseSensitive -Culture tr-TR | ForEach-Object { "$($_.InputObject)$($_.SideIndicator)" }
Compare-Object @([pscustomobject]@{ Name = 'a'; Id = $null }) @([pscustomobject]@{ Name = 'a' }) -Property Name, Id -IncludeEqual | ForEach-Object { "$($_.Name)|$($_.Id)|$($_.SideIndicator)" }
Compare-Object @([pscustomobject]@{ Id = $null }) @([pscustomobject]@{}) -Property Id -IncludeEqual | ForEach-Object { "[$($_.Id)]|$($_.SideIndicator)" }
Compare-Object @([pscustomobject]@{ Name = 'a' }) @([pscustomobject]@{ Name = 'a' }) -Property Name, Id -IncludeEqual | ForEach-Object { "$($_.Name)|$($_.Id)|$($_.SideIndicator)" }
Compare-Object @([pscustomobject]@{ N = $null }) @([pscustomobject]@{ N = '' }) -Property N -IncludeEqual | ForEach-Object { "[$($_.N)]|$($_.SideIndicator)" }
