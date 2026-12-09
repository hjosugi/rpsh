# rpsh-conformance: level=c2
# Measure-Object numeric and text statistics with properties.
$p = @([pscustomobject]@{ A = 1; B = 'x' }, [pscustomobject]@{ A = 2; B = 'abc' })
($p | Measure-Object -Property A -AllStats | ForEach-Object { $_.PSObject.Properties.Name -join ',' })
($p | Measure-Object -Property A -AllStats | ForEach-Object { "$($_.Count)|$($_.Sum)|$($_.Average)|$($_.Minimum)|$($_.Maximum)|$($_.StandardDeviation)|$($_.Property)" })
($p | Measure-Object -Property B -Word -Line -Character | ForEach-Object { "$($_.Words)|$($_.Lines)|$($_.Characters)|$($_.Property)" })
($p | Measure-Object -Property A -Sum -Average | ForEach-Object { "$($_.Count)|$($_.Sum)|$($_.Average)" })
$m = @([pscustomobject]@{ A = 1 }, [pscustomobject]@{ B = 2 }, [pscustomobject]@{ A = $null }, [pscustomobject]@{ A = '' }, [pscustomobject]@{ A = '5' })
($m | Measure-Object -Property A -AllStats | ForEach-Object { "$($_.Count)|[$($_.Sum)]|[$($_.Average)]|[$($_.Minimum)]|[$($_.Maximum)]|[$($_.StandardDeviation)]" })
($m | Measure-Object -Property A -Sum | ForEach-Object { "$($_.Count)|[$($_.Sum)]" })
$n = @([pscustomobject]@{ A = 'abc' }, [pscustomobject]@{ A = 2 })
($n | Measure-Object -Property A -AllStats | ForEach-Object { "$($_.Count)|[$($_.Sum)]|[$($_.Average)]|[$($_.Minimum)]|[$($_.Maximum)]|[$($_.StandardDeviation)]" })
($n | Measure-Object -Property A -Maximum | ForEach-Object { "[$($_.Maximum)]" })
($n | Measure-Object -Property A -Minimum | ForEach-Object { "[$($_.Minimum)]" })
$strings = @([pscustomobject]@{ A = 'c' }, [pscustomobject]@{ A = 'a' }, [pscustomobject]@{ A = 'b' })
($strings | Measure-Object -Property A -Minimum -Maximum | ForEach-Object { "$($_.Minimum)|$($_.Maximum)" })
$w = @([pscustomobject]@{ A1 = 1 }, [pscustomobject]@{ A2 = 2 }, [pscustomobject]@{ A1 = 3 })
($w | Measure-Object -Property 'A*' -Sum | ForEach-Object { "$($_.Property)|$($_.Sum)" }) -join ';'
$missing = @([pscustomobject]@{ B = 1 }) | Measure-Object -Property A -Sum
$missing.Count
$empty = @()
$empty | Measure-Object | ForEach-Object { "$($_.Count)|[$($_.Property)]" }
$empty | Measure-Object -AllStats | ForEach-Object { "$($_.Count)|[$($_.Sum)]|[$($_.Average)]|[$($_.Minimum)]|[$($_.Maximum)]|[$($_.StandardDeviation)]|[$($_.Property)]" }
("a b" | Measure-Object -Word -Line -Character | ForEach-Object { "$($_.Words)|$($_.Lines)|$($_.Characters)|[$($_.Property)]" })
