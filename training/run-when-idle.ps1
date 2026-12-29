# Runs a program in the background and freezes it while other programs,
# such as a video renderer or a chess game, need the processor. It continues by
# itself afterwards, exactly where it was. Also asks Windows not to go to sleep
# until the program ends.
$ErrorActionPreference = 'Stop'

# Share of the whole processor used by other programs, in percent. Windows services do not count, because some
# of them keep working in the background for hours.
$pauseAt = 10       # freeze when the average of the last 20 seconds reaches this
$resumeAt = 6       # continue when the average of the last 60 seconds is below this
$step = 5           # seconds between two measurements
$pauseSamples = 4
$resumeSamples = 12

$program, $rest = $args
$native = Add-Type -PassThru -Namespace Training -Name Native -MemberDefinition @'
[DllImport("kernel32.dll")]
public static extern uint SetThreadExecutionState(uint flags);
[DllImport("ntdll.dll")]
public static extern int NtSuspendProcess(IntPtr process);
[DllImport("ntdll.dll")]
public static extern int NtResumeProcess(IntPtr process);
'@

function Write-Status($text) {
    Write-Host ("{0}  {1}" -f (Get-Date -Format 'HH:mm:ss'), $text)
}

# Processor time used so far by each program. Windows services run
# in session 0.
function Get-Usage($except) {
    $usage = @{}
    foreach ($p in Get-Process) {
        if ($p.SessionId -eq 0 -or $p.Id -eq $except) { continue }
        try {
            $key = "$($p.Id) $($p.StartTime.Ticks)"
            $usage[$key] = @($p.ProcessName, $p.TotalProcessorTime.TotalSeconds)
        } catch {}
    }
    $usage
}

# ES_CONTINUOUS and ES_SYSTEM_REQUIRED
if ($native::SetThreadExecutionState([uint32]2147483649) -eq 0) {
    Write-Host "Could not ask Windows to stay awake. The games run anyway."
}

$info = New-Object System.Diagnostics.ProcessStartInfo
$info.FileName = (Resolve-Path -LiteralPath $program).ProviderPath
$info.Arguments = ($rest | ForEach-Object { '"{0}"' -f $_ }) -join ' '
$info.WorkingDirectory = (Get-Location).ProviderPath
$info.UseShellExecute = $false
$child = [System.Diagnostics.Process]::Start($info)
$handle = $child.Handle
try { $child.PriorityClass = 'BelowNormal' } catch {}

$paused = $false
$samples = New-Object System.Collections.Generic.List[double]
$byName = @{}
try {
    $last = Get-Usage $child.Id
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    while (-not $child.WaitForExit($step * 1000)) {
        $now = Get-Usage $child.Id
        $available = $clock.Elapsed.TotalSeconds * [Environment]::ProcessorCount
        $clock.Restart()
        $used = 0.0
        foreach ($key in $now.Keys) {
            $name, $seconds = $now[$key]
            # A program that started since the last measurement counts in full.
            if ($last.ContainsKey($key)) { $seconds -= $last[$key][1] }
            $used += $seconds
            $byName[$name] = [double]$byName[$name] + $seconds
        }
        $last = $now
        $samples.Add(100 * $used / $available)

        $needed = if ($paused) { $resumeSamples } else { $pauseSamples }
        while ($samples.Count -gt $needed) { $samples.RemoveAt(0) }
        if ($samples.Count -lt $needed) { continue }
        $others = ($samples | Measure-Object -Average).Average

        if (-not $paused -and $others -ge $pauseAt) {
            if ($native::NtSuspendProcess($handle) -eq 0) {
                $paused = $true
                $samples.Clear()
                $busiest = ($byName.GetEnumerator() | Sort-Object Value -Descending | Select-Object -First 1).Key
                Write-Status ("Paused: other programs use {0:n0} % of the processor, mostly {1}." -f $others, $busiest)
            }
        } elseif ($paused -and $others -lt $resumeAt) {
            if ($native::NtResumeProcess($handle) -eq 0) {
                $paused = $false
                $samples.Clear()
                Write-Status "The processor is free again, continuing."
            }
        }
        # Names only need to cover the recent past.
        foreach ($name in @($byName.Keys)) { $byName[$name] *= 0.7 }
    }
} finally {
    # Never leave a frozen or unwatched program behind. Finished games are saved.
    if (-not $child.HasExited) { $child.Kill() }
}
exit $child.ExitCode
