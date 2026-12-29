# rpsh-conformance: level=c1
# Redirecting the error and message streams of cmdlets, functions and script
# blocks.
function f { 'a'; Get-Item /rpsh-no-such; 'b'; Write-Error boom; 'c' }
function g { 1 / 0; 'after' }
# The native's exit code and its suppressed stderr, with a command whose code
# does not depend on the platform `ls`.
function n { /bin/sh -c 'echo n-stderr >&2; exit 2'; "n $LASTEXITCODE" }
function w { Write-Warning w1; Write-Host h1; 'o' }
"--functions"; f 2>$null; g 2>$null; "$?"
"--native"; n 2>$null
"--block"; & { Get-Item /rpsh-no-such; 'z' } 2>$null
"--status"; Get-Item /rpsh-no-such, / 2>$null | ForEach-Object Name; "$?"
"--count"; $Error.Clear(); Get-Item /rpsh-no-such 2>$null; $Error.Count
"--captured"; $e = Get-Item /rpsh-no-such 2>&1; $e.GetType().Name; "$e"
"--block-captured"; $x = & { Get-Item /rpsh-a; Get-Item /rpsh-b } 2>&1; $x.Count
"--warning"; w 3>$null
"--information"; w 6>$null
"--all"; w *>$null
"--both"; Get-Item /rpsh-no-such >$null 2>&1; 'done'
"--all-errors"; Get-Item /rpsh-no-such *>$null; "$?"
"--empty"; $null -eq (Get-Item /rpsh-no-such 2>$null)
"--thrown"; function t { throw 'T' }; try { t 2>$null } catch { "caught $_" }
"--stop"; try { Get-Item /rpsh-no-such -ErrorAction Stop 2>$null } catch { 'caught' }
