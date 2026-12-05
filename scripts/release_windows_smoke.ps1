# SPDX-License-Identifier: Apache-2.0
param(
    [Parameter(Mandatory = $true)][string] $Executable
)

$ErrorActionPreference = 'Stop'
$listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
$listener.Start()
$port = $listener.LocalEndpoint.Port
$listener.Stop()

$oldHost = $env:LENS_HOST
$oldPort = $env:LENS_PORT
$oldEmbedding = $env:LENS_EMBEDDING_BACKEND
$oldReranking = $env:LENS_RERANKING_BACKEND
$oldDevice = $env:LENS_DEVICE
$env:LENS_HOST = '127.0.0.1'
$env:LENS_PORT = "$port"
$env:LENS_EMBEDDING_BACKEND = 'disabled'
$env:LENS_RERANKING_BACKEND = 'disabled'
$env:LENS_DEVICE = 'cpu'
$logDir = Join-Path ([System.IO.Path]::GetTempPath()) ('lens-smoke-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $logDir | Out-Null
$stdout = Join-Path $logDir 'stdout.log'
$stderr = Join-Path $logDir 'stderr.log'
$process = $null
try {
    $process = Start-Process -FilePath (Resolve-Path -LiteralPath $Executable) -WindowStyle Hidden -PassThru `
        -RedirectStandardOutput $stdout -RedirectStandardError $stderr
    $ok = $false
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
        $process.Refresh()
        if ($process.HasExited) {
            throw "Lens exited before the health check (exit code $($process.ExitCode))"
        }
        try {
            $response = Invoke-WebRequest -Uri "http://127.0.0.1:$port/healthz" -NoProxy -TimeoutSec 2 -SkipHttpErrorCheck
            $owner = Get-NetTCPConnection -LocalPort $port -LocalAddress '127.0.0.1' -State Listen -ErrorAction SilentlyContinue
            $process.Refresh()
            if ($response.StatusCode -eq 204 -and $owner.OwningProcess -eq $process.Id -and -not $process.HasExited) {
                $ok = $true
                break
            }
        } catch {
            # A connection or listener lookup can race startup; retry below.
        }
        Start-Sleep -Seconds 1
    }
    if (-not $ok) { throw 'Windows smoke test did not observe Lens health 204' }
    Write-Output 'Windows smoke test passed: the launched process returned HTTP 204.'
} finally {
    if ($null -ne $process) {
        $process.Refresh()
        if (-not $process.HasExited) { Stop-Process -Id $process.Id -ErrorAction SilentlyContinue }
        $process.WaitForExit()
    }
    Write-Output 'Lens stdout:'
    if (Test-Path -LiteralPath $stdout) { Get-Content -LiteralPath $stdout }
    Write-Output 'Lens stderr:'
    if (Test-Path -LiteralPath $stderr) { Get-Content -LiteralPath $stderr }
    $env:LENS_HOST = $oldHost
    $env:LENS_PORT = $oldPort
    $env:LENS_EMBEDDING_BACKEND = $oldEmbedding
    $env:LENS_RERANKING_BACKEND = $oldReranking
    $env:LENS_DEVICE = $oldDevice
}
