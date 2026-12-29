# rpsh-conformance: level=c2
# Hashtable entries may be separated by line breaks alone.
$table = [ordered]@{
    One = 1
    Two = 'two'

    Nested = @{
        Three = 3
        Four = @(4,
            4)
    }; Five = 5
    Six = 6;
}
$table.Keys
$table.Nested.Three
$table.Nested.Four.Count
$table.Two
