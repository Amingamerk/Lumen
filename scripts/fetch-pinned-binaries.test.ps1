# Offline tests for the pinned binary downloader. Run: pwsh -NoProfile -File scripts/fetch-pinned-binaries.test.ps1
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0
. (Join-Path $PSScriptRoot 'fetch-pinned-binaries.ps1')
$script:failed = 0
$script:passed = 0
function Test-Case([string]$Name, [scriptblock]$Body) { try { & $Body; $script:passed++; Write-Host "ok   $Name" } catch { $script:failed++; Write-Host "FAIL $Name"; Write-Host "     $($_.Exception.Message)" } }
function Assert([bool]$Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Assert-Throws([scriptblock]$Body) { try { & $Body | Out-Null } catch { return }; throw 'expected an error' }
function New-TestManifest([string]$Source, [string]$Hash) { @{ artifacts = @(@{ name = 'sample'; version = '1'; url = ([uri]$Source).AbsoluteUri; sha256 = $Hash; file = 'sample.bin' }) } | ConvertTo-Json -Depth 4 }
function New-TestDir { $d = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString('N')); New-Item -ItemType Directory -Path $d | Out-Null; $d }

Test-Case 'clean local fetch verifies the download' {
    $d = New-TestDir; try { $source = Join-Path $d 'source.bin'; [IO.File]::WriteAllText($source, 'good'); $hash = (Get-FileHash $source -Algorithm SHA256).Hash; $manifest = Join-Path $d 'manifest.json'; New-TestManifest $source $hash | Set-Content $manifest; $dest = Join-Path $d 'out'; & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest; Assert (Test-Path "$dest/sample.bin") 'download missing' } finally { Remove-Item $d -Recurse -Force }
}
Test-Case 'second run is idempotent and does not download' {
    $d = New-TestDir; try { $source = Join-Path $d 'source.bin'; [IO.File]::WriteAllText($source, 'good'); $hash = (Get-FileHash $source -Algorithm SHA256).Hash; $manifest = Join-Path $d 'manifest.json'; New-TestManifest $source $hash | Set-Content $manifest; $dest = Join-Path $d 'out'; & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest; Assert (Test-Path "$dest/.pinned-hashes.json") 'stamp missing'; Remove-Item $source -Force; & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest } finally { Remove-Item $d -Recurse -Force }
}
Test-Case 'bad download hash removes every usable output' {
    $d = New-TestDir; try { $source = Join-Path $d 'source.bin'; [IO.File]::WriteAllText($source, 'bad'); $manifest = Join-Path $d 'manifest.json'; New-TestManifest $source ('0' * 64) | Set-Content $manifest; $dest = Join-Path $d 'out'; New-Item -ItemType Directory $dest | Out-Null; [IO.File]::WriteAllText((Join-Path $dest 'mpv.lib'), 'derived'); Assert-Throws { & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest }; Assert (-not (Test-Path "$dest/sample.bin")) 'bad archive survived'; Assert (-not (Test-Path "$dest/mpv.lib")) 'derived output survived' } finally { Remove-Item $d -Recurse -Force }
}
Test-Case 'tampered cached file fails and cleans up' {
    $d = New-TestDir; try { $source = Join-Path $d 'source.bin'; [IO.File]::WriteAllText($source, 'good'); $hash = (Get-FileHash $source -Algorithm SHA256).Hash; $manifest = Join-Path $d 'manifest.json'; New-TestManifest $source $hash | Set-Content $manifest; $dest = Join-Path $d 'out'; & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest; [IO.File]::WriteAllText((Join-Path $dest 'sample.bin'), 'tampered'); Assert-Throws { & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest -VerifyOnly }; Assert (-not (Test-Path "$dest/sample.bin")) 'tampered cache survived' } finally { Remove-Item $d -Recurse -Force }
}
Test-Case 'changed pin replaces the cached artifact' {
    $d = New-TestDir; try { $old = Join-Path $d 'old.bin'; [IO.File]::WriteAllText($old, 'old'); $new = Join-Path $d 'new.bin'; [IO.File]::WriteAllText($new, 'new'); $manifest = Join-Path $d 'manifest.json'; $dest = Join-Path $d 'out'; New-TestManifest $old (Get-FileHash $old -Algorithm SHA256).Hash | Set-Content $manifest; & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest; [IO.File]::WriteAllText((Join-Path $dest 'mpv.lib'), 'derived'); New-TestManifest $new (Get-FileHash $new -Algorithm SHA256).Hash | Set-Content $manifest; & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest; Assert ([IO.File]::ReadAllText((Join-Path $dest 'sample.bin')) -eq 'new') 'old pin kept'; Assert (-not (Test-Path "$dest/mpv.lib")) 'stale derived output kept' } finally { Remove-Item $d -Recurse -Force }
}
Test-Case 'mpv export parsing keeps only exports once' {
    $exports = @(Get-MpvExports @('  1    0 00001000 mpv_create', '  2    1 00001020 mpv_create', 'noise mpv_get_time_us extra'))
    Assert (($exports -join ',') -eq 'mpv_create,mpv_get_time_us') 'exports were not parsed'
}
Test-Case 'the vulkan loader archive yields the x64 vulkan-1.dll' {
    $d = New-TestDir; try {
        $root = Join-Path $d 'zip/VulkanRT-X64-1-Components'
        foreach ($arch in 'x64', 'x86') { New-Item -ItemType Directory -Force "$root/$arch" | Out-Null; [IO.File]::WriteAllText("$root/$arch/vulkan-1.dll", $arch) }
        $zip = Join-Path $d 'source.zip'; Compress-Archive -Path $root -DestinationPath $zip
        $manifest = Join-Path $d 'manifest.json'
        @{ artifacts = @(@{ name = 'vulkan-loader'; version = '1'; url = ([uri]$zip).AbsoluteUri; sha256 = (Get-FileHash $zip -Algorithm SHA256).Hash; file = 'vulkan-runtime.zip' }) } | ConvertTo-Json -Depth 4 | Set-Content $manifest
        $dest = Join-Path $d 'out'; & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest
        Assert ([IO.File]::ReadAllText("$dest/vulkan-1.dll") -eq 'x64') 'x64 loader missing'
        Assert (-not (Test-Path "$dest/vulkan-unpack")) 'unpack folder left behind'
        [IO.File]::WriteAllText("$dest/vulkan-runtime.zip", 'tampered')
        Assert-Throws { & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest -VerifyOnly }
        Assert (-not (Test-Path "$dest/vulkan-1.dll")) 'derived loader survived'
    } finally { Remove-Item $d -Recurse -Force }
}
function New-YtDlpFixture([string]$Dir, [string]$Content, [switch]$NoInternal) {
    $tree = Join-Path $Dir "tree-$Content"; New-Item -ItemType Directory -Force $tree | Out-Null
    [IO.File]::WriteAllText("$tree/yt-dlp.exe", $Content)
    if (-not $NoInternal) { New-Item -ItemType Directory -Force "$tree/_internal/sub" | Out-Null; [IO.File]::WriteAllText("$tree/_internal/sub/lib.dll", $Content) }
    $zip = Join-Path $Dir "$Content.zip"; Compress-Archive -Path "$tree/*" -DestinationPath $zip
    $manifest = Join-Path $Dir 'manifest.json'
    @{ artifacts = @(@{ name = 'yt-dlp'; version = $Content; url = ([uri]$zip).AbsoluteUri; sha256 = (Get-FileHash $zip -Algorithm SHA256).Hash; file = 'yt-dlp_win.zip' }) } | ConvertTo-Json -Depth 4 | Set-Content $manifest
    $manifest
}
Test-Case 'the yt-dlp archive is unpacked into its own folder, subfolders kept' {
    $d = New-TestDir; try {
        $manifest = New-YtDlpFixture $d 'one'; $dest = Join-Path $d 'out'
        & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest
        Assert ([IO.File]::ReadAllText("$dest/yt-dlp/yt-dlp.exe") -eq 'one') 'yt-dlp.exe missing'
        Assert ([IO.File]::ReadAllText("$dest/yt-dlp/_internal/sub/lib.dll") -eq 'one') '_internal missing'
        Assert (-not (Test-Path "$dest/yt-dlp-unpack")) 'unpack folder left behind'
        [IO.File]::WriteAllText("$dest/yt-dlp_win.zip", 'tampered')
        Assert-Throws { & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest -VerifyOnly }
        Assert (-not (Test-Path "$dest/yt-dlp")) 'derived folder survived'
    } finally { Remove-Item $d -Recurse -Force }
}
Test-Case 'a new yt-dlp pin replaces the folder and drops the old onefile copy' {
    $d = New-TestDir; try {
        $dest = Join-Path $d 'out'
        & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath (New-YtDlpFixture $d 'one') -DestDir $dest
        [IO.File]::WriteAllText("$dest/yt-dlp/stale.txt", 'stale')
        [IO.File]::WriteAllText("$dest/yt-dlp-x86_64-pc-windows-msvc.exe", 'onefile')
        & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath (New-YtDlpFixture $d 'two') -DestDir $dest
        Assert ([IO.File]::ReadAllText("$dest/yt-dlp/yt-dlp.exe") -eq 'two') 'old pin kept'
        Assert (-not (Test-Path "$dest/yt-dlp/stale.txt")) 'stale file kept'
        Assert (-not (Test-Path "$dest/yt-dlp-x86_64-pc-windows-msvc.exe")) 'onefile copy kept'
    } finally { Remove-Item $d -Recurse -Force }
}
Test-Case 'a yt-dlp archive without _internal is refused' {
    $d = New-TestDir; try {
        $manifest = New-YtDlpFixture $d 'one' -NoInternal; $dest = Join-Path $d 'out'
        Assert-Throws { & $PSScriptRoot/fetch-pinned-binaries.ps1 -ManifestPath $manifest -DestDir $dest }
        Assert (-not (Test-Path "$dest/yt-dlp")) 'partial folder left'
        Assert (-not (Test-Path "$dest/yt-dlp-unpack")) 'unpack folder left behind'
    } finally { Remove-Item $d -Recurse -Force }
}
Write-Host "$script:passed passed, $script:failed failed"
if ($script:failed -gt 0) { exit 1 }
