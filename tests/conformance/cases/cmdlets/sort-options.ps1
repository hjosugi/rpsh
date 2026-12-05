# rpsh-conformance: level=c2
(5, 3, 1, 4, 2 | Sort-Object -Top 2) -join ','
(5, 3, 1, 4, 2 | Sort-Object -Bottom 2) -join ','
(3, 1, 2 | Sort-Object -Descending -Top 2) -join ','
('B', 'a', 'C', 'A' | Sort-Object | ForEach-Object { "ci:$_" }) -join ','
$stable = [pscustomobject]@{ K = 1; V = 'a' }, [pscustomobject]@{ K = 1; V = 'b' }, [pscustomobject]@{ K = 0; V = 'c' }
($stable | Sort-Object K -Stable | ForEach-Object { "$($_.K)$($_.V)" }) -join ','
$unique = [pscustomobject]@{ K = 1; V = 'a' }, [pscustomobject]@{ K = 1; V = 'b' }
($unique | Sort-Object K -Unique | ForEach-Object { "$($_.K)$($_.V)" }) -join ','
Sort-Object -InputObject @(3, 1, 2) | ForEach-Object { "io:$_" }
