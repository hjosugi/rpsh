# rpsh-conformance: level=c1
# `$null`, booleans and characters in arithmetic and comparison.
function t($v) { if ($null -eq $v) { 'null' } elseif ($v -is [array]) { "arr[$($v.Count)]:$($v -join ',')" } else { "$($v.GetType().Name):$v" } }
function e([scriptblock]$b) { try { t (& $b) } catch { "$($_.FullyQualifiedErrorId) | $($_.Exception.Message)" } }
e { $null * 'a' }; e { 'a' * $null }; e { $null * @(1,2) }; e { @(1,2) * $null }; e { $null / 0 }; e { $null * 'x' }; e { $null - '3' }; e { $null + @() }; e { $null % '5' }
e { '3' * $true }; e { 'ab' * '2' }; e { 'ab' * 'x' }; e { 'ab' * 2.6 }; e { 'ab' * $false }; e { '3' - '1.5' }; e { '10' / '4' }; e { @(1) * '2' }
e { $true * 3 }; e { $true - 1 }; e { $true / 1 }; e { $true % 1 }; e { $true + $true }; e { [char]'a' * 2 }; e { [char]'a' - 1 }; e { 1 - [char]'a' }
e { $null -gt -1 }; e { $null -ge $null }; e { $null -le $null }; e { $null -lt [int]::MinValue }; e { $null -gt 'a' }; e { 0 -ge $null }; e { -1 -gt $null }; e { '' -gt $null }; e { $null -eq '' }; e { '' -eq $null }; e { $null -ne 0 }; e { $null -like '*' }; e { $null -lt $true }
e { @($null, 1) -eq $null }; e { @(-1, 0, 1) -gt $null }
e { 2 * [char]'a' }; e { 1 + [char]'a' }; e { [char]'a' + 1 }; e { 2 * $true }; e { $true * $true }; e { [char]'a' / 2 }; e { [char]'a' % 2 }; e { 2.5 + $true }; e { '2' * $null }; e { '2' + $null }; e { $null + '2' }; e { 2 + $null }; e { $null + $true }; e { $true + 'a' }; e { 1 + 'a' }; e { 1 - 'x' }
e { $true * 3 }; e { 10 -gt $true }; e { [char]'a' -eq 97 }; e { 97 -eq [char]'a' }; e { $null -lt -1.5 }; e { $null -lt [long]-1 }
t ($null * 5); t ($null * $null); t ($null / 2); t ($null - 3); t ($null + 3); t ($null % 2)
$a = 1,2,3; t ($a[1..5] -join ','); t ($a[5]); t (($a[3,4]).Count); t ($a[-4]); t ($a[0,5,1] -join ',')
e { $true -eq 5 }; e { $false -eq 0 }; e { $true -gt 0 }; e { $true -lt 2 }; e { 5 -eq $true }; e { 1 -eq $true }; e { 'True' -eq $true }; e { $true -eq 'false' }; e { $false -eq '' }; e { [char]'a' -eq 'a' }; e { 'a' -eq [char]'a' }; e { [char]'a' -lt 98 }; e { [char]'a' -eq 'A' }; e { [char]'a' -ceq 'A' }; e { 98 -gt [char]'a' }; e { [char]'b' -gt [char]'a' }; e { $true -eq $null }; e { 2.5 -gt $true }; e { $true -ne 2 }; e { (1,2,0) -eq $true }; e { (1,2,0) -eq $false }
