# rpsh-conformance: level=c1
# A typed catch takes the exception it names, a base of it, or the one
# PowerShell carries inside.
try { 1 / 0 } catch [System.DivideByZeroException] { 'divide' } catch { 'other' }
try { 1 % 0 } catch [ArithmeticException] { 'arithmetic' } catch { 'other' }
try { [int]'a' } catch [System.InvalidCastException] { 'cast' } catch { 'other' }
try { 'a'.Substring(5) } catch [System.ArgumentException] { 'argument' } catch { 'other' }
try { 'a'.Substring(5) } catch [System.Management.Automation.MethodInvocationException] { 'invocation' }
try { [int]::Parse('z') } catch [FormatException] { 'format' } catch { 'other' }
try { Get-Item nope -ErrorAction Stop } catch [System.IO.IOException] { 'io' } catch [System.Management.Automation.ItemNotFoundException] { 'missing' }
try { nope-cmd } catch [System.DivideByZeroException] { 'divide' } catch [System.Management.Automation.CommandNotFoundException] { 'command' }
try { throw 'text' } catch [System.IO.IOException], [System.ArgumentException] { 'listed' } catch [Management.Automation.RuntimeException] { 'runtime' }
try { 1 / 0 } catch [System.IO.IOException], [System.DivideByZeroException] { 'second of two' }
try { Write-Error boom -ErrorAction Stop } catch [Microsoft.PowerShell.Commands.WriteErrorException] { 'write-error' }
