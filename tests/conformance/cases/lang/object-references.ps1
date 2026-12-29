# rpsh-conformance: level=c1
# Hashtables, custom objects and class instances are references: a write
# through one name is seen through every other.
$h = @{a = 1; n = @{m = 1}}
$g = $h
$g.a = 2
$g['b'] = 3
"$($h.a) $($h.b) $($h.Count) $($g -eq $h)"
& { $h.a = 4 }
$h.a
function set($t) { $t.a = 5 }
set $h
$g.a
$h.n.m += 1
$g.n.m
$h.a++
"$($g.a)"
$list = @([pscustomobject]@{v = 0}, [pscustomobject]@{v = 0})
foreach ($item in $list) { $item.v = 1 }
"$($list[0].v)$($list[1].v)"
$list | ForEach-Object { $_.v += 1 }
"$($list[0].v)$($list[1].v)"
$script:state = @{total = 0}
function add { $script:state.total += 1 }
add; add
$state.total
$seen = @{count = 0}
$closure = { $seen.count += 1 }.GetNewClosure()
& $closure
$seen.count
$o = [pscustomobject]@{a = 1}
$p = $o
$p.a = 2
$q = [pscustomobject]$o
$q.a += 1
$o.a
$o | Add-Member -NotePropertyName extra -NotePropertyValue 7
$p.extra
$t = @{a = 1}
$u = [pscustomobject]$t
$t.a = 9
"$($u.a) $($t.a)"
$v = [hashtable]$t
$v.a = 10
$t.a

# Clone, Add, Remove and Clear.
$c = $h.Clone()
$c.a = 100
$c.n.m = 50
"$($h.a) $($c.a) $($h.n.m) $($c -eq $h)"
$x = @{a = 1}
$y = $x
$x.Add('b', 2)
"$($y.Count) $($y.b)"
try { $x.Add('A', 3) } catch { $_.Exception.Message; $_.FullyQualifiedErrorId; $_.Exception.GetType().FullName }
$y.Remove('A'); $y.Remove('zz')
"$($x.Count) $($x.ContainsKey('a'))"
$y.Clear()
$x.Count
$ordered = [ordered]@{x = 1}
$alias = $ordered
$alias.Add('y', 2)
"$($ordered.Keys)"
$alias.Remove('x')
"$($ordered.Keys)"

# A class method changes its own instance.
class Counter {
    $Value
    Counter() { $this.Value = 0 }
    [void] Add($n) { $this.Value += $n }
    [void] Inc() { $this.Value++ }
}
$counter = [Counter]::new()
$same = $counter
$counter.Add(5)
$counter.Inc()
"$($counter.Value) $($same.Value)"

# An object may hold itself.
$self = @{a = 1}
$self.me = $self
"$self $($self.me.me.a) $($self.Count)"
$node = [pscustomobject]@{a = 1; me = $null; list = $null; table = @{}}
$node.me = $node
$node.list = @($node)
"$node"
$node.me.me.a
$other = [pscustomobject]@{a = 1}
"$($node -eq $node) $($node -eq $other)"

# A write reaches as deep as the path goes.
$deep = @{a = @{b = 1}}
$deep['a']['b'] = 2
$deep.a.b
$items = @(@{a = @{b = 0}})
$items[0].a.b = 3
$items[0].a.b
function deeper { $script:deep.a.b += 1 }
deeper
$deep.a.b
$outer = [pscustomobject]@{inner = [pscustomobject]@{n = 1}}
$inner = $outer.inner
$outer.inner.n++
"$($inner.n)"
$PSVersionTable.added = 1
$PSVersionTable.added
