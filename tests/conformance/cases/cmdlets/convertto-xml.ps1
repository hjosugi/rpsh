# rpsh-conformance: level=c1
# ConvertTo-Xml -As String and -As Stream: the XML it writes for scalars,
# lists, dictionaries and custom objects.
ConvertTo-Xml 5 -As String
ConvertTo-Xml 'a<b>&"''' -As String
ConvertTo-Xml "a`r`nb`rc`td  " -As String
ConvertTo-Xml '' -As String
$v = [pscustomobject]@{ A = 1; B = 'x'; C = $null; D = '' }
ConvertTo-Xml $v -As String
$v | ConvertTo-Xml -As String -NoTypeInformation
ConvertTo-Xml @(1, 'x') -As String
1, $null, 2 | ConvertTo-Xml -As String
$v = [ordered]@{ a = 1; b = @(1, 2); c = $null }
ConvertTo-Xml $v -As String
$v = [ordered]@{ a = [ordered]@{ b = 1 } }
ConvertTo-Xml $v -As String
$v = [ordered]@{ a = [pscustomobject]@{ b = @(1) } }
ConvertTo-Xml $v -As String
$v = [pscustomobject]@{ B = @(1, @(2)); H = @{ k = 1 } }
ConvertTo-Xml @($v) -As String
ConvertTo-Xml @([ordered]@{ a = 1 }) -As String
$v = [pscustomobject]@{ 'a b' = '  '; 'c<"d' = 2 }
ConvertTo-Xml $v -As String
ConvertTo-Xml ([pscustomobject]@{}) -As String
ConvertTo-Xml @() -As String
ConvertTo-Xml @{} -As String
ConvertTo-Xml @(, @(, @(, @(, 1)))) -As String
$v = @($true, [char]'a', 1.5, 1.5d, [long]1, [byte]2, (1 / 3), 1e20)
ConvertTo-Xml $v -As String
$guid = New-Guid -InputObject '00000000-0000-0000-0000-000000000000'
$v = @($guid, [version]'1.2', (New-TimeSpan -Seconds 1))
ConvertTo-Xml $v -As String
ConvertTo-Xml ([byte[]](1, 2)) -As String
ConvertTo-Xml ([string[]]('a', 'b')) -As String
ConvertTo-Xml ([System.Collections.ArrayList]@(1)) -As string
$none = @()
$none | ConvertTo-Xml -As String
'--- stream'
$r = 1, 2 | ConvertTo-Xml -As Stream
$r.Count
$r
$v = [pscustomobject]@{ A = 1; B = "x`ny" }
$r = ConvertTo-Xml $v -As Stream
$r.Count
$r
$r = $null | ConvertTo-Xml -As Stream
$r
'--- errors'
try { ConvertTo-Xml 1 -As String -Depth 0 } catch { $_.FullyQualifiedErrorId; "$_" }
try { ConvertTo-Xml 1 -As Foo } catch { $_.FullyQualifiedErrorId; "$_" }
