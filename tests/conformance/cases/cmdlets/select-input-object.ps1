# rpsh-conformance: level=c2
$all = Select-Object -InputObject @(1, 2, 3)
"$($all.Count):$($all.GetType().Name)"
(Select-Object -InputObject @(1, 2, 3) -First 2).Count
(Select-Object -InputObject 'abc' -ExpandProperty Length)
