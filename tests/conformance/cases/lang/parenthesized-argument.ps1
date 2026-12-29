# rpsh-conformance: level=c1
# A parenthesized command among the arguments keeps its own parameters.
Write-Output (Split-Path a/b.txt -Leaf)
function g($x, $y) { "$x|$y" }
function wrap($v) { $v }
wrap (g x -y 2)
g (Join-Path -Path a -ChildPath b) z
Write-Output (Write-Output -InputObject 3)
function f ($p, $q) { "$p-$q" }
f 1 (f -p 2 -q 3)
filter tag ($z) { "$_+$z" }
1 | tag (tag -z 0)
class C {
    [int] $N
    C ($n) { $this.N = $n }
    [string] Show ($pre) { return (wrap (g $pre -y $this.N)) }
}
[C]::new(5).Show('v')
if ($true) { wrap (g if -y branch) }
wrap (1 + 2)
