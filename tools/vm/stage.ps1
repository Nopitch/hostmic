<#
.SYNOPSIS
    Copies a driver package, the release tools, devcon, campaign.ps1, verifier.ps1,
    memory-integrity.ps1 and devfund.ps1 to the test VM, and prints the two commands to run
    there: one that installs them in a folder of their own, one that runs the campaign.

.DESCRIPTION
    Runs on the host, as a member of Hyper-V Administrators (Copy-VMFile needs the VM's Guest
    Service Interface). The package is either a local build
    (target\debug\hostmic_driver_package, target\release\hostmic_driver_package) or one the
    driver CI job published (gh run download <run id> --repo Nopitch/hostmic). The tools are
    built with:

        cargo build --release -p hostmic-test-host -p hostmic-capture-check -p hostmic-measure -p hostmic-handle-check -p hostmic-ioctl-fuzz -p hostmic-ctl

    The files run elevated in the VM, so they must be where only administrators and the system
    can write: C:\Windows\hostmic. Copy-VMFile cannot write there ("Access is denied", seen in
    the test VM, cause unknown), only to folders such as C:\hostmic-transfer, whose files every
    authenticated user of the VM can modify. Nothing may run from that one. The first command
    printed, run elevated in the VM, copies the files to C:\Windows\hostmic, then checks there
    the SHA-256 of each one against manifest.csv, and that of manifest.csv against the value the
    command holds: neither the check nor what it expects comes from C:\hostmic-transfer. A file
    that differs is deleted and stops the command: then do not run the campaign.

.PARAMETER Package
    The folder holding hostmic_driver.sys, .inf, .cat and WDRLocalTestCert.cer.

.PARAMETER Tools
    The folder holding the release tools (default: target\release of this repository).

.PARAMETER Name
    The folder's name under C:\Windows\hostmic in the VM (default: the date and time).

.PARAMETER VMName
    The test VM (default hostmic-test).

.PARAMETER Devcon
    devcon.exe (default: the newest x64 one of the installed WDK).

.PARAMETER DevFund
    Also copies the WDK's Device Fundamentals tests, TAEF and the WDTF installers into
    C:\Windows\hostmic\devfund in the VM (devfund.ps1 uses them): once per VM, after which packages are
    staged without it. Copying them again while TAEF's service runs would meet locked files.

.PARAMETER Kit
    The WDK's Testing folder (default: the installed WDK's).
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$Package,
    [string]$Tools = (Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'target\release'),
    [ValidatePattern('^[A-Za-z0-9][A-Za-z0-9._-]*$')]
    [string]$Name = (Get-Date -Format 'yyyyMMdd-HHmmss'),
    [string]$VMName = 'hostmic-test',
    [string]$Devcon,
    [switch]$DevFund,
    [string]$Kit = 'C:\Program Files (x86)\Windows Kits\10\Testing'
)

Set-StrictMode -Version 3
$ErrorActionPreference = 'Stop'

# In the VM: where the files run, and where Copy-VMFile leaves them (see the description).
$GuestRoot = 'C:\Windows\hostmic'
$Transfer = 'C:\hostmic-transfer'

# The files to copy: Source on the host, Path under $GuestRoot (and under $Transfer).
function New-Entry([string]$Source, [string]$Path) {
    [pscustomobject]@{ Source = (Get-Item -LiteralPath $Source).FullName; Path = $Path }
}

# Every file under $Source, for the folder $Path, keeping the subfolders.
function Get-Tree([string]$Source, [string]$Path) {
    $root = (Get-Item -LiteralPath $Source).FullName.TrimEnd('\')
    foreach ($item in Get-ChildItem -LiteralPath $root -Recurse -File) {
        New-Entry $item.FullName "$Path\$($item.FullName.Substring($root.Length + 1))"
    }
}

function Copy-ToTransfer([string]$Source, [string]$Path) {
    Copy-VMFile -Name $VMName -SourcePath $Source -DestinationPath "$Transfer\$Path" `
        -FileSource Host -CreateFullPath -Force
}

if (-not $Devcon) {
    $Devcon = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\Tools\*\x64\devcon.exe' -ErrorAction SilentlyContinue |
        Sort-Object FullName | Select-Object -Last 1 -ExpandProperty FullName
    if (-not $Devcon) { throw 'devcon.exe not found in the WDK: pass -Devcon' }
}

$files = @()
foreach ($file in 'hostmic_driver.sys', 'hostmic_driver.inf', 'hostmic_driver.cat', 'WDRLocalTestCert.cer') {
    $files += Join-Path $Package $file
}
foreach ($tool in 'test-host', 'capture-check', 'measure', 'handle-check', 'ioctl-fuzz', 'hostmic-ctl') {
    $files += Join-Path $Tools "$tool.exe"
}
$files += $Devcon, (Join-Path $PSScriptRoot 'campaign.ps1'), (Join-Path $PSScriptRoot 'verifier.ps1'),
(Join-Path $PSScriptRoot 'memory-integrity.ps1'), (Join-Path $PSScriptRoot 'devfund.ps1')
foreach ($file in $files) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "missing $file" }
}

$entries = @()
if ($DevFund) {
    # TAEF runs from its folder; the WDTF installers need the runtime cabinets beside them.
    $entries += Get-Tree (Join-Path $Kit 'Runtimes\TAEF\x64') 'devfund\taef'
    foreach ($item in Get-ChildItem -LiteralPath (Join-Path $Kit 'Runtimes') -File |
        Where-Object { $_.Extension -eq '.cab' -or $_.Name -match 'x64.*\.msi$' }) {
        $entries += New-Entry $item.FullName "devfund\runtimes\$($item.Name)"
    }
    $entries += Get-Tree (Join-Path $Kit 'Tests\Additional Tests\x64\DevFund') 'devfund\tests'
}
$kitCount = $entries.Count
foreach ($file in $files) {
    $entries += New-Entry $file "$Name\$(Split-Path $file -Leaf)"
}

# Hashed before the copy: a file rebuilt meanwhile fails the check in the VM.
$manifest = New-TemporaryFile
try {
    $entries | Select-Object Path, @{ Name = 'Hash'; Expression = { (Get-FileHash -LiteralPath $_.Source -Algorithm SHA256).Hash } } |
        Export-Csv -LiteralPath $manifest.FullName -NoTypeInformation -Encoding UTF8
    $manifestHash = (Get-FileHash -LiteralPath $manifest.FullName -Algorithm SHA256).Hash
    foreach ($entry in $entries) { Copy-ToTransfer $entry.Source $entry.Path }
    Copy-ToTransfer $manifest.FullName "$Name\manifest.csv"
} finally {
    Remove-Item -LiteralPath $manifest.FullName
}

# Runs in the VM's Windows PowerShell 5.1. On one line and without quotes, backticks, tildes or
# carets: these are dead keys when the command is typed into the VM (docs/test-vm.md). Each file
# is checked after its copy, where no user can change it any more.
$install = '& { param([string]$manifest, [string]$expected) $ErrorActionPreference = [string](echo Stop); ' +
'function Install-File([string]$path, [string]$hash) { ' +
"`$to = Join-Path $GuestRoot `$path; " +
'$null = New-Item -ItemType Directory -Force -Path (Split-Path $to); ' +
"Copy-Item -LiteralPath (Join-Path $Transfer `$path) -Destination `$to -Force; " +
'if ((Get-FileHash -LiteralPath $to -Algorithm SHA256).Hash -ne $hash) { ' +
'Remove-Item -LiteralPath $to -Force; throw [string](echo SHA-256 differs so file deleted: $path) } }; ' +
'Install-File $manifest $expected; ' +
"`$files = @(Import-Csv -LiteralPath (Join-Path $GuestRoot `$manifest)); " +
'foreach ($file in $files) { Install-File $file.Path $file.Hash }; ' +
"[string](echo OK: `$files.Count files checked) } $Name\manifest.csv $manifestHash"

# When each file was built: a stale tool or package shows here.
foreach ($file in $files) {
    $item = Get-Item -LiteralPath $file
    '{0,-22} {1:yyyy-MM-dd HH:mm}' -f $item.Name, $item.LastWriteTime
}
"copied     $($files.Count) files and $kitCount Device Fundamentals files to $VMName`:$Transfer"
''
"1. install them in $GuestRoot, in the VM's elevated PowerShell (it must end with OK):"
$install
''
'2. only then, run the campaign:'
"powershell -ExecutionPolicy Bypass -File $GuestRoot\$Name\campaign.ps1"
