# The installer's pages want their text as RTF, an old kind of document. This turns
# our .md files into that. It only knows the parts of Markdown that they use.

# Handles the text inside one line: bold words, links and special letters.
function ConvertTo-RtfText([string]$text) {
    # These three mean something in RTF, so they need a \ in front.
    $text = $text -replace '([\\{}])', '\$1'
    # [words](https://...) becomes: words (https://...). Links to our own files only
    # work on GitHub, so those become just the words.
    $text = $text -replace '\[([^\]]+)\]\((https?:[^)]+)\)', '$1 ($2)'
    $text = $text -replace '\[([^\]]+)\]\([^)]+\)', '$1'
    $text = $text -replace '\*\*([^*]+)\*\*', '{\b $1}'
    $text = $text -replace '^\*([^*]+)\*$', '{\i $1}'
    $text = $text.Replace('`', '')
    # RTF only has simple letters, so write any others as their number.
    [regex]::Replace($text, '[^\x00-\x7f]', { param($m) '\u' + [int][char]$m.Value + '?' })
}

# Handles a whole document. Each line of these files is one paragraph.
function ConvertTo-Rtf([string]$markdown) {
    $names = $null # the names of a table's columns, while we're in one
    $lines = foreach ($line in $markdown.Replace("`r`n", "`n") -split "`n") {
        if ($line -notlike '|*') { $names = $null }
        if ($line -match '^# (.+)') {
            '{\b\fs24 ' + (ConvertTo-RtfText $Matches[1]) + '}\par'
        }
        elseif ($line -match '^## (.+)') {
            '{\b\fs20 ' + (ConvertTo-RtfText $Matches[1]) + '}\par'
        }
        elseif ($line -match '^(-|\d+\.) (.+)') {
            '\li240 ' + $Matches[1] + ' ' + (ConvertTo-RtfText $Matches[2]) + '\par\li0'
        }
        elseif ($line -match '^\|[-|]+\|$') {
            # The line under a table's names. There's nothing to show.
        }
        elseif ($line -like '|*') {
            $cells = $line.Trim('|').Split('|').Trim()
            if (-not $names) { $names = $cells; continue }
            # A table is too wide for the page, so each row becomes a list.
            '\li240 {\b ' + (ConvertTo-RtfText $cells[0]) + '}\par'
            for ($i = 1; $i -lt $cells.Count; $i++) {
                $names[$i] + ': ' + (ConvertTo-RtfText $cells[$i]) + '\par'
            }
            '\li0\par'
        }
        else {
            (ConvertTo-RtfText $line) + '\par'
        }
    }
    "{\rtf1\ansi{\fonttbl{\f0 Segoe UI;}}\f0\fs18`r`n" + ($lines -join "`r`n") + '}'
}