# rpsh-conformance: level=c1
# What each Set-StrictMode version checks.
function t($name, $block) {
    try { "$name : $(& $block)" } catch { "$name ! $($_.FullyQualifiedErrorId) | $($_.Exception.Message)" }
}
function f($a, $b) { "$a|$b" }
foreach ($version in 1, 2, 3) {
    Set-StrictMode -Version $version
    "== $version"
    t variable { $undefined }
    t in-string { "x=$undefined" }
    t in-subexpression { "x=$($undefined)" }
    t scoped { $global:nothing }
    t provider { ${variable:nothing} }
    t environment { "$env:RPSH_UNSET_VARIABLE." }
    t underscore { $_ }
    t psitem { $PSItem }
    t matches { $Matches }
    t increment { $counter++ }
    t splat { f @splatted }
    t coalesce { $undefined ?? 'default' }
    t null-member { $n = $null; $n.Name }
    t null-count { $n = $null; $n.Count }
    t int-count { $n = 1; $n.Count }
    t string-length { 'abc'.Length }
    t object-property { $o = [pscustomobject]@{a = 1}; $o.b }
    t object-null-property { $o = [pscustomobject]@{a = $null}; $o.a }
    t object-count { $o = [pscustomobject]@{a = 1}; "$($o.Count) $($o.Length)" }
    t hashtable-property { $h = @{a = 1}; $h.b }
    t hashtable-index { $h = @{a = 1}; $h['b'] }
    t hashtable-count { $h = @{a = 1}; $h.Count }
    t array-count { @(1, 2).Count; @().Length }
    t enumeration { @([pscustomobject]@{x = 1}, [pscustomobject]@{x = 2}).x }
    t enumeration-partial { @([pscustomobject]@{x = 1}, [pscustomobject]@{y = 2}).x }
    t enumeration-empty { $e = @(); $e.x }
    t array-range { $a = @(1, 2); $a[5] }
    t array-negative { $a = @(1, 2); $a[-3] }
    t array-valid { $a = @(1, 2); $a[-2]; $a[1] }
    t object-index { $o = [pscustomobject]@{a = 1}; $o['zz'] }
    t list-range { $l = [System.Collections.ArrayList]@(1); $l[3] }
    # rpsh refuses these without strict mode, so only the versions that raise.
    if ($version -ge 2) {
        t string-property { 'abc'.Nope }
        t int-index { $n = 5; $n[1] }
        t int-index-zero { $n = 5; $n[0] }
    }
    if ($version -ge 3) {
        t array-slice { $a = @(1, 2); $a[0, 5] }
        t string-range { $s = 'ab'; $s[2] }
    }
    t method-syntax { f(1, 2) }
    t method-syntax-one { f(1) }
    t method-syntax-spaced { f (1, 2) }
    t method-syntax-call { & f(1, 2) }
    t method-syntax-nested { f((1, 2)) }
}
Set-StrictMode -Version 3
'== assigned names'
$ErrorActionPreference = 'Continue'
t reference { [ref]$undefined }
function slots {
    if ($false) { $skipped = 1 }
    try { $skipped } catch { $_.FullyQualifiedErrorId }
    foreach ($empty in @()) {}
    "loop=$empty"
    $added += 1
    "added=$added"
    switch (1) { 1 {} }
    "item=$_"
}
slots
. {
    try { $dotted += 1 } catch { $_.FullyQualifiedErrorId }
    foreach ($none in @()) {}
    try { $none } catch { $_.FullyQualifiedErrorId }
}
function broken {
    try { $value = [int]'x' } catch {}
    try { $value } catch { $_.FullyQualifiedErrorId }
}
broken
'== case'
$Mixed = 1
$MIXED
$null -eq $NULL
$True
