# rpsh-conformance: level=c1
# Class methods, properties, overloads, casts to a base class and -is.
function show($e) { "$($e.FullyQualifiedErrorId) | $($e.CategoryInfo) | $($e.Exception.GetType().Name) | $($e.Exception.Message)" }
class A {
    [int]$N = 1
    [string]$S
    [void] V() { "leak"; 1 }
    [int] I() { "leak"; Write-Output 2; return '3' }
    [string] ToString() { return "A($($this.N))" }
    [object] M($x) { return $x }
}
$a = [A]::new()
$r = $a.V(); "v=[$r]"
$r = $a.I(); "i=$r $($r.GetType().Name)"
"$a"; $a.ToString(); $a -join ','
$a.N = '5'; "$($a.N) $($a.N.GetType().Name)"
try { $a.N = 'abc' } catch { show $_ }
try { $a.zz = 1 } catch { show $_ }
$a.S = 42; "$($a.S.GetType().Name)"; "[$($a.zz)]"
try { $a.M() } catch { show $_ }
try { $a.M(1,2) } catch { show $_ }
try { $a.Nope() } catch { show $_ }
class B {
    [string] F([int]$x) { return "int $x" }
    [string] F([string]$x) { return "str $x" }
}
$b = [B]::new(); $b.F(1); $b.F('a'); $b.F('2')
class C {
    [int]$v
    C() {}
    C([int]$v) { $this.v = $v }
    static [C] Make() { return [C]::new(9) }
}
[C]::new().v; [C]::new(3).v; [C]::Make().v; [C]::new('4').v
try { [C]::new(1,2) } catch { show $_ }
class D : A {
    [string] ToString() { return "D:" + ([A]$this).N }
    [object] M($x) { return "D" + ([A]$this).M($x) }
}
$d = [D]::new(); "$d"; $d.M(7); $d -is [A]; $d -is [D]; $a -is [D]; $d.GetType().Name; $d.GetType().BaseType.Name
[string[]]$l = 'x'; $l -is [array]; $l -is [System.Collections.IEnumerable]
1 -is [System.ValueType]; 1 -is [object]; 'a' -is [System.IComparable]; 1.5 -is [System.IFormattable]; @{} -is [System.Collections.IDictionary]; @(1) -is [System.Collections.IList]; $a -is [object]; 1 -is [System.Int32]; 1 -is [long]
$o = [pscustomobject]@{a=1}; try { $o.zz = 1 } catch { show $_ }; $o.a = 2; $o.a
class E {
    [int] Get() { if ($true) { return 1 }; return 2 }
    [void] None() { return }
}
[E]::new().Get()
try { [E]::new().None() } catch { show $_ }
