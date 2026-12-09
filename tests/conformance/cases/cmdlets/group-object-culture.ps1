# rpsh-conformance: level=c2
# Group-Object culture-aware keys and multi-property display names.
('i', 'I' | Group-Object -Culture tr-TR | ForEach-Object { "$($_.Name):$($_.Count)" }) -join ','
('i', 'I' | Group-Object -Culture en-US | ForEach-Object { "$($_.Name):$($_.Count)" }) -join ','
('i', 'I' | Group-Object -Culture tr-TR -CaseSensitive | ForEach-Object { "$($_.Name):$($_.Count)" }) -join ','
('i', 'I', 'ı' | Group-Object -Culture tr-TR | ForEach-Object { "$($_.Name):$($_.Count)" }) -join ','
([pscustomobject]@{ N = 'i' }, [pscustomobject]@{ N = 'I' } | Group-Object -Property N -Culture tr-TR | ForEach-Object { "$($_.Name):$($_.Count)" }) -join ','
([pscustomobject]@{ A = 'x' } | Group-Object -Property A, B | ForEach-Object { "[$($_.Name)]" }) -join ','
('a' | Group-Object -Property Name, Id | ForEach-Object { "[$($_.Name)]" }) -join ','
([pscustomobject]@{ A = ''; B = '' } | Group-Object -Property A, B | ForEach-Object { "[$($_.Name)]" }) -join ','
