# Makes the repositories the measurement needs, once. Everything of it is in
# -World; it only reaches the network for two plain clones of public
# repositories, without any account.
#
#   shop     the small one of tools/native-shots.ps1
#   ripgrep  a middle one, whole
#   rust     more than 300,000 commits; the contents of files only for the newest
#            ones and a small checkout (0.6 GB). On top are commits of our own,
#            the same every time: one changes a file with 50,000 lines, 50 change
#            one file each.
param([Parameter(Mandatory)][string]$World)

$ErrorActionPreference = 'Stop'
if (Test-Path (Join-Path $World 'ready')) { return }
[void](New-Item -ItemType Directory -Force $World)

$names = 'GIT_CONFIG_GLOBAL', 'GIT_TERMINAL_PROMPT', 'GIT_AUTHOR_DATE', 'GIT_COMMITTER_DATE'
$before = @{}
foreach ($name in $names) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
$config = Join-Path $World 'gitconfig'
[IO.File]::WriteAllText($config, "[core]`n`tautocrlf = false`n[gc]`n`tauto = 0`n[maintenance]`n`tauto = false`n[init]`n`tdefaultBranch = main`n")
$env:GIT_CONFIG_GLOBAL = $config
$env:GIT_TERMINAL_PROMPT = '0'

try {
    # Everywhere else `git.exe`, because `git` is one of them.
    # The functions of the pictures that make repositories, not the pictures.
    $shots = Join-Path $PSScriptRoot '..\native-shots.ps1'
    $script = [Management.Automation.Language.Parser]::ParseFile($shots, [ref]$null, [ref]$null)
    foreach ($function in $script.FindAll({ $args[0] -is [Management.Automation.Language.FunctionDefinitionAst] }, $false)) {
        if ($function.Name -in 'Git', 'New-Repo', 'Add-Commit', 'New-World') { . ([scriptblock]::Create($function.Extent.Text)) }
    }

    $small = Join-Path $World 'small'
    if (Test-Path $small) { Remove-Item -Recurse -Force $small }
    [void](New-World $small)

    $ripgrep = Join-Path $World 'ripgrep'
    if (-not (Test-Path $ripgrep)) {
        Write-Host 'Cloning ripgrep'
        & git.exe clone -q https://github.com/BurntSushi/ripgrep.git "$ripgrep.new"
        if ($LASTEXITCODE) { throw 'ripgrep could not be cloned' }
        Rename-Item "$ripgrep.new" $ripgrep
    }

    $rust = Join-Path $World 'rust'
    if (-not (Test-Path $rust)) {
        Write-Host 'Cloning rust without the contents of its files: some minutes'
        $new = "$rust.new"
        if (Test-Path $new) { Remove-Item -Recurse -Force $new }
        & git.exe clone -q --filter=blob:none --no-checkout --single-branch https://github.com/rust-lang/rust.git $new
        if ($LASTEXITCODE) { throw 'rust could not be cloned' }
        Git $new config user.name 'Ada Example'
        Git $new config user.email 'ada@example.com'
        Git $new config commit.gpgsign 'false'
        Write-Host 'Getting the contents of a small part and of the newest commits'
        Git $new sparse-checkout set --cone library/core library/alloc src/doc gate
        Git $new checkout -q
        # Both sides of what the newest commits have changed, in one go. Later
        # nothing may be fetched while GitGud shows it.
        $wanted = & git.exe -C $new log -m --raw --no-abbrev --no-renames --format= -1500 | ForEach-Object {
            if ($_ -match '^:(\d+) (\d+) ([0-9a-f]{40}) ([0-9a-f]{40})') {
                if ($Matches[1] -notin '000000', '160000') { $Matches[3] }
                if ($Matches[2] -notin '000000', '160000') { $Matches[4] }
            }
        } | Sort-Object -Unique
        # Through a file, because PowerShell would end the lines as Windows does.
        $list = Join-Path $World 'wanted'
        [IO.File]::WriteAllText($list, ($wanted -join "`n") + "`n")
        $fetch = "-C `"$new`" -c fetch.negotiationAlgorithm=noop fetch -q origin --no-tags --no-write-fetch-head --recurse-submodules=no --filter=blob:none --stdin"
        $fetched = Start-Process git.exe $fetch -RedirectStandardInput $list -NoNewWindow -Wait -PassThru
        Remove-Item $list
        if ($fetched.ExitCode) { throw 'the contents of the newest commits could not be fetched' }
        # From here on it is an ordinary repository that asks nobody for more.
        foreach ($key in 'remote.origin.promisor', 'remote.origin.partialclonefilter', 'extensions.partialclone') {
            & git.exe -C $new config --unset $key
        }

        $folder = Join-Path $new 'gate'
        [void](New-Item -ItemType Directory -Force $folder)
        $long = 1..50000 | ForEach-Object { "export const price$_ = round($_ * 1.23, 'part $($_ % 977)'); // the price of part $_" }
        [IO.File]::WriteAllText((Join-Path $folder 'long.ts'), ($long -join "`n") + "`n")
        $short = { param($part) 1..300 | ForEach-Object { "pub fn part_${part}_$_(value: u32) -> u32 { value.wrapping_mul($_) }" } }
        foreach ($part in 1..50) {
            [IO.File]::WriteAllText((Join-Path $folder ('part{0:00}.rs' -f $part)), ((& $short $part) -join "`n") + "`n")
        }
        $commit = {
            param($message)
            $script:Commits++
            $env:GIT_AUTHOR_DATE = $env:GIT_COMMITTER_DATE = '{0} +0000' -f ($start + 60 * $script:Commits)
            Git $new add gate
            Git $new commit -q -m $message
        }
        $script:Commits = 0
        $start = [long](& git.exe -C $new log -1 --format=%ct)
        & $commit 'Gate: begin'
        foreach ($part in 1..50) {
            $lines = & $short $part
            foreach ($line in 20, 21, 150, 280) { $lines[$line] = $lines[$line].Replace('wrapping_mul', 'saturating_mul') }
            [IO.File]::WriteAllText((Join-Path $folder ('part{0:00}.rs' -f $part)), ($lines -join "`n") + "`n")
            & $commit ('Gate: change part {0:00}' -f $part)
        }
        for ($line = 40; $line -lt 50000; $line += 100) { $long[$line] = $long[$line].Replace('round', 'roundUp') }
        [IO.File]::WriteAllText((Join-Path $folder 'long.ts'), ($long -join "`n") + "`n")
        & $commit 'Gate: change the long file'
        foreach ($part in 1, 2) { [IO.File]::AppendAllText((Join-Path $folder ('part{0:00}.rs' -f $part)), "// more`n") }
        Git $new add gate/part01.rs
        Rename-Item $new $rust
    }
    $count = [int](& git.exe -C $rust rev-list --count HEAD)
    if ($count -lt 100000) { throw "rust has only $count commits" }
    [IO.File]::WriteAllText((Join-Path $World 'ready'), "rust $count $(& git.exe -C $rust rev-parse HEAD)`nripgrep $(& git.exe -C $ripgrep rev-parse HEAD)`n")
} finally {
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
}
