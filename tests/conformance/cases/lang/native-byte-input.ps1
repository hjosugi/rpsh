# rpsh-conformance: level=c1
# Bytes reach a native command's standard input as they are, and `$null`
# sends nothing.
function t($label, $items) {
    $dump = $items | od -An -tx1
    "$label " + ((($dump -join ' ') -split ' +' | Where-Object { $_ }) -join ' ')
}
t bytes ([byte[]](65, 66, 10, 255))
t one ([byte]65)
t mixed ([byte]65, 'x', [byte]66)
t nested (, [byte[]](1, 2))
t nulls ('a', $null, 'b')
t null $null
t empty-text ''
t numbers (1, 2)
"direct $(([byte[]](1..5) | wc -c).Trim())"
