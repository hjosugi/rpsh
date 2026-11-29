# rpsh-conformance: level=c2
# SkipIndex removes records at the given positions.
(0..9 | Select-Object -SkipIndex 1, 3) -join ','
(1..10 | Select-Object -SkipIndex 0, 9) -join ','
(0..4 | Select-Object -SkipIndex 0) -join ','
(0..4 | Select-Object -SkipIndex 4) -join ','
(1..10 | Select-Object -SkipLast 3) -join ','
(0..9 | Select-Object -Index 1, 3) -join ','
