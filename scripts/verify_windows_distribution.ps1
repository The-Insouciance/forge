# Verify an already-built Forge ZIP using only Windows PowerShell and inbox Windows tools.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-f]{40}\z')][string]$Source,
    [Parameter(Mandatory)][ValidateSet('x64', 'arm64')][string]$Architecture,
    [ValidateNotNullOrEmpty()][string]$CleanImage
)

$ErrorActionPreference = 'Stop'
$expectedProcess = @{ x64 = 'AMD64'; arm64 = 'ARM64' }[$Architecture]
$expectedCpu = @{ x64 = 9; arm64 = 12 }[$Architecture]
$expectedMachine = @{ x64 = 0x8664; arm64 = 0xAA64 }[$Architecture]
$target = @{ x64 = 'x86_64-pc-windows-msvc'; arm64 = 'aarch64-pc-windows-msvc' }[$Architecture]
$processors = @(Get-CimInstance -ClassName Win32_Processor)
if (-not [Environment]::Is64BitProcess -or $env:PROCESSOR_ARCHITECTURE -ne $expectedProcess -or
    $processors.Count -eq 0 -or @($processors | Where-Object Architecture -ne $expectedCpu).Count) {
    throw "Expected native $Architecture Windows and PowerShell, not an emulated process."
}

function Assert-CleanImage {
    # Guardrails for an independently provisioned stock image, not proof that an arbitrary host is clean.
    if ($env:GITHUB_ACTIONS -eq 'true') {
        throw 'A GitHub Actions runner is not a clean Windows image for this procedure.'
    }
    if (Get-Command rustc.exe, cargo.exe, cl.exe, vswhere.exe -ErrorAction SilentlyContinue) {
        throw 'Rust or Visual Studio tools are available on PATH.'
    }
    $programRoots = @($env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:ProgramW6432)
    foreach ($root in ($programRoots | Where-Object { $_ } | Sort-Object -Unique)) {
        foreach ($name in 'Microsoft Visual Studio', 'Windows Kits', 'Rust') {
            if (Test-Path -LiteralPath (Join-Path $root $name)) {
                throw "Unexpected developer tools directory: $root\$name"
            }
        }
    }
    if ((Test-Path -LiteralPath (Join-Path $env:USERPROFILE '.cargo')) -or
        (Test-Path -LiteralPath (Join-Path $env:USERPROFILE '.rustup'))) {
        throw 'A user Rust installation is present.'
    }

    foreach ($hive in 'HKLM:\SOFTWARE', 'HKLM:\SOFTWARE\WOW6432Node', 'HKCU:\SOFTWARE') {
        $uninstall = "$hive\Microsoft\Windows\CurrentVersion\Uninstall"
        if (Test-Path -LiteralPath $uninstall) {
            foreach ($product in (Get-ChildItem -LiteralPath $uninstall | Get-ItemProperty)) {
                if ($product.DisplayName -match 'Visual C\+\+.*Redistributable|Visual Studio|^Rust( |$)') {
                    throw "Unexpected installed product: $($product.DisplayName)"
                }
            }
        }
        $runtimes = "$hive\Microsoft\VisualStudio\14.0\VC\Runtimes"
        if (Test-Path -LiteralPath $runtimes) {
            if (Get-ChildItem -LiteralPath $runtimes | Get-ItemProperty | Where-Object Installed -eq 1) {
                throw 'Visual C++ Redistributable runtime registration is present.'
            }
        }
    }
    foreach ($directory in 'System32', 'SysWOW64', 'SysArm32') {
        $path = Join-Path $env:SystemRoot $directory
        if (Test-Path -LiteralPath $path) {
            # The inbox UCRT is not an external Visual C++ Redistributable.
            $redist = Get-ChildItem -LiteralPath $path -File | Where-Object {
                $_.Name -match '^(vcruntime|msvcp|concrt|vccorlib|mfc)140.*\.dll$'
            }
            if ($redist) {
                throw "Potential external VC runtime files in ${path}: $($redist.Name -join ', ')"
            }
        }
    }
}

function Invoke-Forge([string[]]$Arguments, [int]$ExpectedExit = 0) {
    $start = [Diagnostics.ProcessStartInfo]::new($binary, ($Arguments -join ' '))
    $start.WorkingDirectory = $fixture
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = [Text.Encoding]::UTF8
    $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    $start.EnvironmentVariables['Path'] = ''
    # Start-Process -PassThru on Windows PowerShell can lose the exit code
    # when a short-lived process exits before its handle is opened.
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(30000)) {
            $process.Kill()
            throw "Timed out: forge $Arguments"
        }
        $errorText = $stderr.GetAwaiter().GetResult()
        if ($process.ExitCode -ne $ExpectedExit -or $errorText) {
            throw "forge $Arguments exited $($process.ExitCode) (expected $ExpectedExit): $errorText"
        }
        return $stdout.GetAwaiter().GetResult().Replace("`r`n", "`n")
    } finally {
        $process.Dispose()
    }
}

$os = Get-CimInstance -ClassName Win32_OperatingSystem
$ubr = (Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').UBR
Write-Host "Native OS: $($os.Caption) $($os.Version).$ubr ($Architecture)"
if ($CleanImage) {
    Assert-CleanImage
    Write-Host "Clean image provenance (operator supplied): $CleanImage"
} else {
    Write-Host 'Hosted/build-system smoke only; clean Windows execution has not been verified.'
}

$Archive = (Resolve-Path -LiteralPath $Archive).Path
$name = [IO.Path]::GetFileName($Archive)
$number = '(?:0|[1-9][0-9]*)'
$versionPattern = "$number\.$number\.$number(?:-beta\.$number)?"
if ($name -cnotmatch ('\Ainsouciance-forge-(' + $versionPattern + ')-' + $target + '\.zip\z')) {
    throw "Unexpected archive name: $name"
}
$version = $Matches[1]
$digest = (Get-FileHash -LiteralPath $Archive -Algorithm SHA256).Hash.ToLowerInvariant()
if ([IO.File]::ReadAllText("$Archive.sha256") -cne "$digest  $name`n") {
    throw 'Archive SHA-256 or checksum filename does not match.'
}

$scratch = Join-Path ([IO.Path]::GetTempPath()) ("forge-windows-" + [guid]::NewGuid())
New-Item -Path $scratch -ItemType Directory | Out-Null
try {
    $extracted = Join-Path $scratch 'archive'
    Expand-Archive -LiteralPath $Archive -DestinationPath $extracted
    if (Get-ChildItem -LiteralPath $extracted -Filter '*.dll' -File -Recurse) {
        throw 'A standalone candidate should not bundle DLLs.'
    }
    $info = Get-Content -LiteralPath (Join-Path $extracted 'BUILD-INFO.txt')
    foreach ($line in "Package: insouciance-forge", "Version: $version", "Source: $Source", "Target: $target") {
        if (@($info | Where-Object { $_ -ceq $line }).Count -ne 1) {
            throw "Archive metadata does not identify $line"
        }
    }
    $binary = Join-Path $extracted 'forge.exe'
    $exeDigest = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash.ToLowerInvariant()
    if (@($info | Where-Object { $_ -ceq "Executable SHA-256: $exeDigest" }).Count -ne 1) {
        throw 'Extracted executable SHA-256 does not match BUILD-INFO.txt.'
    }

    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($binary))
    try {
        if ($reader.ReadUInt16() -ne 0x5A4D) { throw 'Missing MZ header.' }
        $reader.BaseStream.Position = 0x3C
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne $expectedMachine) {
            throw "Expected native $Architecture PE machine."
        }
        $reader.BaseStream.Position += 18
        if ($reader.ReadUInt16() -ne 0x20B) { throw 'Expected PE32+.' }
    } finally {
        $reader.Dispose()
    }

    Write-Host "Source: $Source; target: $target"
    $info | Where-Object { $_ -match '^GitHub Actions run: [0-9]+, attempt: [0-9]+$' } | Write-Host
    Write-Host "Archive SHA-256: $digest  $name"
    Write-Host "Executable SHA-256: $exeDigest"
    $fixture = Join-Path $scratch 'fixture'
    New-Item -Path $fixture -ItemType Directory | Out-Null
    [IO.File]::WriteAllText((Join-Path $fixture 'Cargo.toml'), "[package]`nrust-version = '1.85'`n")
    if ((Invoke-Forge -Arguments '--version') -cne "forge $version`n" -or
        (Invoke-Forge -Arguments '--help') -notmatch 'Usage: forge \[OPTION\]' -or
        (Invoke-Forge -Arguments 'inspect') -notmatch '(?m)^    - Cargo\.toml$' -or
        (Invoke-Forge -Arguments 'requirements') -notmatch '(?m)^  Rust >= 1\.85\.0$' -or
        (Invoke-Forge -Arguments 'doctor','--rustc-version','1.85.0') -notmatch 'meets the declared minimum' -or
        (Invoke-Forge -Arguments 'doctor','--rustc-version','1.84.0' -ExpectedExit 3) -notmatch 'falls below the declared minimum') {
        throw 'Unexpected output from the extracted Forge CLI.'
    }
    if ($CleanImage) {
        Write-Host 'Native clean Windows archive execution passed.'
    } else {
        Write-Host 'Native build-system Windows archive execution passed (not a clean image).'
    }
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
