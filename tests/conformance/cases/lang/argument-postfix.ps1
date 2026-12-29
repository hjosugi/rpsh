# rpsh-conformance: level=c1
# A parameter still parses after an indexed or dotted argument expression.
function f($Id, $Count) { "$Id|$Count|$args" }
function g { [pscustomobject]@{ Id = 7 }; [pscustomobject]@{ Id = 8 } }
$a = 1, 2, 3
$o = @{ Id = 5 }, 1
f -Id ($a)[2] -Count 2
f -Id ($a)[2].ToString() -Count 2
f -Id ($o)[0].Id -Count 2
f -Id (g)[1].Id -Count 2
f -Id (g).Id -Count 2
f -Id @(4, 5)[1] -Count 2
f -Id $(4, 5)[1] -Count 2
f -Id ($a)[0] -Count:3
f ($a)[1] -Count 2
