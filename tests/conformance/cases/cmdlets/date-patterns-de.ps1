# rpsh-conformance: level=c2 LANG=de_DE.UTF-8
$d = Get-Date '2026-03-02 07:04:05'
foreach ($pattern in 'd','D','t','T','g','G','f','F','M','Y','R','ddd MMM tt','yyyy/MM/dd') {
    $d.ToString($pattern)
}
Get-Date '2026-01-05 13:04:05' -Format D
