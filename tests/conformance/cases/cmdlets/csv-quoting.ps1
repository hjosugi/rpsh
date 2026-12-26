# rpsh-conformance: level=c2
$o = [pscustomobject]@{ a = 1; b = 'x' }
$o | ConvertTo-Csv -UseQuotes AsNeeded
[pscustomobject]@{ a = 'a,b'; b = 'x y' } | ConvertTo-Csv -UseQuotes AsNeeded
[pscustomobject]@{ a = 'he said "hi"'; b = "x`ny" } | ConvertTo-Csv -UseQuotes AsNeeded
$o | ConvertTo-Csv -UseQuotes Never
[pscustomobject]@{ a = 'a,b'; b = 'x y' } | ConvertTo-Csv -UseQuotes Never
$o | ConvertTo-Csv -UseQuotes Always
$o | ConvertTo-Csv -QuoteFields a
$o | ConvertTo-Csv -QuoteFields 'A', 'B'
$o | ConvertTo-Csv -IncludeTypeInformation
$o | ConvertTo-Csv -NoHeader -IncludeTypeInformation
[pscustomobject]@{ a = 1; b = 'x' } | Export-Csv rpsh-quote.csv -UseQuotes AsNeeded
(Get-Content rpsh-quote.csv) -join ';'
[pscustomobject]@{ a = 1; b = 'x' } | Export-Csv rpsh-quote.csv
(Get-Content rpsh-quote.csv) -join ';'
[pscustomobject]@{ a = 1; b = 'x' } | Export-Csv rpsh-quote.csv -Append -IncludeTypeInformation
(Get-Content rpsh-quote.csv) -join ';'
Remove-Item rpsh-quote.csv
[pscustomobject]@{ a = 1; b = 'x' } | Export-Csv rpsh-type.csv -IncludeTypeInformation
(Get-Content rpsh-type.csv) -join ';'
Remove-Item rpsh-type.csv
