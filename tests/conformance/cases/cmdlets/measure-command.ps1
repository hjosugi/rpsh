# rpsh-conformance: level=c2
# Measure-Command runs its expression and returns a TimeSpan.
(Measure-Command { 1 }).GetType().FullName
(Measure-Command { 1 }).Ticks -ge 0
$i = 0; Measure-Command { $i++ } | Out-Null; $i
$i = 0; 1, 2 | Measure-Command { $i += $_ } | Out-Null; $i
$i = 0; Measure-Command -Expression { $i++ } | Out-Null; $i
$i = 0; Measure-Command -InputObject 5 -Expression { $i += $_ } | Out-Null; $i
$i = 0; Measure-Command -InputObject 5 { $i += $_ } | Out-Null; $i
