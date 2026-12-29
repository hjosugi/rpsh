# rpsh-conformance: level=c1
# `break` in a function leaves the caller's loop, `return` writes before
# `finally`, and a silent preference goes on past `throw`.
function fb { break }; foreach ($i in 1..3) { $i; fb; 'no' }; 'end'
function fc { continue }; foreach ($i in 1..3) { $i; fc; 'no' }; 'end2'
foreach ($i in 1..3) { $i; & { break }; 'no' }; 'end3'
switch ($null) { $null { 'n' } default { 'd' } }
switch (@()) { default { 'never' } }
'end4'
function fc2 { if ($true) { continue } }
foreach ($i in 1..2) { "j$i"; fc2; "after$i" }
function outer { foreach ($k in 1..2) { fc2; "o$k" } 'ret' }
outer
function fb { 'out'; break }
foreach ($i in 1..2) { "k$i"; fb; "no$i" } 'end5'
function f { try { return 1 } finally { 'fin' } }; f
function g { try { 'a'; return 2 } finally { 'fin2' } }; g
foreach ($i in 1..2) { try { "i$i"; continue } finally { 'f3' } }
$x = & { try { return 5 } finally { 6 } }; "$x"
$ErrorActionPreference = 'SilentlyContinue'
throw 'a'
'after throw'
function t { throw 'in fn'; 'after in fn' }
t
'end'
