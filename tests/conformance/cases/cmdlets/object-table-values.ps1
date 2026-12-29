# rpsh-conformance: level=c1
$PSStyle.OutputRendering = 'PlainText'
[pscustomobject]@{ a = 1, 2, 3; b = $null; c = 'x' } | Out-String
[pscustomobject]@{ a = 1, 2, 3, 4, 5, 6 } | Out-String
[pscustomobject]@{ a = "l1`nl2"; e = @() } | Out-String
[pscustomobject]@{ a = @{ x = 1 } } | Out-String
[pscustomobject]@{ a = 1; b = 2; c = 3; d = 4; e = 1, 2 } | Out-String
[pscustomobject]@{ a = 'p', 'q' } | Format-List | Out-String
[pscustomobject]@{ a = 1 }
'tail'
[pscustomobject]@{ a = 2 }, 'x', 5
[pscustomobject]@{ a = 3 }, 'y' | Out-String
