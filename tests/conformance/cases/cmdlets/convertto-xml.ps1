# rpsh-conformance: level=c2
$o = [pscustomobject]@{ Name = 'alpha'; Value = 1; Ratio = 1.5; Active = $true; Missing = $null }
$o2 = [pscustomobject]@{ Sum = 0.1 + 0.2 }
$o2 | ConvertTo-Xml -As String
$o | ConvertTo-Xml -As String
$o | ConvertTo-Xml -As String -NoTypeInformation
@($o, [pscustomobject]@{ Name = 'beta'; Value = 2 }) | ConvertTo-Xml -As String
[ordered]@{ b = 2; a = 1 } | ConvertTo-Xml -As String
[pscustomobject]@{ Name = 'a<b>&"'; Empty = ''; Text = "x`ny" } | ConvertTo-Xml -As String
[pscustomobject]@{ A = [pscustomobject]@{ B = 2 }; C = 3 } | ConvertTo-Xml -As String
[pscustomobject]@{ A = [pscustomobject]@{ B = 2 }; C = 3 } | ConvertTo-Xml -As String -Depth 2
ConvertTo-Xml -InputObject @(1, 2) -As String
ConvertTo-Xml -InputObject $null -As String
@() | ConvertTo-Xml -As String
@($o, [pscustomobject]@{ Name = 'beta'; Value = 2 }) | ConvertTo-Xml -As Stream
$doc = $o | ConvertTo-Xml
$doc.GetType().FullName
$doc.OuterXml
$doc.DocumentElement.Name
