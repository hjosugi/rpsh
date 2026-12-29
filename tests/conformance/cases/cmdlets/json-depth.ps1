# rpsh-conformance: level=c1
# Values deeper than -Depth are written as their string, with one warning.
@{ a = @{ b = @{ c = @{ d = 1 } } } } | ConvertTo-Json -Compress
[ordered]@{ a = @{ b = 1 }; c = @(1, @(2, @(3, 4))); e = [pscustomobject]@{ f = 1 } } | ConvertTo-Json -Depth 0 -Compress
[ordered]@{ a = @{ b = 1 }; c = @(1, @(2, @(3, 4))); e = [pscustomobject]@{ f = 1; g = 'x' } } | ConvertTo-Json -Depth 1 -Compress
[ordered]@{ a = @{ b = @() }; o = [ordered]@{ p = [ordered]@{} } } | ConvertTo-Json -Depth 0 -Compress
, @(1, @(2, @(3, @(4, @(5))))) | ConvertTo-Json -Compress
@{ a = @{ b = @{ c = @{ d = 1 } } } } | ConvertTo-Json -Depth 5 -Compress -WarningAction SilentlyContinue
[ordered]@{ d = 1.0; e = -2.0; f = 1e20; g = 1.5e-7; h = [double]100; i = 0.1; j = 2 * 1.5 } | ConvertTo-Json -Compress
[ordered]@{ s = "a`u{2028}b`bc`fd<>&'e é" } | ConvertTo-Json -Compress
[ordered]@{ s = "<>&'é`n" } | ConvertTo-Json -Compress -EscapeHandling EscapeHtml
[ordered]@{ s = "<>&'é`n" } | ConvertTo-Json -Compress -EscapeHandling EscapeNonAscii
[ordered]@{ list = [System.Collections.ArrayList]@(1, 2); v = [version]'1.2.3' } | ConvertTo-Json
