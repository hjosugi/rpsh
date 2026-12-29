# rpsh-conformance: level=c1
# New-TimeSpan's endpoints by position, and a TimeSpan as a string.
(New-TimeSpan '2000-01-01' '2000-01-02').TotalHours
(New-TimeSpan -Start '2000-01-02' '2000-01-01').TotalHours
"$(New-TimeSpan -Seconds 90)"
"$(New-TimeSpan -Days 2 -Milliseconds 5)"
"$(New-TimeSpan -Hours -1)"
"$([timespan]::Zero)"
$x = @{ t = (New-TimeSpan -Minutes 1) }
"$($x.t)"
New-TimeSpan -Seconds 3661
