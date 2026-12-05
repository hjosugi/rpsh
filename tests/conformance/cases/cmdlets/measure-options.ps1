# rpsh-conformance: level=c2
# Measure-Object aggregate and text options.
$stats = 1, 2, 3, 4 | Measure-Object -AllStats
"$($stats.Count)|$($stats.Sum)|$($stats.Average)|$($stats.Minimum)|$($stats.Maximum)|$([math]::Round($stats.StandardDeviation, 4))"
$text = 'one two', ' three ' | Measure-Object -Word -Character -Line
"$($text.Words)|$($text.Lines)|$($text.Characters)"
$compact = 'one two', ' three ' | Measure-Object -Word -Character -Line -IgnoreWhiteSpace
"$($compact.Words)|$($compact.Lines)|$($compact.Characters)"
$single = Measure-Object -InputObject 5 -Sum
"$($single.Count)|$($single.Sum)"
