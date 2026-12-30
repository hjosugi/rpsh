# rpsh-conformance: level=c2
# Cross the index threshold, then mix updates through aliases and methods.
foreach ($t in @{}, [ordered]@{}) {
    for ($i=0; $i -lt 120; $i++) { $t["key$i"] = $i }
    $alias = $t
    $alias['KEY92'] += 2
    $t['key92']
    $t.Remove('key1')
    $t['Key92']
    $t.Add('k', 90)
    $alias['K']
    $null -eq $alias['key1']
    $alias.Count
    $alias.Clear()
    $t.Count
}
