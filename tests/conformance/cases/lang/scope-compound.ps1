# rpsh-conformance: level=c1
# Compound assignment starts from the current scope.
$c = 10; function f { $c += 5; $c }; f; $c
function g { $c++; $c }; g; $c
function h { $c = $c + 1; $c }; h
$s = 'x'; function k { $s += 'y'; $s }; k
$a = 1, 2; function m { $a += 3; "$a" }; m; "$a"
$h = 100; & { $h -= 1; $h }; $h
. { $c += 1 }; $c
