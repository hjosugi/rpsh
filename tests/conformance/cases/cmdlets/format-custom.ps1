# rpsh-conformance: level=c1
# The class view of Format-Custom: nesting, lists, dictionaries, -Depth,
# -Property and wrapping at a chosen width.
function t($view) { $view | Out-String -Stream -Width 60 | ForEach-Object { "[$_]" } }
'--- simple'
$v = [pscustomobject]@{ A = 1; B = 'x' }
t ($v | Format-Custom)
'--- nested'
$v = [pscustomobject]@{ A = 1; B = @(1, 2); C = [pscustomobject]@{ D = $null; E = '' }; F = @{ g = 2 } }
t ($v | Format-Custom)
'--- two'
$two = [pscustomobject]@{ A = 1 }, [pscustomobject]@{ A = 2 }
t ($two | Format-Custom)
'--- list of objects'
$v = [pscustomobject]@{ L = @([pscustomobject]@{ a = 1 }, [pscustomobject]@{ a = 2 }) }
t ($v | Format-Custom)
'--- scalars'
$scalars = 1, 'a', $true
t ($scalars | Format-Custom)
'--- scalar first'
$mixed = 1, [pscustomobject]@{ A = 1 }
t ($mixed | Format-Custom)
'--- dictionary'
$v = [ordered]@{ a = 1; b = @(3, 4) }
t ($v | Format-Custom)
'--- depth'
$deep = 'leaf'
$deep = [pscustomobject]@{ l1 = $deep }
$deep = [pscustomobject]@{ l2 = $deep }
$deep = [pscustomobject]@{ l3 = $deep }
$deep = [pscustomobject]@{ l4 = $deep }
$deep = [pscustomobject]@{ l5 = $deep }
$deep = [pscustomobject]@{ l6 = $deep }
$deep = [pscustomobject]@{ l7 = $deep }
$deep = [pscustomobject]@{ l8 = $deep }
t ($deep | Format-Custom)
t ($deep | Format-Custom -Depth 1)
$o = [pscustomobject]@{ A = @([pscustomobject]@{ B = @([pscustomobject]@{ C = 1 }) }) }
foreach ($d in 1, 2, 3, 4) { t ($o | Format-Custom -Depth $d) }
$entry = [pscustomobject]@{ A = [pscustomobject]@{ H = @{ k = 1 } } }
t ($entry | Format-Custom -Depth 1)
'--- nested lists'
$v = [pscustomobject]@{ A = @(@(1, 2), @(3)) }
t ($v | Format-Custom)
'--- values'
$v = [pscustomobject]@{ A = 1 / 3; B = 1e20; C = 2.50d; D = [long]5; E = [char]'c'; N = "z`n"; R = "x`r`ny" }
t ($v | Format-Custom)
'--- empty'
$none = @()
$v = [pscustomobject]@{ A = $none; B = @{}; E = [pscustomobject]@{} }
t ($v | Format-Custom)
'--- property'
$v = [pscustomobject]@{ A = 1; B = 'x'; C = 3 }
t ($v | Format-Custom -Property C, A)
$v = [pscustomobject]@{ Aa = 1; Ab = 2; B = 3 }
t ($v | Format-Custom A*)
$v = [pscustomobject]@{ A = 1 }
t ($v | Format-Custom -Property A, Zz)
$v = [pscustomobject]@{ A = [pscustomobject]@{ X = 1; Y = 2 } }
t ($v | Format-Custom -Property A)
'--- InputObject'
$list = [pscustomobject]@{ a = 1 }, [pscustomobject]@{ a = 2 }
$v = Format-Custom -InputObject $list
t $v
'--- wrapping'
$v = [pscustomobject]@{ Averylongpropertyname = ('word ' * 30).Trim(); B = ('x' * 100) }
t ($v | Format-Custom)
$v = [pscustomobject]@{ P = [pscustomobject]@{ Q = 'aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll' } }
t ($v | Format-Custom)
$v = [pscustomobject]@{ Q = ('x' * 51) + ' yyyy z' }
t ($v | Format-Custom)
$v = [pscustomobject]@{ Q = ('x' * 51) + ' yyyy' }
t ($v | Format-Custom)
$v = [pscustomobject]@{ Q = 'ab cd ' + ('y' * 70); C = ('  ' * 30) + 'end' }
t ($v | Format-Custom)
'--- default width does not wrap'
$view = [pscustomobject]@{ Q = 'x' * 200 } | Format-Custom
($view | Out-String -Stream)[3].Length
($view | oss)[3].Length
($view | oss -Width 50)[3].Length
'--- host'
[pscustomobject]@{ Q = 'word ' * 30 } | Format-Custom
'--- errors'
try { [pscustomobject]@{ a = 1 } | Format-Custom -Depth 0 } catch { $_.FullyQualifiedErrorId; "$_" }
