# Builds a release of victory-scarlett-play: dist\victory-scarlett-play-<version>.zip and its .sha256 (the launcher's
# updater checks the zip against it). Optionally publishes it as a GitHub release (-Publish, needs `gh` logged in).
#
#   .\scripts\make-release.ps1                 build + pack
#   .\scripts\make-release.ps1 -Publish        ... and create the GitHub release v<version> with both files
#   -Relay https://...workers.dev              the report relay's address (default: this project's relay; '' = reports off)
#
# The version is apps\launcher\Cargo.toml's. The zip holds Launcher.exe, victory\victory.exe (Scarlett, diagnostics
# build, the one Scarlett's figures are measured with), victory-rt\victory.exe (NVIDIA-RT: Kemerd/VIctory-NVIDIA-RT,
# this repository's branch `engine-rt`, release build), vodka\ (Tequila: recompdev/tequila with our two changes,
# built from a tag, with its runtime downloader; the folder keeps its old name so installs update in place), LICENSE and README.txt. Never anything from the game, and
# nothing of NVIDIA's (the launcher fetches DLSS from NVIDIA on the player's PC).
#   -RtTree <folder>   a checkout of branch engine-rt (default: a worktree ..\vsp-engine-rt, made if missing)
#   -TequilaTree <folder> a clean checkout of our Tequila branch at a tag (default: ..\ext\tequila-110: Tequila plus the
#                       co-op host and the title DLL overlay TrueKeys loads through); its source goes on the release; GPL-3
#                       asks that the release name the exact source, so an untagged or changed checkout is refused
#   -WhiskeyTree <folder> nerofrizzy/Whiskey's whiskey-source.zip, extracted (only when given;
#                       off by default); built unmodified into vodka\whiskey.exe with its own whiskey-shader-replace
#   -VrTree <folder>   a clean checkout of the VR merge at a tag (default: ..\ext\vodka-vr-081)
#   -SixmDir <folder>  the SixM files to ship (default: the live copy's, dist\victory-scarlett-play\sixm)
#   -TruekeysDir <folder> the TrueKeys files to ship (default: the live copy's, dist\victory-scarlett-play\truekeys)
# Run from a git worktree, the live copy is the main checkout's and the zip lands in the worktree's own dist.
param([switch] $Publish, [string] $Relay = $(if ($env:VSP_RELAY) { $env:VSP_RELAY } else { 'https://victory-scarlett-relay.htspam1.workers.dev' }), [string] $Notes = '',
    [string] $RtTree = '', [string] $TequilaTree = '', [string] $WhiskeyTree = '',
    [string] $VrTree = '', [string] $OpenXrTree = '', [string] $SixmDir = '', [string] $TruekeysDir = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path apps\launcher\Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
if (-not $version) { throw 'no version in apps\launcher\Cargo.toml' }
Write-Host "victory-scarlett-play $version"

# Co-op (vodka-coop: VODKA + 4PlayersCoop, with its licences and SOURCE.txt), SixM (plugin, server, playitd) and
# TrueKeys, as assembled in the live copy or staged; checked before the long builds.
$live = Join-Path (Split-Path (git rev-parse --path-format=absolute --git-common-dir)) 'dist\victory-scarlett-play'
$extras = @{
    'vodka-coop' = Join-Path $live 'vodka-coop'
    'sixm'       = if ($SixmDir) { $SixmDir } else { Join-Path $live 'sixm' }
    'truekeys'   = if ($TruekeysDir) { $TruekeysDir } else { Join-Path $live 'truekeys' }
}
foreach ($e in @{ 'vodka-coop' = 'runtime'; 'sixm' = 'sixm.dll'; 'truekeys' = 'truekeys.dll' }.GetEnumerator()) {
    if (-not (Test-Path (Join-Path $extras[$e.Key] $e.Value))) { throw "no $($e.Value) in $($extras[$e.Key])" }
}

# Panic messages name source files by full path: without this, the Windows user name is in every program shipped.
$remap = "--remap-path-prefix=$env:USERPROFILE=home"
if ("$env:RUSTFLAGS" -notlike "*$remap*") { $env:RUSTFLAGS = "$env:RUSTFLAGS $remap".Trim() }
if ($Relay) { $env:VSP_RELAY = $Relay } else { Remove-Item Env:VSP_RELAY -ErrorAction SilentlyContinue }
cargo xtask policy
if ($LASTEXITCODE -ne 0) { throw 'asset policy failed' }
cargo build --profile diag -p victory --features diagnostics --locked
if ($LASTEXITCODE -ne 0) { throw 'victory build failed' }
cargo build --release -p launcher --locked
if ($LASTEXITCODE -ne 0) { throw 'launcher build failed' }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }

# NVIDIA-RT, from branch engine-rt, into a target folder of its own (its crates share names with Scarlett's).
if (-not $RtTree) {
    $RtTree = Join-Path (Split-Path $root) 'vsp-engine-rt'
    if (-not (Test-Path $RtTree)) { git worktree add $RtTree engine-rt; if ($LASTEXITCODE -ne 0) { throw 'no engine-rt worktree' } }
}
$rtTarget = "$target-rt"
$savedTarget = $env:CARGO_TARGET_DIR
Push-Location $RtTree
$env:CARGO_TARGET_DIR = $rtTarget
cargo xtask policy
$ok = $LASTEXITCODE -eq 0
if ($ok) { cargo build --release -p victory --locked; $ok = $LASTEXITCODE -eq 0 }
$env:CARGO_TARGET_DIR = $savedTarget
Pop-Location
if (-not $ok) { throw 'NVIDIA-RT build failed' }

# Tequila with our changes, from a tag, into a target folder of its own (classic engine, as `cargo build -p larp` makes it).
if (-not $TequilaTree) { $TequilaTree = Join-Path (Split-Path $root) 'ext\tequila-110' }
$vodkaTarget = "$target-tequila"
Push-Location $TequilaTree
# (cmd: Windows PowerShell 5.1 with Stop turns a native program's stderr into a terminating error.)
$vodkaTag = cmd /c "git describe --exact-match --tags HEAD 2>nul"
$vodkaCommit = git rev-parse HEAD
$dirty = git status --porcelain
if (-not $vodkaTag -or $dirty) { Pop-Location; throw "$TequilaTree must be a clean checkout of a Tequila tag" }
$saved = @{ CARGO_TARGET_DIR = $env:CARGO_TARGET_DIR; RUSTFLAGS = $env:RUSTFLAGS; DXC = $env:DXC }
$env:CARGO_TARGET_DIR = $vodkaTarget
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3 $remap"
if (-not $env:DXC -and (Test-Path 'C:\dev\dxc\bin\x64\dxc.exe')) { $env:DXC = 'C:\dev\dxc\bin\x64\dxc.exe' }
$env:TEQUILA_BUILD_ID = $vodkaTag.TrimStart('v')
cargo build --release --locked -p larp --bin tequila
$ok = $LASTEXITCODE -eq 0
Remove-Item Env:TEQUILA_BUILD_ID
foreach ($k in $saved.Keys) { Set-Item "Env:$k" $saved[$k] -ErrorAction SilentlyContinue; if (-not $saved[$k]) { Remove-Item "Env:$k" -ErrorAction SilentlyContinue } }
Pop-Location
if (-not $ok) { throw 'Tequila build failed' }

# VR (BVRMods/vodka-vr merged with our VODKA, GPL-3), a clean checkout of a tag, and Khronos' OpenXR loader built from
# source (Apache-2.0). Its shader-replace is ours plus a `vr` subfolder, so the one folder serves both programs.
if (-not $VrTree) { $VrTree = Join-Path (Split-Path $root) 'ext\vodka-vr-081' }
if (-not $OpenXrTree) { $OpenXrTree = Join-Path (Split-Path $root) 'ext\openxr-sdk' }
$vrTarget = "$target-vodka-vr"
$openXrLoader = Join-Path $OpenXrTree 'build\src\loader\Release\openxr_loader.dll'
if (-not (Test-Path $openXrLoader)) { throw "no OpenXR loader: $openXrLoader (cmake --build build --config Release --target openxr_loader)" }
Push-Location $VrTree
$vrTag = cmd /c "git describe --exact-match --tags HEAD 2>nul"
$vrCommit = git rev-parse HEAD
$dirty = git status --porcelain
if (-not $vrTag -or $dirty) { Pop-Location; throw "$VrTree must be a clean checkout of a tag" }
$saved = @{ CARGO_TARGET_DIR = $env:CARGO_TARGET_DIR; RUSTFLAGS = $env:RUSTFLAGS; DXC = $env:DXC }
$env:CARGO_TARGET_DIR = $vrTarget
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3 $remap"
if (-not $env:DXC -and (Test-Path 'C:\dev\dxc\bin\x64\dxc.exe')) { $env:DXC = 'C:\dev\dxc\bin\x64\dxc.exe' }
cargo build --release --locked -p larp --bin vodka
$ok = $LASTEXITCODE -eq 0
foreach ($k in $saved.Keys) { Set-Item "Env:$k" $saved[$k] -ErrorAction SilentlyContinue; if (-not $saved[$k]) { Remove-Item "Env:$k" -ErrorAction SilentlyContinue } }
Pop-Location
if (-not $ok) { throw 'VR build failed' }

# Whiskey (a VODKA fork, GPL-3; source only as a release zip, no git history), the same way, when its source is here.
$whiskeyTarget = "$target-whiskey"
$whiskey = $WhiskeyTree -and (Test-Path (Join-Path $WhiskeyTree 'apps\larp\Cargo.toml'))
if ($whiskey) {
    $whiskeyVersion = (Select-String -Path (Join-Path $WhiskeyTree 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
    Push-Location $WhiskeyTree
    $saved = @{ CARGO_TARGET_DIR = $env:CARGO_TARGET_DIR; RUSTFLAGS = $env:RUSTFLAGS; DXC = $env:DXC }
    $env:CARGO_TARGET_DIR = $whiskeyTarget
    $env:RUSTFLAGS = "-C target-cpu=x86-64-v3 $remap"
    if (-not $env:DXC -and (Test-Path 'C:\dev\dxc\bin\x64\dxc.exe')) { $env:DXC = 'C:\dev\dxc\bin\x64\dxc.exe' }
    cargo build --release --locked -p larp --bin whiskey
    $ok = $LASTEXITCODE -eq 0
    foreach ($k in $saved.Keys) { Set-Item "Env:$k" $saved[$k] -ErrorAction SilentlyContinue; if (-not $saved[$k]) { Remove-Item "Env:$k" -ErrorAction SilentlyContinue } }
    Pop-Location
    if (-not $ok) { throw 'Whiskey build failed' }
}
# Staged apart from dist\victory-scarlett-play (a copy someone may be running), and made from nothing every time:
# only the files below go into the zip.
$stageRoot = Join-Path $root 'dist\stage'
$stage = Join-Path $stageRoot 'victory-scarlett-play'
Remove-Item -Recurse -Force $stageRoot -ErrorAction SilentlyContinue
if (Test-Path $stageRoot) { throw "could not clear $stageRoot (a file in it is in use)" }
New-Item -ItemType Directory -Force (Join-Path $stage 'victory') | Out-Null
Copy-Item (Join-Path $target 'diag\victory.exe') (Join-Path $stage 'victory\victory.exe')
New-Item -ItemType Directory -Force (Join-Path $stage 'victory-rt') | Out-Null
Copy-Item (Join-Path $rtTarget 'release\victory.exe') (Join-Path $stage 'victory-rt\victory.exe')
$vodka = Join-Path $stage 'vodka'
New-Item -ItemType Directory -Force (Join-Path $vodka 'scripts') | Out-Null
Copy-Item (Join-Path $vodkaTarget 'release\tequila.exe') $vodka
# (Its build.rs stages them beside a target folder of our own, as VODKA's did; retired ones are skipped at run time.)
Copy-Item -Recurse (Join-Path $vodkaTarget 'release\shader-replace') $vodka
Copy-Item (Join-Path $TequilaTree 'scripts\get-runtimes.ps1') (Join-Path $vodka 'scripts')
# Our own VISE scripts (loaded from vodka\scripts once VISE is installed).
Copy-Item (Join-Path $root 'mods\*.luau') (Join-Path $vodka 'scripts')
# Other people's VISE scripts, with their licences: off until the player switches one on in the launcher.
Copy-Item -Recurse (Join-Path $root 'mods\optional') (Join-Path $vodka 'scripts\.disabled')
Copy-Item (Join-Path $TequilaTree 'LICENSE') (Join-Path $vodka 'LICENSE-Tequila.txt')
Copy-Item (Join-Path $TequilaTree 'ATTRIBUTION.md') (Join-Path $vodka 'ATTRIBUTION-Tequila.md')
"tequila.exe: Tequila (https://github.com/recompdev/tequila) with victory-scarlett-play's changes, tag $vodkaTag (commit $vodkaCommit): the co-op host ported from vyksav/4PlayersCoop and a title DLL overlay folder. GPL-3.0-or-later: the complete source is tequila-source.zip on this release's page." |
    Set-Content -Encoding utf8 (Join-Path $vodka 'SOURCE.txt')
Copy-Item (Join-Path $vrTarget 'release\vodka.exe') (Join-Path $vodka 'vodka-vr.exe')
Copy-Item -Recurse (Join-Path $vrTarget 'release\shader-replace\vr') (Join-Path $vodka 'shader-replace')
Copy-Item $openXrLoader $vodka
Copy-Item (Join-Path $OpenXrTree 'LICENSE') (Join-Path $vodka 'LICENSE-OpenXR.txt')
"vodka-vr.exe: BVRMods/vodka-vr (https://github.com/BVRMods/vodka-vr) merged with our VODKA 0.8.1, tag $vrTag (commit $vrCommit). GPL-3.0-or-later: the complete source is vodka-vr-source.zip on this release's page. openxr_loader.dll: Khronos' OpenXR loader (Apache-2.0), built from https://github.com/KhronosGroup/OpenXR-SDK at release-1.1.65." |
    Add-Content -Encoding utf8 (Join-Path $vodka 'SOURCE.txt')
if ($whiskey) {
    Copy-Item (Join-Path $whiskeyTarget 'release\whiskey.exe') $vodka
    Copy-Item -Recurse (Join-Path $whiskeyTarget 'release\shader-replace') (Join-Path $vodka 'whiskey-shader-replace')
    Copy-Item (Join-Path $WhiskeyTree 'LICENSE') (Join-Path $vodka 'LICENSE-Whiskey.txt')
    "Whiskey v$whiskeyVersion by nerofrizzy (whiskey.exe), built unmodified from whiskey-source.zip of https://github.com/nerofrizzy/Whiskey/releases/tag/v$whiskeyVersion. GPL-3.0: that zip is the complete source." |
        Add-Content -Encoding utf8 (Join-Path $vodka 'SOURCE.txt')
}
# The D3D12 runtime the launcher copies into vodka-coop on play is never shipped.
foreach ($extra in $extras.Keys) {
    Copy-Item -Recurse $extras[$extra] (Join-Path $stage $extra)
    Remove-Item -Recurse -Force (Join-Path $stage "$extra\D3D12") -ErrorAction SilentlyContinue
}
Copy-Item (Join-Path $target 'release\launcher.exe') (Join-Path $stage 'Launcher.exe')
Copy-Item LICENSE $stage
@"
victory-scarlett-play $version

1. Unzip this folder anywhere (not inside your game folder).
2. Run Launcher.exe and pick the folder of your own game dump (the one with game_scarlett_master.exe).
3. The game layer is Tequila (the fastest). Let it download Microsoft's Direct3D 12 runtime and NVIDIA's DLSS
   once (the button on the Play page). Its first start builds every shader behind the loading screens: about
   40 minutes, once; after that it starts in about a minute. In the game, F10 is its settings menu (picture,
   DLSS, frame generation, controls) and F9 its performance panel.
   Mods and the mod menu: Controls & mods > Install VISE, then F4 or Insert in the game.
   NVIDIA-RT and Scarlett are still there on the Play page; on an AMD card the launcher picks Scarlett.
4. Press Play, then A / Enter on the start screen.

No game files are included. Source code (GPL-3.0-or-later): https://github.com/Harryisadag/victory-scarlett-play
"@ | Set-Content -Encoding utf8 (Join-Path $stage 'README.txt')

# One Tequila build for solo and co-op (the co-op code runs only with VICTORY_SCRIPTHOOK=1); not the live copy's VODKA.
Remove-Item -Force (Join-Path $stage 'vodka-coop\vodka.exe') -ErrorAction SilentlyContinue
Copy-Item -Force (Join-Path $vodka 'tequila.exe') (Join-Path $stage 'vodka-coop\tequila.exe')
$coopSource = Join-Path $stage 'vodka-coop\SOURCE.txt'
$shvi = @(Get-Content -Encoding UTF8 $coopSource | Where-Object { $_ -like 'ScriptHook VI core*' })
if (-not $shvi) { throw 'vodka-coop\SOURCE.txt does not name the ScriptHook VI source' }
@("tequila.exe: the same file as vodka\tequila.exe, tag $vodkaTag (commit $vodkaCommit). GPL-3.0-or-later: the complete source is tequila-source.zip on this release's page.") + $shvi |
    Set-Content -Encoding utf8 $coopSource
# Nothing built here may carry the Windows user's folder (see $remap; prebuilt SixM, TrueKeys and co-op files too).
$latin1 = [Text.Encoding]::GetEncoding(28591)
$named = Get-ChildItem -Recurse -File $stage -Include *.exe, *.dll, *.asi | Where-Object { $latin1.GetString([IO.File]::ReadAllBytes($_.FullName)).IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0 }
if ($named) { throw "these hold the path of your user folder; rebuild them with $remap`: $($named.FullName -join ', ')" }
$vodkaSource = Join-Path $root 'dist\tequila-source.zip'
git -C $TequilaTree archive --format=zip --prefix="tequila-$vodkaTag/" -o $vodkaSource HEAD
if ($LASTEXITCODE -ne 0) { throw 'Tequila source archive failed' }
$vrSource = Join-Path $root 'dist\vodka-vr-source.zip'
git -C $VrTree archive --format=zip --prefix="vodka-vr-$vrTag/" -o $vrSource HEAD
if ($LASTEXITCODE -ne 0) { throw 'VR source archive failed' }
$zip = Join-Path $root "dist\victory-scarlett-play-$version.zip"
Remove-Item $zip -ErrorAction SilentlyContinue
# Windows' tar (bsdtar) writes a standard zip with '/' separators (PowerShell 5.1's Compress-Archive writes '\').
Push-Location $stageRoot
& "$env:SystemRoot\System32\tar.exe" -a -c -f $zip victory-scarlett-play
$ok = $LASTEXITCODE -eq 0
Pop-Location
if (-not $ok) { throw 'zip failed' }
$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
"$hash  victory-scarlett-play-$version.zip" | Set-Content -Encoding ascii "$zip.sha256"
Write-Host "$zip"
Write-Host "sha256 $hash"

if ($Publish) {
    if (-not $Notes) { $Notes = "victory-scarlett-play $version" }
    gh release create "v$version" $zip "$zip.sha256" $vodkaSource $vrSource --repo Harryisadag/victory-scarlett-play --title "v$version" --notes $Notes
    if ($LASTEXITCODE -ne 0) { throw 'gh release create failed' }
}
