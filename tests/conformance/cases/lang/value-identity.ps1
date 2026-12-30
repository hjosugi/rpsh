# rpsh-conformance: level=c2
# Share references across method calls, casts and array elements.
class Reading {
    [int]$N
    [void] Inc() { $this.N++ }
    [int] Get() { return $this.N }
}
$r = [Reading]::new()
$r.N = '7'
$alias = $r
$alias.Inc()
$r.Get()
$h = [ordered]@{a=1; b=2}
$k = $h
$k['a'] += 3
$h.Keys -join ','
$h.a
$o = [pscustomobject]@{n=3}
Add-Member -InputObject $o -NotePropertyName Label -NotePropertyValue 'abc'
$o.Label
$d = 'Label'
$o.$d
([pscustomobject].FullName)
([ordered].FullName)
