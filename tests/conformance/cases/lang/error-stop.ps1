# rpsh-conformance: level=c1
# A Stop preference, -ErrorAction Stop and a rethrow end more than a statement.
function s { $ErrorActionPreference = 'Stop'; Write-Error boom; "in" }
try { s } catch { "caught $_" }
try { Write-Error w -ErrorAction Stop } catch { "caught $_" }
try { Get-Item ./nothing-here -ErrorAction Stop } catch { "caught item" }
try { try { 1/0 } catch { throw } } catch { "rethrown" }
Get-Item ./nothing-here -ErrorAction SilentlyContinue; "quiet $?"
function s2 { $ErrorActionPreference = 'Stop'; 1/0; "in" }
s2
"not reached"
