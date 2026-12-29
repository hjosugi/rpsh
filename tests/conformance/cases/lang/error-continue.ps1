# rpsh-conformance: level=c1
# A statement error is shown and the next statement runs.
1/0; "after $?"
function f { 1/0; "in $?" }
f; "out $?"
$x = 5; $x = 1/0; "$x"
foreach ($i in 1..2) { 1/0; "i$i" }
[int]"x"; "after"
$( 1/0; "x" )
@( 1/0; "x" ).Count
"r=$(1/0)"
function g { 1/0; "in-g" }
try { g; "after-g" } catch { "caught" }
try { 1/0; "x" } finally { "fin" }
& { 1/0; "in" }
1..2 | ForEach-Object { 1/0; "x$_" }
nosuchcmd-xyz; "after $?"
$null.Foo(); "after"
(Get-Item ./nothing-here); "after"
$ErrorActionPreference = 'SilentlyContinue'; 1/0; "silent $($Error.Count -gt 0)"
$ErrorActionPreference = 'Continue'
function t { trap { "trapped" }
  throw "oops"
  "resumed" }
t
trap { "top"; continue }
1/0
"end"
