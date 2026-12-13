# Build first with cargo build --locked -p iron-ruby-endpoint --release.
$ErrorActionPreference = 'Stop'
$binary = Resolve-Path "$PSScriptRoot/../../target/release/iron-ruby-endpoint.exe"
$folder = New-Item -Type Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid()))
$copy = Copy-Item -LiteralPath $binary -Destination $folder.FullName -PassThru
$server = $null
try {
    $socket = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $socket.Start()
    $port = $socket.LocalEndpoint.Port
    $socket.Stop()
    $server = Start-Process -FilePath $copy.FullName -WorkingDirectory $folder.FullName -WindowStyle Hidden -PassThru -Environment @{
        IRON_RUBY_PORT = "$port"
        PATH = "$env:SystemRoot\System32"
    }
    $url = "http://127.0.0.1:$port/total?nums="
    for ($i=0; $i -lt 80 -and !$server.HasExited; $i++) {
        try {
            $reply = Invoke-RestMethod ($url + '%5B2,-3,5%5D') -TimeoutSec 2
            break
        } catch { Start-Sleep -Milliseconds 100 }
    }
    if ($server.HasExited -or $reply.result -ne 7) { throw 'Release did not serve the expected result.' }
    foreach ($inputCase in 'bad','%5B2147483647,1%5D') {
        $response = Invoke-WebRequest ($url + $inputCase) -SkipHttpErrorCheck -TimeoutSec 2
        if ($response.StatusCode -ne 400) { throw 'Expected HTTP 400.' }
    }
    Write-Output 'Standalone release served 7 and rejected malformed input and overflow.'
} finally {
    if ($server -and !$server.HasExited) { $server.Kill(); $server.WaitForExit() }
    Remove-Item -LiteralPath $copy.FullName
    Remove-Item -LiteralPath $folder.FullName
}
