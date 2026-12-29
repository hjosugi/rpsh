# rpsh-conformance: level=c1
# The item property cmdlets that no Linux provider can serve, and clearing the
# Attributes of a file.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = (Get-Location).Path
function show($text) { "$text".Replace($root, 'ROOT') }
function dump {
    foreach ($e in $Error) {
        show $e.FullyQualifiedErrorId
        show "$($e.CategoryInfo.Category) $($e.CategoryInfo.Activity) $($e.CategoryInfo.Reason)"
        show "$($e.Exception.GetType().FullName): $($e.Exception.Message)"
        show "target=$($e.TargetObject)"
    }
    "count=$($Error.Count)"
    $Error.Clear()
}
Set-Content a.txt x
Set-Content b.txt y
$null = New-Item -ItemType Directory sub

'-- dynamic properties'
New-ItemProperty a.txt -Name Foo -Value 1 -PropertyType String -Force -ErrorAction SilentlyContinue; dump
Remove-ItemProperty -Path sub -Name Foo -ErrorAction SilentlyContinue; dump
Copy-ItemProperty a.txt -Destination sub -Name Foo -PassThru -ErrorAction SilentlyContinue; dump
Move-ItemProperty a.txt sub Foo -ErrorAction SilentlyContinue; dump
Rename-ItemProperty a.txt Foo Bar -ErrorAction SilentlyContinue; dump
'-- once per path and name'
New-ItemProperty *.txt -Name Foo -ErrorAction SilentlyContinue; dump
New-ItemProperty zz* -Name Foo; dump
Remove-ItemProperty a.txt, b.txt -Name Foo, Bar -ErrorAction SilentlyContinue; dump
Move-ItemProperty a.txt -Destination sub -Name Foo, Bar -ErrorAction SilentlyContinue; dump
'-- missing paths'
New-ItemProperty a.txt, missing, b.txt -Name Foo -ErrorAction SilentlyContinue; dump
Remove-ItemProperty -LiteralPath '*.txt' -Name Foo -ErrorAction SilentlyContinue; dump
Copy-ItemProperty missing -Destination gone -Name Foo -ErrorAction SilentlyContinue; dump
Move-ItemProperty a.txt -Destination gone -Name Foo -ErrorAction SilentlyContinue; dump
Rename-ItemProperty missing -Name a -NewName b -ErrorAction SilentlyContinue; dump
'-- other providers'
$env:RPSH_ITEM_PROPERTY = '1'
$value = 1
New-ItemProperty Env:RPSH_ITEM_PROPERTY -Name Foo -ErrorAction SilentlyContinue; dump
Clear-ItemProperty Env:RPSH_ITEM_PROPERTY -Name Foo -ErrorAction SilentlyContinue; dump
Remove-ItemProperty Variable:value -Name Foo -ErrorAction SilentlyContinue; dump
Clear-ItemProperty Function:show -Name Foo -ErrorAction SilentlyContinue; dump
Rename-ItemProperty Env:rpsh_item_property_missing -Name a -NewName b -ErrorAction SilentlyContinue; dump
Remove-ItemProperty -LiteralPath Env:rpsh_item_property_missing -Name a -ErrorAction SilentlyContinue; dump
'-- error action'
try { New-ItemProperty a.txt -Name Foo -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
$Error.Clear()
'-- clear'
try { Clear-ItemProperty a.txt -Name Foo -ErrorAction SilentlyContinue } catch { 'terminating'; dump }
try { Clear-ItemProperty missing -Name Foo -ErrorAction SilentlyContinue } catch { 'terminating' }; dump
function writable($path) { sh -c 'if test -w "$1"; then echo writable; else echo read-only; fi' sh $path }
chmod 444 a.txt
chmod 444 b.txt
writable a.txt
Clear-ItemProperty a.txt -Name Attributes
writable a.txt
writable b.txt
chmod 444 a.txt
Clear-ItemProperty *.txt attributes
writable a.txt
writable b.txt
dump
'-- aliases'
foreach ($name in 'clp', 'mp', 'rnp', 'rp') { (Get-Alias $name).Definition }

Set-Location ..
Remove-Item $dir.FullName -Recurse -Force
