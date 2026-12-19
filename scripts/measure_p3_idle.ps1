param(
    [Parameter(Mandatory = $true)][string]$FixturePath,
    [int]$DesktopProcessId
)

$ErrorActionPreference = 'Stop'
$fixture = (Resolve-Path -LiteralPath $FixturePath).Path
$target = (Resolve-Path -LiteralPath (Join-Path $fixture 'AigisType.exe')).Path
if (-not $PSBoundParameters.ContainsKey('DesktopProcessId')) {
    $timings = Join-Path $fixture 'data/default/diagnostic-timings.csv'
    $DesktopProcessId = [int]((Get-Content -LiteralPath $timings -Tail 1).Split(',')[0])
}

function Read-AigisDesktopSample {
    $main = Get-Process -Id $DesktopProcessId
    if ($main.Path -ne $target) { throw 'Unexpected AigisType process' }
    $descendants = @($DesktopProcessId)
    $webviews = @(Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe'")
    do {
        $prior = $descendants.Count
        foreach ($child in $webviews) {
            if ($child.ParentProcessId -in $descendants -and $child.ProcessId -notin $descendants) {
                $descendants += $child.ProcessId
            }
        }
    } while ($descendants.Count -ne $prior)
    $processes = @(Get-Process -Id $descendants)
    [PSCustomObject]@{
        At = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
        Processes = @($processes.Id | Sort-Object)
        Cpu = ($processes | Measure-Object -Property CPU -Sum).Sum
        WorkingSet = ($processes | Measure-Object -Property WorkingSet64 -Sum).Sum
        MainSet = $main.WorkingSet64
    }
}

$samples = @(Read-AigisDesktopSample)
for ($sample = 1; $sample -le 6; $sample++) {
    Start-Sleep -Seconds 10
    $samples += Read-AigisDesktopSample
}
$seconds = ($samples[-1].At - $samples[0].At) / 1000
$initial = $samples[0].Processes -join ','
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
[PSCustomObject]@{
    Seconds = [Math]::Round($seconds, 2)
    CpuModel = $cpu.Name
    LogicalProcessors = $cpu.NumberOfLogicalProcessors
    CpuPercentOfOneCore = [math]::Round(100 * ($samples[-1].Cpu - $samples[0].Cpu) / $seconds, 3)
    ProcessSetStable = @($samples | Where-Object { ($_.Processes -join ',') -ne $initial }).Count -eq 0
    ProcessCount = $samples[-1].Processes.Count
    MainWorkingSetMiB = [Math]::Round(($samples | Measure-Object -Property MainSet -Average).Average / 1MB, 1)
    SumWorkingSetMiB = [Math]::Round(($samples | Measure-Object -Property WorkingSet -Average).Average / 1MB, 1)
} | ConvertTo-Json
