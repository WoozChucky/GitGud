# A file above the history, and the terminal below. How states are written is in
# ../native-shots.ps1.
[ordered]@{
    'code-inline' = {
        $shop = Join-Path $Out 'world/shop'
        $lines = foreach ($number in 1..60) { "export const price$number = round($number * 1.23); // of part $number" }
        Add-Commit $shop 'prices.ts' (($lines -join "`n") + "`n") 'Know the prices'
        $lines[9] = 'export const price10 = roundUp(10 * 1.23);'
        $lines[10] = 'export const price11 = roundUp(11 * 1.23);'
        $lines = $lines[0..29] + 'export const free = 0;' + $lines[30..59]
        [IO.File]::WriteAllText((Join-Path $shop 'prices.ts'), ($lines -join "`n") + "`n")
        See 'prices.ts'
        Wait 1000
        Click 'prices.ts'
        Wait 700
    }
    'code-hunk-staged' = { Click 'Stage this hunk'; Wait 1500 }
    'code-commit'      = { Click 'Back to the graph'; Click 'Commits'; Press Home; Press ArrowDown; See 'Know the prices'; Click 'prices.ts'; Wait 1000 }
    'code-split'       = { Click 'Inline'; Wait 700 }
    'code-file'        = { Click 'File'; Wait 700 }
    'code-names'       = {
        $shop = Join-Path $Out 'world/shop'
        $many = foreach ($number in 1..40) { "            sum = add(sum, $number);" }
        $lines = @('export class Till {', '    empty() {', '        return this.sum === 0;', '    }', '', '    count(all) {', '        for (const one of all) {') + $many
        $lines += @('            sum = add(sum, one.price);', '        }', '        return sum;', '    }', '}', '', "const p$([char]0x430)ge = [1, (2 + 3)];")
        Add-Commit $shop 'till.ts' (($lines -join "`n") + "`n") 'Count what is in the till'
        $lines[47] = '            sum = add(sum, one.price * one.count);'
        Add-Commit $shop 'till.ts' (($lines -join "`n") + "`n") 'Count more than one of a kind'
        Click 'Back to the graph'; Click 'Commits'; Press Home; Press ArrowDown; See 'Count more than one'; Click 'till.ts'; Wait 1000
    }
    'code-brackets'    = { Click 'File'; Wait 700; Click-At 512, 266; Wait 700 }
    'code-column'      = { Pull-Middle 430, 246 470, 386; Wait 500 }
    # Beside the first line of the method, where the arrow is.
    'code-folded'      = { Click-At 311, 219; Wait 700 }
    'code-sticky'      = { Click-At 311, 219; Click-At 512, 266; Press PageDown; Wait 700 }
    'code-blame'       = { Click 'Blame'; Wait 1000 }
    'terminal'         = { Click 'Terminal'; Wait 3500 }
    'terminal-small'   = { Resize 900 600; Wait 700 }
}
