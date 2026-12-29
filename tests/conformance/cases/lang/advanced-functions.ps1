# rpsh-conformance: level=c1
# [CmdletBinding()], [Parameter()] and validation attributes bind as pwsh does.
function show($e) { "$($e.FullyQualifiedErrorId) | $($e.CategoryInfo) | $($e.Exception.GetType().Name) | $($e.Exception.Message)" }
function f { [CmdletBinding()] param([Parameter(Mandatory)][string]$Name, [int]$Count = 1, [switch]$Loud) "$Name|$Count|$Loud|$($args.Count)|$($PSBoundParameters.Keys -join ',')"; Write-Verbose "v:$Name" }
f bob
f -Name bob 3 -Loud
try { f } catch { show $_ }
try { f bob 2 extra } catch { show $_ }
try { f bob -Bogus 1 } catch { show $_ }
try { f '' } catch { show $_ }
try { f $null } catch { show $_ }
f bob -Verbose
f bob -ErrorAction Stop
function g { param([Parameter(Position=1)]$Second, [Parameter(Position=0)]$First, $Other) "$First,$Second,$Other" }
g a b
try { g a b c } catch { show $_ }
function hue([ValidateSet('red','green')]$Color = 'red') { $Color }
hue green; hue
try { hue blue } catch { show $_ }
function i([ValidateRange(1,5)][int]$n) { $n }
i 3
try { i 9 } catch { show $_ }
function j([Alias('cn','computer')]$ComputerName) { $ComputerName }
j -cn x; j -computer y
function k([ValidateNotNullOrEmpty()]$v) { $v }
try { k '' } catch { show $_ }
try { k @() } catch { show $_ }
function p { [CmdletBinding()] param([Parameter(ValueFromPipeline)]$Item) begin { "begin:[$Item]" } process { "p:$Item" } end { "end:$Item" } }
1,2 | p
p -Item 9
function q { param([Parameter(ValueFromPipeline=$true, Mandatory=$true)][int]$n) process { $n * 2 } }
3,4 | q
function rr { [CmdletBinding()] param() $PSBoundParameters.Count; "$VerbosePreference" }
rr; rr -Verbose
$m = { [CmdletBinding()] param($a) "block:$a" }
& $m 5
try { & $m 5 6 } catch { show $_ }
function s($a) { "a=$a rest=$($args.Count)" }
s 1 2 3
function t { [OutputType([int])] param() 1 }
t
function u { param([Parameter(Mandatory)]$a, [Parameter(Mandatory)]$b) "$a$b" }
try { u } catch { show $_ }
function hue([ValidateSet('red','green')]$Color = 'red') { $Color }
hue green; hue
try { hue blue } catch { show $_ }
function rr { [CmdletBinding()] param() "$($PSBoundParameters.Count) $VerbosePreference" }
rr; rr -Verbose
function v { [CmdletBinding()] param($x) Write-Verbose "v$x"; Write-Debug "d$x" }
v 1; v 2 -Verbose
function m { param([Parameter(ValueFromRemainingArguments)]$rest, [Parameter(Position=0)]$a) "$a|$rest" }
m 1 2 3
function n { [CmdletBinding()] param([Parameter(ValueFromPipeline)][string]$s) "end:$s" }
'a','b' | n
function w { [CmdletBinding()] param([Parameter(ValueFromPipeline)]$s) process { "$s|$_" } }
w -s direct
'piped' | w
function x { param($a) process { "p:$_" } }
1,2 | x
function mm { param([Parameter(Mandatory)][int[]]$v) "$($v.Count)" }
try { mm } catch { show $_ }
mm 1,2
function req { param([Parameter(Mandatory)]$n) $n }
try { req -n $null } catch { show $_ }
function al { param([Alias('Id')][Parameter(Mandatory)]$Name) "$Name $($PSBoundParameters.Keys)" }
al -Id 5
function nn([ValidateNotNull()]$v) { "ok:$v" }
try { nn $null } catch { show $_ }
function len([ValidateLength(1,3)]$s) { $s }
try { len abcd } catch { show $_ }
function pat([ValidatePattern('^a')]$s) { $s }
pat abc
try { pat xbc } catch { show $_ }
function cnt([ValidateCount(1,2)][string[]]$s) { "$s" }
try { cnt a,b,c } catch { show $_ }
function scr([ValidateScript({ $_ -gt 0 })]$s) { "$s" }
scr 1
try { scr -1 } catch { show $_ }
function len2([ValidateLength(3,5)]$s) { $s }
try { len2 ab } catch { show $_ }
function rng([ValidateRange(5,9)]$n) { $n }
try { rng 2 } catch { show $_ }
function ty([int]$n) { $n }
try { ty abc } catch { show $_ }
function ty2 { [CmdletBinding()] param([int]$n) $n }
try { ty2 -n abc } catch { show $_ }
function vs([ValidateSet('a','b')][string[]]$x) { "$x" }
try { vs a,c } catch { show $_ }
vs A
function em { param([Parameter(Mandatory)]$n) "ok" }
try { em @() } catch { show $_ }
function eaf { [CmdletBinding()] param() Get-Item /nope; "after" }
eaf -ErrorAction SilentlyContinue; "x"
try { eaf -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
eaf -ea Ignore
