# rpsh-conformance: level=c2
# Group-Object input objects and string hashtable keys.
$one = Group-Object -InputObject @('x', 'y')
"io:$($one.Name):$($one.Count)"
$hash = 'a', 'A', 'b' | Group-Object -AsHashtable -AsString
"as:$($hash['a'].Count):$($hash['b'][0])"
$typed = 1, '1', 2 | Group-Object -AsHashtable -AsString
"keys=$(($typed.Keys | Sort-Object) -join ','):$($typed['1'].Count)"
