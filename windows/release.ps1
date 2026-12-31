# Builds the installers for a GitHub release, for x64 and ARM64, with a file of checksums.
# Needs the .NET 10 SDK or later and Windows; Rtsp/build.sh has to have run once.
#   .\release.ps1            both
#   .\release.ps1 -Arch x64  only that one
param([ValidateSet('x64', 'arm64')][string[]]$Arch = @('x64', 'arm64'))
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

function Invoke-Step([scriptblock]$Step) {
    & $Step
    if ($LASTEXITCODE) { throw "This failed: $Step" }
}

foreach ($a in $Arch) {
    if (-not (Test-Path "Rtsp/win-$a/RTSPReader.dll")) { throw 'First run this in WSL: windows/Rtsp/build.sh' }
}
$version = ([xml](Get-Content Directory.Build.props)).Project.PropertyGroup.Version
Invoke-Step { dotnet restore Installer --verbosity quiet }
$packages = (dotnet nuget locals global-packages --list) -replace '^global-packages: ', ''
$compiler = Get-ChildItem (Join-Path $packages 'tools.innosetup/7.1.1') -Recurse -Filter ISCC.exe | Select-Object -First 1 -ExpandProperty FullName

New-Item -ItemType Directory -Force dist | Out-Null
foreach ($a in $Arch) {
    $files = Join-Path $PSScriptRoot "build/win-$a"
    if (Test-Path $files) { Remove-Item -Recurse -Force $files }
    Invoke-Step { dotnet publish App -c Release "-p:Platform=$a" -o $files --verbosity quiet }
    Invoke-Step { & $compiler /Q "/DVersion=$version" "/DArch=$a" "/DFiles=$files" "/DOut=$PSScriptRoot\dist" Installer/PiPup-desktop.iss }
}

$made = Get-ChildItem dist -Filter "PiPup-desktop-$version-windows-*.exe"
# plain line ends, or sha256sum -c finds no such files
$sums = $made | Get-FileHash -Algorithm SHA256 | ForEach-Object { "$($_.Hash.ToLower())  $(Split-Path -Leaf $_.Path)`n" }
Set-Content "dist/PiPup-desktop-$version-windows-SHA256SUMS.txt" (-join $sums) -NoNewline
foreach ($file in $made) {
    $signature = (Get-AuthenticodeSignature $file.FullName).Status
    '{0}: {1:N0} MB, {2}' -f $file.Name, ($file.Length / 1MB), ($signature -eq 'Valid' ? 'signed' : 'not signed')
}
