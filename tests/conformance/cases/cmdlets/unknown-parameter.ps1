# rpsh-conformance: level=c1
# A parameter a cmdlet does not have is an error, not ignored, and the
# capturing common parameters work on any cmdlet.
try { 1 | Select-Object -Bogus } catch { $_.FullyQualifiedErrorId; $_.Exception.Message }
try { Get-Item . -Bogus } catch { $_.CategoryInfo.ToString() }
1, 2, 3 | Where-Object { $_ -gt 1 } -OutVariable kept | Out-Null
"$kept"
1, 2 | ForEach-Object { $_ * 10 } -OutVariable '+kept' | Out-Null
"$kept"
$null = Get-Item nope -ErrorAction SilentlyContinue -ErrorVariable seen
$seen.Count
1, 2, 3 | Select-Object -Fir 2
1, 2, 3 | Select-Object -Wait -First 1
