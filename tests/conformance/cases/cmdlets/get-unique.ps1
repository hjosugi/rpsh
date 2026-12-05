# rpsh-conformance: level=c2
# Get-Unique compares each item with its predecessor.
'a', 'A', 'a', 'b' | Get-Unique | ForEach-Object { "default:$_" }
'a', 'A', 'a', 'b' | Get-Unique -CaseInsensitive | ForEach-Object { "ci:$_" }
1, 'a', 2, 'b', 1.5 | Get-Unique -OnType | ForEach-Object { "type:$($_):$($_.GetType().Name)" }
1, 2, 'a', 3 | Get-Unique -OnType | ForEach-Object { "again:$($_):$($_.GetType().Name)" }
1, '1', 2 | Get-Unique -AsString | ForEach-Object { "as:$($_):$($_.GetType().Name)" }
Get-Unique -InputObject @('a', 'A', 'a') | ForEach-Object { "input:$(($_ -join ','))" }
