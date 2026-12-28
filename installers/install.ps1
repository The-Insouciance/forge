#Requires -Version 7.4
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)]
    [ValidateSet('install', 'update', 'rollback', 'reinstall', 'uninstall')]
    [string]$Action,
    [string]$Version,
    [string]$Root = (Join-Path ([Environment]::GetFolderPath('UserProfile')) '.insouciance-forge'),
    [string]$Archive,
    [string]$Sha256
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$Package = 'insouciance-forge'
$VersionPattern = '(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}'
$DigestPattern = '[a-f0-9]{64}'
$AssetLimit = 64MB
$ContentLimit = 128MB

function Assert-That($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Get-Target([string]$Architecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()) {
    switch ($Architecture) {
        'X64' { 'x86_64-pc-windows-msvc' }
        'Arm64' { 'aarch64-pc-windows-msvc' }
        default { throw 'Unsupported Windows architecture.' }
    }
}

function Get-Attributes([string]$Path) {
    try { [IO.File]::GetAttributes($Path) }
    catch [IO.FileNotFoundException], [IO.DirectoryNotFoundException] { $null }
}

function Assert-Directory([string]$Path, [bool]$Create = $true) {
    if ($Create -and $null -eq (Get-Attributes $Path)) { $null = [IO.Directory]::CreateDirectory($Path) }
    $attributes = Get-Attributes $Path
    Assert-That (($attributes -band [IO.FileAttributes]::Directory) -and
        -not ($attributes -band [IO.FileAttributes]::ReparsePoint)) "Unsafe directory: $Path"
}

function Assert-PrivateDirectory([string]$Path) {
    $acl = Get-Acl -LiteralPath $Path
    $owner = $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value
    Assert-That ($owner -in $trustedOwners) "Unexpected directory owner: $Path"
    # This mask includes write/create, delete/delete-child, ownership and ACL changes.
    $mutation = [Security.AccessControl.FileSystemRights]'Write, Delete, DeleteSubdirectoriesAndFiles, ChangePermissions, TakeOwnership'
    foreach ($rule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        $principal = $rule.IdentityReference.Value
        # OWNER RIGHTS applies to this object's owner, already checked above.
        if ($rule.AccessControlType -eq 'Allow' -and ([int]$rule.FileSystemRights -band ([int]$mutation -bor 0x50000000)) -and
            $principal -ne 'S-1-3-4' -and $principal -notin $trustedOwners) {
            throw "Directory grants write access to an untrusted principal ($principal): $Path"
        }
    }
}

function Open-InstallRoot([string]$Path) {
    # Only the local user profile is supported. Check every ancestor for junctions
    # before creating anything, then check ownership/ACLs inside the profile.
    $profilePath = [Environment]::GetFolderPath('UserProfile')
    Assert-That ([IO.Path]::IsPathFullyQualified($Path) -and $Path -match '\A[A-Za-z]:[\\/]') 'Root must be an absolute local path.'
    $full = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($Path))
    $prefix = $profilePath + '\'
    Assert-That ($full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) 'Root must be a dedicated directory inside your user profile.'
    Assert-That (([IO.DriveInfo]::new([IO.Path]::GetPathRoot($full))).DriveFormat -eq 'NTFS') 'Root must be on NTFS.'
    $ancestor = [IO.DirectoryInfo]::new($profilePath)
    $parents = [Collections.Generic.Stack[string]]::new()
    while ($ancestor) {
        $parents.Push($ancestor.FullName)
        $ancestor = $ancestor.Parent
    }
    foreach ($parent in $parents) { Assert-Directory $parent $false }
    Assert-PrivateDirectory $profilePath
    $directory = $profilePath
    foreach ($part in $full.Substring($prefix.Length).Split('\')) {
        Assert-That ($part -notmatch '[<>:"/\\|?*\x00-\x1f]|[ .]\z' -and
            $part -notmatch '\A(?:CON|PRN|AUX|NUL|COM[0-9¹²³]|LPT[0-9¹²³])(?:\.|\z)') 'Invalid root path component.'
        $directory = [IO.Path]::Combine($directory, $part)
        Assert-Directory $directory
        Assert-PrivateDirectory $directory
    }
    $directory
}

function Test-RegularFile([string]$Path) {
    $attributes = Get-Attributes $Path
    if ($null -eq $attributes) { return $false }
    Assert-That (-not ($attributes -band [IO.FileAttributes]'Directory, ReparsePoint, Device')) "Unsafe file: $Path"
    return $true
}

function Get-Digest([string]$Path) {
    Assert-That (([IO.FileInfo]::new($Path)).Length -le $AssetLimit) "File exceeds size limit: $Path"
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Copy-Bounded($Source, $Destination, [long]$Limit, $Cancellation) {
    $buffer = [byte[]]::new(65536)
    $total = 0L
    while ($true) {
        $count = $Source.ReadAsync($buffer, 0, $buffer.Length, $Cancellation).GetAwaiter().GetResult()
        if ($count -eq 0) { break }
        $total += $count
        Assert-That ($total -le $Limit) 'Archive exceeds size limit.'
        $Destination.Write($buffer, 0, $count)
    }
    return $total
}

function Save-Asset([string]$SourcePath, [string]$Name, [string]$Destination) {
    $mark = $null
    $output = [IO.File]::Open($Destination, 'CreateNew', 'Write', 'None')
    try {
        if ($SourcePath) {
            Assert-That (Test-RegularFile $SourcePath) 'Local archive not found.'
            $inputFile = [IO.File]::OpenRead($SourcePath)
            try {
                $null = Copy-Bounded $inputFile $output $AssetLimit ([Threading.CancellationToken]::None)
                if (Get-Item -LiteralPath $SourcePath -Stream Zone.Identifier -ErrorAction SilentlyContinue) {
                    $stream = [IO.File]::OpenRead("${SourcePath}:Zone.Identifier")
                    try {
                        Assert-That ($stream.Length -le 4096) 'Oversized download mark.'
                        $mark = [byte[]]::new($stream.Length)
                        $stream.ReadExactly($mark, 0, $mark.Length)
                    } finally { $stream.Dispose() }
                }
            } finally { $inputFile.Dispose() }
        } else {
            $uri = [uri]"https://github.com/The-Insouciance/forge/releases/download/v$Version/$Name"
            $handler = [Net.Http.HttpClientHandler]::new()
            $handler.AllowAutoRedirect = $false
            $client = [Net.Http.HttpClient]::new($handler)
            $deadline = [Threading.CancellationTokenSource]::new([TimeSpan]::FromMinutes(3))
            try {
                for ($redirects = 0; ; $redirects++) {
                    Assert-That ($redirects -le 5 -and $uri.Scheme -eq 'https') 'Unsafe release redirect.'
                    $response = $client.GetAsync($uri, 'ResponseHeadersRead', $deadline.Token).GetAwaiter().GetResult()
                    try {
                        if ([int]$response.StatusCode -in 301, 302, 303, 307, 308) {
                            $uri = [uri]::new($uri, $response.Headers.Location)
                            continue
                        }
                        $null = $response.EnsureSuccessStatusCode()
                        $stream = $response.Content.ReadAsStream($deadline.Token)
                        try { $null = Copy-Bounded $stream $output $AssetLimit $deadline.Token }
                        finally { $stream.Dispose() }
                        break
                    } finally { $response.Dispose() }
                }
            } finally {
                $deadline.Dispose()
                $client.Dispose()
            }
            $mark = [Text.Encoding]::ASCII.GetBytes("[ZoneTransfer]`r`nZoneId=3`r`n")
        }
    } finally { $output.Dispose() }
    if ($null -ne $mark) {
        [IO.File]::WriteAllBytes("${Destination}:Zone.Identifier", $mark)
    }
}

function Assert-MemberPath([string]$Name, $Paths) {
    $parts = $Name.Split('/')
    Assert-That ($Name.Length -le 240 -and $parts.Count -le 8) 'Unsafe archive member path.'
    foreach ($part in $parts) {
        Assert-That ($part -cmatch '\A[A-Za-z0-9][A-Za-z0-9_.+-]*\z' -and -not $part.EndsWith('.') -and
            $part -notmatch '\A(?:CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])(?:\.|\z)') 'Unsafe archive member path.'
    }
    Assert-That ($Name -cin 'forge.exe', 'BUILD-INFO.txt', 'LICENSE' -or
        ($parts[0] -ceq 'licenses' -and $parts.Count -gt 1)) 'Unexpected archive member.'
    $path = $parts[0]
    for ($index = 0; $index -lt $parts.Count; $index++) {
        if ($index -gt 0) { $path += '/' + $parts[$index] }
        $leaf = $index -eq $parts.Count - 1
        if ($Paths.ContainsKey($path)) {
            $old = $Paths[$path]
            Assert-That (-not $leaf -and -not $old.Leaf -and $path -ceq $old.Name) 'Duplicate member, case collision, or file/directory conflict.'
        } else {
            $Paths.Add($path, @{ Name = $path; Leaf = $leaf })
        }
    }
}

function Expand-VerifiedAsset([string]$Asset, [string]$Command, [string]$Metadata, [string]$Target) {
    $file = [IO.File]::OpenRead($Asset)
    try {
        # Candidates are single-disk ZIP32 with no archive comment. Bound the
        # central directory before ZipArchive allocates objects for its entries.
        Assert-That ($file.Length -ge 42) 'Truncated ZIP.'
        $file.Position = $file.Length - 42
        $footer = [byte[]]::new(42)
        $file.ReadExactly($footer, 0, $footer.Length)
        $entries = [BitConverter]::ToUInt16($footer, 30)
        $centralSize = [BitConverter]::ToUInt32($footer, 32)
        $centralOffset = [BitConverter]::ToUInt32($footer, 36)
        Assert-That ([BitConverter]::ToUInt32($footer, 20) -eq 0x06054b50 -and
            [BitConverter]::ToUInt32($footer, 0) -ne 0x07064b50 -and
            [BitConverter]::ToUInt32($footer, 24) -eq 0 -and
            [BitConverter]::ToUInt16($footer, 28) -eq $entries -and
            $entries -le 512 -and $centralSize -le 160KB -and
            ([long]$centralOffset + $centralSize) -eq ($file.Length - 22) -and
            [BitConverter]::ToUInt16($footer, 40) -eq 0) 'Invalid ZIP directory or limits exceeded.'
        $file.Position = 0
        $zip = [IO.Compression.ZipArchive]::new($file, 'Read', $true)
        try {
            $paths = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::OrdinalIgnoreCase)
            $total = 0L
            Assert-That ($zip.Entries.Count -eq $entries) 'Too many archive members.'
            foreach ($member in $zip.Entries) {
                Assert-MemberPath $member.FullName $paths
                $kind = ($member.ExternalAttributes -shr 16) -band 0xf000
                Assert-That ($kind -in 0, 0x8000 -and -not ($member.ExternalAttributes -band 0x450)) 'Not a regular ZIP member.'
                Assert-That ($member.Length -ge 0 -and $member.Length -le ($ContentLimit - $total)) 'Archive exceeds size limit.'
                $total += $member.Length
            }
            foreach ($required in 'forge.exe', 'BUILD-INFO.txt', 'LICENSE') {
                Assert-That ($paths.ContainsKey($required)) 'Missing package members.'
            }
            foreach ($member in $zip.Entries) {
                $destination = [IO.Stream]::Null
                if ($member.FullName -ceq 'forge.exe') {
                    Assert-That ($member.Length -gt 0 -and $member.Length -le $AssetLimit) 'Invalid executable size.'
                    $destination = [IO.File]::Open($Command, 'CreateNew', 'Write', 'None')
                } elseif ($member.FullName -ceq 'BUILD-INFO.txt') {
                    Assert-That ($member.Length -le 65536) 'Oversized build metadata.'
                    $destination = [IO.File]::Open($Metadata, 'CreateNew', 'Write', 'None')
                }
                try {
                    $stream = $member.Open()
                    try {
                        $copied = Copy-Bounded $stream $destination $member.Length ([Threading.CancellationToken]::None)
                        Assert-That ($copied -eq $member.Length) 'ZIP member size mismatch.'
                    } finally { $stream.Dispose() }
                } finally {
                    if ($destination -ne [IO.Stream]::Null) { $destination.Dispose() }
                }
            }
        } finally { $zip.Dispose() }
    } finally { $file.Dispose() }

    $fingerprint = Get-Digest $Command
    $lines = [IO.File]::ReadAllLines($Metadata)
    $fields = @{ Package = $Package; Version = $Version; Target = $Target; 'Executable SHA-256' = $fingerprint }
    foreach ($label in $fields.Keys) {
        $prefix = "${label}: "
        $selected = @($lines | Where-Object { $_.StartsWith($prefix, [StringComparison]::Ordinal) })
        Assert-That ($selected.Count -eq 1 -and $selected[0] -ceq "$prefix$($fields[$label])") "Build metadata does not match $label."
    }
    return $fingerprint
}

function Clear-Stage([string]$Path) {
    if ($null -eq (Get-Attributes $Path)) { return }
    Assert-Directory $Path $false
    Assert-PrivateDirectory $Path
    foreach ($entry in [IO.Directory]::EnumerateFileSystemEntries($Path)) {
        Assert-That (([IO.Path]::GetFileName($entry)) -in 'asset', 'command', 'build-info' -and
            (Test-RegularFile $entry)) 'Unexpected installer staging content.'
        [IO.File]::Delete($entry)
    }
    [IO.Directory]::Delete($Path)
}

function Invoke-Transaction([string]$Directory, [string]$Target) {
    $stage = Join-Path $Directory '.insouciance-forge-stage'
    Clear-Stage $stage
    $bin = Join-Path $Directory 'bin'
    $versions = Join-Path $Directory 'versions'
    $claims = Join-Path $Directory 'claims'
    foreach ($child in $bin, $versions, $claims) {
        Assert-Directory $child
        Assert-PrivateDirectory $child
    }
    $active = Join-Path $bin "$Package.exe"
    $hasActive = Test-RegularFile $active
    if ($hasActive) {
        $activeDigest = Get-Digest $active
        Assert-That (Test-RegularFile (Join-Path $claims $activeDigest)) 'Refusing to replace or remove an unrelated command.'
    }

    $archives = @{}
    foreach ($file in [IO.Directory]::EnumerateFileSystemEntries($versions)) {
        $filename = [IO.Path]::GetFileName($file)
        Assert-That ($filename -cmatch "\A($VersionPattern)-($DigestPattern)\.zip\z" -and
            (Test-RegularFile $file) -and -not $archives.ContainsKey($Matches[1])) 'Unexpected entry in Forge version cache.'
        $archives[$Matches[1]] = @{ Path = $file; Digest = $Matches[2] }
    }
    if ($Action -eq 'uninstall') {
        if ($hasActive) { [IO.File]::Delete($active) }
        foreach ($entry in $archives.Values) { [IO.File]::Delete($entry.Path) }
        foreach ($claim in [IO.Directory]::EnumerateFileSystemEntries($claims)) {
            Assert-That (([IO.Path]::GetFileName($claim)) -cmatch "\A$DigestPattern\z" -and
                (Test-RegularFile $claim)) 'Invalid ownership record.'
            [IO.File]::Delete($claim)
        }
        Write-Output 'Forge uninstalled.'
        return
    }

    $old = $archives[$Version]
    $cached = $Action -eq 'rollback' -or ($Action -eq 'reinstall' -and -not $Archive -and -not $Sha256)
    $sourcePath = $null
    $expected = $Sha256.ToLowerInvariant()
    $name = "$Package-$Version-$Target.zip"
    if ($cached) {
        Assert-That ($null -ne $old) 'Requested version is not retained.'
        $sourcePath = $old.Path
        $expected = $old.Digest
    } elseif ($Archive) {
        $sourcePath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Archive)
        Assert-That ([IO.Path]::GetFileName($sourcePath) -ceq $name) "Expected archive named $name."
    }
    if ($old) {
        Assert-That ($old.Digest -ceq $expected) 'Retained version is pinned to a different archive digest.'
    }

    Assert-Directory $stage
    try {
        $asset = Join-Path $stage 'asset'
        $command = Join-Path $stage 'command'
        Save-Asset $sourcePath $name $asset
        Assert-That ((Get-Digest $asset) -ceq $expected) 'Archive SHA-256 mismatch.'
        $fingerprint = Expand-VerifiedAsset $asset $command (Join-Path $stage 'build-info') $Target
        $markSource = $asset
        if (-not (Get-Item -LiteralPath $asset -Stream Zone.Identifier -ErrorAction SilentlyContinue) -and
            $old -and (Get-Item -LiteralPath $old.Path -Stream Zone.Identifier -ErrorAction SilentlyContinue)) {
            $markSource = $old.Path
        }
        if (Get-Item -LiteralPath $markSource -Stream Zone.Identifier -ErrorAction SilentlyContinue) {
            $mark = [IO.File]::ReadAllBytes("${markSource}:Zone.Identifier")
            Assert-That ($mark.Length -le 4096) 'Oversized download mark.'
            [IO.File]::WriteAllBytes("${command}:Zone.Identifier", $mark)
            if ($markSource -ne $asset) { [IO.File]::WriteAllBytes("${asset}:Zone.Identifier", $mark) }
        }
        if (-not $cached) {
            [IO.File]::Move($asset, (Join-Path $versions "$Version-$expected.zip"), $true)
        }
        $claim = Join-Path $claims $fingerprint
        if (-not (Test-RegularFile $claim)) {
            [IO.File]::Open($claim, 'CreateNew', 'Write', 'None').Dispose()
        }
        # Same-volume NTFS replacement; an in-use exe can cause a safe failure.
        try { [IO.File]::Move($command, $active, $hasActive) }
        catch [IO.IOException], [UnauthorizedAccessException] {
            throw "Could not activate Forge. Close running Forge processes and retry. $($_.Exception.Message)"
        }
        Write-Output "Forge ${Version}: $active"
    } finally { Clear-Stage $stage }
}

Assert-That $IsWindows 'This installer requires Windows.'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$trustedOwners = @($identity.User.Value, 'S-1-5-18', 'S-1-5-32-544')
$identity.Dispose()
$target = $null
if ($Action -eq 'uninstall') {
    Assert-That (-not ($Version -or $Archive -or $Sha256)) 'Uninstall does not accept a version or asset.'
} else {
    Assert-That ($Version -cmatch "\A$VersionPattern\z") 'Provide -Version MAJOR.MINOR.PATCH.'
    $target = Get-Target
    if ($Action -eq 'rollback') {
        Assert-That (-not ($Archive -or $Sha256)) 'Rollback uses only a retained archive.'
    } elseif ($Action -in 'install', 'update' -or $Archive -or $Sha256) {
        Assert-That ($Sha256.ToLowerInvariant() -cmatch "\A$DigestPattern\z") 'Provide a trusted 64-digit -Sha256 pin.'
    }
}

$installRoot = Open-InstallRoot $Root
$lockPath = Join-Path $installRoot '.insouciance-forge-install-v1.lock'
if (-not (Test-RegularFile $lockPath)) {
    foreach ($entry in [IO.Directory]::EnumerateFileSystemEntries($installRoot)) {
        Assert-That ($entry -eq $lockPath) 'Installation root is not empty.'
    }
}
try { $lock = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None') }
catch [IO.IOException] { throw 'Cannot lock installation: another Forge installer may be running.' }
try {
    Assert-That ($lock.Length -eq 0) 'Invalid installer lock.'
    Invoke-Transaction $installRoot $target
} finally { $lock.Dispose() }
