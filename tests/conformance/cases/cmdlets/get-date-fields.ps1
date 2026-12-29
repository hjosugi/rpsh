# rpsh-conformance: level=c1
# -Year, -Month, -Day, -Hour, -Minute and -Second replace parts of a date.
(Get-Date -Year 2000 -Month 1 -Day 2 -Hour 3 -Minute 4 -Second 5).Year
$d = Get-Date -Date '2024-01-31 10:20:30' -Month 2
"$($d.Year) $($d.Month) $($d.Day) $($d.Hour):$($d.Minute)"
$d = Get-Date -Date '2023-04-10' -Day 31
"$($d.Month) $($d.Day)"
$d = Get-Date -Date '2024-02-29' -Year 2023
"$($d.Month) $($d.Day)"
Get-Date -Year 1999 -Month 12 -Day 31 -Hour 23 -Minute 59 -Second 58 -Format 'yyyy-MM-dd HH:mm:ss'
