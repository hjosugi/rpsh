# rpsh-conformance: level=c2
# Test-Json parses strings and files.
Test-Json -Json '{"a":1}'
Test-Json -Json '[1,2]'
Test-Json -Json 'null'
Test-Json -Json 'true'
Test-Json -Json '1'
Test-Json -Path 'fixtures/valid-object.json'
Test-Json -LiteralPath 'fixtures/valid-array.json'
