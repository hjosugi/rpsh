# rpsh-conformance: level=c1
# Standard and custom date formats in en-US.
$d = Get-Date '2026-01-02 15:04:05'
foreach ($f in 'd','D','t','T','g','G','s','u','M','m','Y','y','f','F','r','R') { "$f=[" + $d.ToString($f) + "]"; "$f=[" + (Get-Date '2026-09-07 00:07:09' -Format $f) + "]" }
foreach ($f in '%d', '%M', 'y', 'yy', 'yyy', 'yyyyMMddHHmmss', "yyyy'year'MM", 'yyyy"y"', 'h\h', 'HH:mm tt', 'ddd, dd MMM yyyy', 'yyyy-MM-ddTHH:mm:ss', 'H.m.s t', 'MMMM dddd', '[yyyy]', 'yyyy/MM', ' d ') { "$f=[" + $d.ToString($f) + "]" }
$d.ToShortDateString(); $d.ToLongDateString(); $d.ToShortTimeString(); $d.ToLongTimeString(); $d.ToString(); $d.ToString('')
Get-Date '2026-01-02 15:04:05' -Format s
