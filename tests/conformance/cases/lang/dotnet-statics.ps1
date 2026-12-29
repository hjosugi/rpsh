# rpsh-conformance: level=c1
# Math, Convert, Parse, Random, Version and the TimeSpan and DateTime
# constructors bind by argument type and raise the .NET range errors.
function t($label, $block) {
    try { "$label " + ((& $block | ForEach-Object { "[$_ $($_.GetType().Name)]" }) -join '') }
    catch { "$label ! $($_.FullyQualifiedErrorId): $($_.Exception.Message)" }
}
t max-first { [Math]::Max(1, 2.5); [Math]::Max(2.5, 1) }
t max-cast { [Math]::Max(1, [long]5000000000); [Math]::Max([long]1, 2.5); [Math]::Max([byte]1, 2) }
t max-overflow { [Math]::Max([byte]1, 300) }
t abs { [Math]::Abs(-3); [Math]::Abs('-4') }
t abs-min { [Math]::Abs([int]::MinValue) }
t round { [Math]::Round(2.675, 2); [Math]::Round(2.345, 2); [Math]::Round(0.125, 2) }
t round-mode { [Math]::Round(2.5, [MidpointRounding]::AwayFromZero); [Math]::Round(2.5, 0, 'AwayFromZero'); [Math]::Round(-1.25, 1, 'ToNegativeInfinity') }
t clamp { [Math]::Clamp(5, 1, 3); [Math]::Clamp(5, 3, 1) }
t to-int { [Convert]::ToInt32($true); [Convert]::ToInt32(2.5); [Convert]::ToInt32('ffffffff', 16) }
t to-int-text { [Convert]::ToInt32('0x10') }
t to-radix { [Convert]::ToString(-1, 16); [Convert]::ToString(5, 2) }
t radix-base { [Convert]::ToString(5, 3) }
t to-bool { [Convert]::ToBoolean('yes') }
t parse { [int]::Parse(' -12 '); [long]::Parse('12345678901'); [bool]::Parse(' false '); [int]::Parse('ff', 'HexNumber') }
t parse-hex { [int]::Parse('0x10') }
t parse-range { [int]::Parse('99999999999') }
t parse-double { [double]::Parse('1,234.5') }
t random { $r = [Random]::new(42); $r.Next(); $r.Next(); $r.Next(5, 10); $r.Next(100); $r.NextDouble() }
t random-wide { $r = [System.Random]::new(-7); $r.Next(); $r.Next([int]::MinValue, [int]::MaxValue) }
t random-bound { ([Random]::new(1)).Next(5, 1) }
t random-unseeded { [Random]::new().Next() -eq [Random]::new().Next() }
t date { [datetime]::new(2024, 2, 29).ToString('yyyy-MM-dd') }
t date-range { [datetime]::new(2026, 2, 29) }
t span { [timespan]::new(1, 2, 3).ToString(); [timespan]::new(36000000000).ToString(); [timespan]::new(1, 2, 3, 4, 5).ToString() }
t span-text { "$([timespan]::FromSeconds(90))" }
t span-overflow { [timespan]::FromDays(1e20) }
t version-order { [version]'1.2.3' -lt [version]'1.10'; [version]'1.10' -gt '1.9'; [version]'1.2' -eq [version]'1.2.0' }
t version-sort { '1.10', '1.2', '1.9' | ForEach-Object { [version]$_ } | Sort-Object | ForEach-Object { "$_" } }
t version-bad { [version]'abc' }
t version-parse { [version]::Parse('1') }
t version-new { [version]::new(1, 2).ToString(); (New-Object Version 1, 2).ToString(); $null -eq ('x' -as [version]) }
t version-compare { ([version]'1.2').CompareTo([version]'1.3'); [version]'1.2' -eq 'x' }
t version-against-text { [version]'1.2' -gt 'x' }
