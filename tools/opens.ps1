# Installs Printer Buddy on a clean Windows, opens it, and closes it again. The tests run on Linux and never start the
# finished program: a fault that only the finished program has is found here, before anybody gets it.
#   pwsh tools/opens.ps1 <installer> <version>
param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = "Stop"

$p = Start-Process $Setup -ArgumentList "/S" -PassThru -Wait
if ($p.ExitCode) { throw "The installer ended with the code $($p.ExitCode)." }

$exe = "$env:LOCALAPPDATA\Printer Buddy\printer-buddy.exe"
$env:PRINTER_BUDDY_DATA = Join-Path ([IO.Path]::GetTempPath()) "printer-buddy-$PID"
$log = "$env:PRINTER_BUDDY_DATA\logs\technical.log"
$app = Start-Process $exe -PassThru
$null = $app.Handle # without this, the code at the end is lost

function Alive($when) {
    if ($app.HasExited) { throw ("Printer Buddy ended by itself {0}, with the code 0x{1:X8}." -f $when, $app.ExitCode) }
}

# Its own window, and not only a message that it could not start: those have the same title, so the log has to agree.
foreach ($i in 1..60) {
    Start-Sleep 1
    Alive "while it opened"
    $app.Refresh()
    $started = (Test-Path $log) -and (Select-String -Path $log -SimpleMatch "version $Version" -Quiet)
    if ($started -and $app.MainWindowHandle -ne 0) { break }
}
if (-not $started) { throw "Printer Buddy did not note the start of version $Version in its log." }
if ($app.MainWindowHandle -eq 0) { throw "Printer Buddy opened no window." }
Start-Sleep 10
Alive "soon after it opened"
if (-not (Get-Process msedgewebview2 -ErrorAction SilentlyContinue)) { throw "The window shows no page." }

$null = Start-Process $exe -ArgumentList "--quit" -PassThru
if (-not $app.WaitForExit(20000)) { throw "Printer Buddy did not close." }
Get-Content $log
if ($app.ExitCode) { throw ("Printer Buddy closed with the code 0x{0:X8}." -f $app.ExitCode) }
"Printer Buddy $Version opens and closes."
