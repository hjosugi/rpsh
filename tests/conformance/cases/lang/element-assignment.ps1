# rpsh-conformance: level=c1
# Array and dictionary elements can be assigned and updated in place.
$a = 1, 2, 3
$a[0] = 9; $a[-1] = 7; "$a"
$a[1] += 5; $a[2] *= 3; $a[0] -= 1; "$a"
$a[0]++; ++$a[1]; $a[2]--; "$a"
$i = 1; $a[$i] = 0; "$a"
foreach ($i in 0..2) { $a[$i] = $a[$i] * 2 }; "$a"
for ($i = 0; $i -lt $a.Count; $i++) { $a[$i] += $i }; "$a"
$s = 'a b' -split ' '; $s[0] = 'z'; "$s"
$t = [string[]]('a', 'b'); $t[0] = 5; "$($t[0].GetType().Name) $t"
try { $a[5] = 1 } catch { $_.FullyQualifiedErrorId; $_.Exception.Message }
$h = @{ n = 0 }
$h.n++; $h.n += 2; $h['n'] += 3; $h['m'] += 1; $h.z--
"$($h.n) $($h.m) $($h.z)"
$counts = @{}
foreach ($word in 'a', 'b', 'a', 'a') { $counts[$word]++ }
"$($counts.a) $($counts.b)"
$o = [pscustomobject]@{ total = 1; text = 'x' }
$o.total += 4; $o.text += 'y'; "$($o.total) $($o.text)"
