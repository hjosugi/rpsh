# rpsh-conformance: level=c1
$PSStyle.OutputRendering = 'PlainText'
$h = [ordered]@{ a = 'x'; 'a very long key name that exceeds thirty characters' = $true }
$h
'tail'
@{ n = $null }, @{ list = 1, 2, 3, 4, 5 }
@{ nested = @{ x = 1 } }
@{ lines = "one`ntwo" }
@{}
'after empty'
$h | Out-String
