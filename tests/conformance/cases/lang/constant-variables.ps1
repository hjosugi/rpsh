# rpsh-conformance: level=c1
# Constants and read-only variables cannot be written.
function show($e) { "$($e.FullyQualifiedErrorId) | $($e.CategoryInfo) | $($e.Exception.GetType().Name) | $($e.Exception.Message)" }
try { $pid = 1 } catch { show $_ }
try { $HOME += 'x' } catch { show $_ }
function f { $PID = 2 }; try { f } catch { show $_ }
try { $global:true = 1 } catch { show $_ }
try { foreach ($false in 1,2) {} } catch { show $_ }
Set-Variable c -Value 1 -Option Constant
New-Variable r -Value 1 -Option ReadOnly
try { $C = 2 } catch { show $_ }
try { $r++ } catch { show $_ }
Set-Variable c 3; "after c=$c"
try { Set-Variable r 3 -ErrorAction Stop } catch { show $_ }
Set-Variable r 4 -Force; "r=$r"
try { $r = 5 } catch { show $_ }
try { Remove-Variable r -ErrorAction Stop } catch { show $_ }
try { Remove-Variable c -Force -ErrorAction Stop } catch { show $_ }
try { Clear-Variable c -ErrorAction Stop } catch { show $_ }
Remove-Variable r -Force; "r=[$r]"
(Get-Variable c).Options.ToString()
New-Variable x -Value 1
try { New-Variable x -Value 2 -ErrorAction Stop } catch { show $_ }
"x=$x"
New-Variable x -Value 3 -Force; "x=$x"
function g { $c = 'local'; $c }; g
function h2 { $script:c = 'no' }; try { h2 } catch { show $_ }
"c=$c"
try { Set-Variable c -Value 9 -Option None -Force -ErrorAction Stop } catch { show $_ }
try { Set-Variable x -Value 9 -Option Constant -ErrorAction Stop; "x=$x" } catch { show $_ }
Set-Variable y 1 -Option ReadOnly; (Get-Variable y).Options.ToString()
function k { [CmdletBinding()] param() $y = 2; $y }; k
