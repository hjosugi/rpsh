# rpsh-conformance: level=c1
# String methods pick their overload from the argument types: a one-character
# string is a char, and the word after one separator is a count.
function t($label, $block) {
    try { "$label " + ((& $block | ForEach-Object { "[$_]" }) -join '') }
    catch { "$label ! $($_.FullyQualifiedErrorId): $($_.Exception.Message)" }
}
t string-separator { 'a--b-c'.Split('--') }
t char-array { 'a,b;c'.Split([char[]]',;') }
t chars { 'a-b_c'.Split([char]'-', [char]'_') }
t string-array { 'a::b;;c'.Split([string[]]('::', ';;'), 'None') }
t count { 'a,b,c'.Split(',', 2) }
t count-zero { 'a,b,c'.Split(',', 0) }
t count-word { 'a,b;c'.Split(',', ';') }
t count-negative { 'a,b'.Split(',', -1) }
t remove-empty { 'a,,b,'.Split(',', [StringSplitOptions]::RemoveEmptyEntries) }
t trim-entries { ' a , b '.Split(',', [StringSplitOptions]::TrimEntries) }
t flags { ' a ,, b , c '.Split(',', 2, [StringSplitOptions]::RemoveEmptyEntries -bor [StringSplitOptions]::TrimEntries) }
t white { "a`tb c".Split() }
t split-type { 'a,b'.Split(',').GetType().Name }
t trim { 'xxaxx'.Trim('x'); 'xyayx'.Trim('xy'); 'xyayx'.Trim('x', 'y') }
t trim-ends { 'xxaxx'.TrimStart('x'); 'xxaxx'.TrimEnd([char]'x'); '  a  '.Trim($null) }
t trim-word { 'xyayx'.Trim('xy', 'z') }
t replace-mode { 'aAa'.Replace('a', 'b', 'OrdinalIgnoreCase') }
t replace-null { 'abc'.Replace('b', $null) }
t replace-empty { 'abc'.Replace('', 'x') }
t insert-range { 'a'.Insert(5, 'x') }
t remove-all { 'abc'.Remove(3) }
t remove-range { 'abc'.Remove(10) }
t remove-count { 'abc'.Remove(1, 5) }
t pad-negative { 'abc'.PadLeft(-1) }
t join { [string]::Join(',', @(1, 2, 3)); [string]::Join(',', 1, 2, 3) }
t join-null { [string]::Join(',', $null) }
t concat { [string]::Concat(@('a', 'b')); [string]::Concat('a', 1.5) }
t typed-int { $a = [int[]]('1', '2'); $a[0] + $a[1] }
t typed-char { ([char[]]'abc').Count; [char[]](72, 105) }
t typed-double { ([double[]](1, 2))[0] / 4 }
t typed-bad { [int[]]('1', 'x') }
