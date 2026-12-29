# rpsh-conformance: level=c1
# $( ) holds statements, and a statement's output can be assigned.
$x = if ($true) { 5 }
$x
$x = if ($false) { 5 }
else { 6 }
"$x"
$x = if ($false) { 1 }
"[$x]"
$y = switch (2) {
    1 { 'one' }
    2 { 'two'; 'more' }
}
"$($y.Count) $y"
$z = foreach ($i in 1..3) { $i * 2 }
"$z / $($z.GetType().Name)"
$w = while ($false) { }
"[$w]"
$t = try { throw 'x' } catch { "caught $_" }
$t
$d = do { 'once' } while ($false)
$d
$n = for ($i = 0; $i -lt 3; $i++) { $i }
"$n"
$s = $(1; 2)
"$s"
"[$($())]"
$v = $($a = 5; $a); $v
$(,@(1,2)).Count
$(@(1)).GetType().Name
"n=$($a = 1; $b = 2; $a + $b)"
$($unused = 1)
"$( Write-Output a; Write-Output b )"
$x += if ($true) { 1 }; $x
$o = [pscustomobject]@{ a = 1 }
$o.a = if ($true) { 9 }; $o.a
$h = @{ k = if ($true) { 1 } else { 2 }; j = foreach ($i in 1,2) { $i } }
"$($h.k) $($h.j)"
function f { return $(if ($true) { 'r' }) }; f
