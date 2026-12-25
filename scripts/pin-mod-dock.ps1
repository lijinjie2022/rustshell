# Pins a mod's window to the dock: one click on the icon opens that window.
#
# The dock shows the Windows taskbar's pins, which are .lnk files in the TaskBar folder. A mod window, however, lives
# inside rs-launcher.exe (a script asks for it and the launcher creates it), so a shortcut cannot point at it: it would
# only start a second launcher, which sees the running one and goes away. `rs-launcher.exe --show <title>` is the way in:
# it leaves the title in %LOCALAPPDATA%\RustShell\mod-show.txt and posts WM_MODSHOW to the launcher, which opens the window.
#
# The pin must not point at rs-launcher.exe itself: the dock groups a pin with the windows of its exe, so the running
# launcher would count as "already open" and a click would only raise its invisible window. rs-mod-show.exe (installed
# beside the launcher from payload.txt) has no windows of its own, so every click launches it.
#
#   .\scripts\pin-mod-dock.ps1 -Title 计算器 -Icon 'C:\Program Files\rscalc\rscalc.ico'
param(
    [Parameter(Mandatory = $true)][string]$Title,
    # the icon the dock shows; without one the shortcut gets the generic exe icon
    [string]$Icon = '',
    # the name of the icon in the dock and of the pin file
    [string]$Name = '',
    [string]$InstallDir = (Join-Path $env:ProgramFiles 'rs-search')
)

$ErrorActionPreference = 'Stop'
if (-not $Name) { $Name = $Title }

$helper = Join-Path $InstallDir 'rs-mod-show.exe'
$launcher = Join-Path $InstallDir 'rs-launcher.exe'
if (-not (Test-Path -LiteralPath $launcher)) { throw "rs-launcher.exe is not in $InstallDir" }
# an install from payload.txt puts the helper there; without one (an older install) a copy of the launcher serves: it only
# ever runs `--show`, which writes the request and exits
if (-not (Test-Path -LiteralPath $helper)) {
    Copy-Item -LiteralPath $launcher -Destination $helper -Force
    Write-Host "copied $launcher -> $helper"
}

$pins = Join-Path $env:APPDATA 'Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar'
$lnk = Join-Path $pins "$Name.lnk"
$shell = New-Object -ComObject WScript.Shell
$s = $shell.CreateShortcut($lnk)
$s.TargetPath = $helper
$s.Arguments = "--show `"$Title`""
$s.WorkingDirectory = $InstallDir
$s.Description = "RustShell 模组窗口：$Title"
if ($Icon -and (Test-Path -LiteralPath $Icon)) { $s.IconLocation = "$Icon,0" }
$s.Save()
Write-Host "pinned $lnk"

# the bar reads the pins once, at startup: it has to come again for the new icon to show up (rs-shell starts it back up)
Get-Process topbar -ErrorAction SilentlyContinue | Stop-Process -Force
Write-Host 'topbar stopped: it returns in a few seconds with the new pin'
