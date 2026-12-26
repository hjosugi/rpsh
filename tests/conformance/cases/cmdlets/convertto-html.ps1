# rpsh-conformance: level=c2
$rows = [pscustomobject]@{ Name = 'alpha'; Value = 1 }, [pscustomobject]@{ Name = 'beta'; Value = 2 }
$rows | ConvertTo-Html
$rows | ConvertTo-Html -Fragment
$rows | ConvertTo-Html -Property Value, Name -Fragment
$rows | ConvertTo-Html -As List
$rows | ConvertTo-Html -As List -Fragment
$rows | ConvertTo-Html -As List -Fragment -Property Name
[pscustomobject]@{ Name = "a<b>&'"; Value = "x`ny" } | ConvertTo-Html -Fragment
[pscustomobject]@{ Name = 'café'; Value = 2 } | ConvertTo-Html -Fragment
[pscustomobject]@{ A1 = 1; A2 = 2; B = 3 } | ConvertTo-Html -Property 'A*' -Fragment
@([pscustomobject]@{ A = 1; B = 2 }, [pscustomobject]@{ A = 3 }) | ConvertTo-Html -Fragment
'abc' | ConvertTo-Html -Fragment
@() | ConvertTo-Html -Fragment
@() | ConvertTo-Html
$table = $rows | ConvertTo-Html -Fragment
$table.Count
$table[0]
