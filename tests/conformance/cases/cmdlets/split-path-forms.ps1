# rpsh-conformance: level=c1
# Split-Path switches and paths, and Resolve-Path -Relative.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
New-Item -ItemType Directory d | Out-Null; Set-Content a.txt 1; Set-Content d/b.txt 2
'1:' + (Split-Path -Qualifier env:PATH)
'2:' + (Split-Path -NoQualifier env:PATH)
try { '3:' + (Split-Path -Qualifier /a/b -ErrorAction Stop) } catch { $_.FullyQualifiedErrorId }
'4:' + (Split-Path -Parent a)
'6:' + ((Split-Path a/b/c, d/e) -join ',')
'7:' + (('a/b', 'c/d' | Split-Path -Leaf) -join ',')
'8:' + (Split-Path -Extension a.tar.gz) + ' ' + (Split-Path -LeafBase a.tar.gz) + ' [' + (Split-Path -Extension .bashrc) + '][' + (Split-Path -LeafBase .bashrc) + ']'
'9:' + (Split-Path a/b/ -Leaf)
'10:' + (Resolve-Path -Relative a.txt, d/b.txt)
'12:' + (Test-Path 'x[1].txt')
'14:' + (Test-Path '') 
'15:' + ((Resolve-Path d/*.txt).Path.Substring($dir.FullName.Length))
'16:' + (Test-Path a.txt -PathType Container) + ' ' + (Test-Path d -PathType Leaf)
try { Resolve-Path nope -ErrorAction Stop } catch { '17:' + $_.FullyQualifiedErrorId }
'18:' + (('d' | Resolve-Path -Relative))
'19:' + (Test-Path -Path a.txt, nope)
'20:' + (Split-Path -Resolve 'd/*' -Leaf)
'21:' + (Join-Path a b c)
'22:' + (Split-Path -Path /x/y/z -Parent)
Set-Location ..; Remove-Item $dir.FullName -Recurse -Force
foreach ($p in 'a/b', 'a/b/', 'a/b//', '/a', 'a', 'a//b', 'a\b', 'x\y\z', 'env:PATH', 'env:', './a', '../a', '~/x', '/a/b/c') {
  try { $parent = Split-Path $p -ErrorAction Stop } catch { $parent = 'ERR ' + $_.FullyQualifiedErrorId.Split(',')[0] }
  try { $leaf = Split-Path $p -Leaf -ErrorAction Stop } catch { $leaf = 'ERR ' + $_.FullyQualifiedErrorId.Split(',')[0] }
  try { $q = Split-Path $p -Qualifier -ErrorAction Stop } catch { $q = 'ERR' }
  try { $n = Split-Path $p -NoQualifier -ErrorAction Stop } catch { $n = 'ERR' }
  try { $e = Split-Path $p -Extension -ErrorAction Stop; $b = Split-Path $p -LeafBase -ErrorAction Stop } catch { $e = 'ERR' ; $b = 'ERR'}
  "[$p] parent=[$parent] leaf=[$leaf] q=[$q] nq=[$n] e=[$e] b=[$b]"
}
