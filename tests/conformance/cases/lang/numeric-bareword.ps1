# rpsh-conformance: level=c1
# Among arguments, a word that only starts like a number stays one word.
Write-Output 1.2.3 1111-aaaa 10.0.0.1 100% 3d/x 1.2.3-alpha
Write-Output -InputObject 127.0.0.1
Write-Output 1.0.0
Write-Output 2026-12-29 12:30 1_000 5.x .1.2 007 -1 +1 -1.2.3 1..3 (1..3) 1.d 7z 3.14.15abc 0x1g 2gb.log
Write-Output 2abc 1kb 0x10 1e3 1.5 .5 -5x 1,2 v1.2
foreach ($i in 1..3) { $i }
$x = 1.5 + .5
$x
10kb; 1.5mb
