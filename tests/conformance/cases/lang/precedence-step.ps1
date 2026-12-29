# rpsh-conformance: level=c1
# `..` binds tighter than `-f`, which binds tighter than `*`, and the step of
# a `for` writes nothing.
'{0}' -f 2 * 3
'{0}-{1}' -f 1, 2 + 'z'
2 * 3
$r = 1..3; "$r"
"$(1 + 2 -join ',')"
for ($i = 0; $i -lt 2; $i++, $i) { $i }
for ($i = 0; $i -lt 3; $i = $i + 2) { $i }
'1' -as [int]
'x' -as [int]
'12' -as [double]
