#!/usr/bin/env pwsh
# Unified RUIC launcher — drives the Rust agent, the Opus//DECK engine and the
# Electron Control Deck from one entry point.
[CmdletBinding()]
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$CommandArgs
)

$ErrorActionPreference = 'Stop'
# The verifier shells out to cargo/clippy on generated projects; make the
# toolchain visible to every child process, including those in the pipeline.
$env:PATH   = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$Root       = Split-Path -Parent $PSScriptRoot
$TargetDir  = Join-Path $env:LOCALAPPDATA 'Temp\opencode\ruic-target'
$Cargo      = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
$Exe        = Join-Path $TargetDir 'debug\ruic.exe'
$DeckExe    = Join-Path $TargetDir 'debug\ruic-deck.exe'
$EngineDir  = Join-Path $Root 'opus-deck-software'
$AppDir     = Join-Path $Root 'app'
$BridgeHost = if ($env:RUIC_BRIDGE_HOST) { $env:RUIC_BRIDGE_HOST } else { '127.0.0.1' }
$BridgePort = if ($env:RUIC_BRIDGE_PORT) { [int]$env:RUIC_BRIDGE_PORT } else { 11435 }

function Invoke-RustBuild {
    $srcDir = Join-Path $Root 'ruic\src'
    $needsBuild = (-not (Test-Path $Exe)) -or (-not (Test-Path $DeckExe))
    if (-not $needsBuild) {
        $exeTime = (Get-Item $Exe).LastWriteTimeUtc
        if ((Test-Path $DeckExe) -and (Get-Item $DeckExe).LastWriteTimeUtc -lt $exeTime) { $exeTime = (Get-Item $DeckExe).LastWriteTimeUtc }
        $needsBuild = @(Get-ChildItem -Recurse -File $srcDir |
            Where-Object { $_.LastWriteTimeUtc -gt $exeTime }).Count -gt 0
    }
    if ($needsBuild) {
        # On Windows the running bridge locks ruic.exe, so cargo cannot replace
        # it. Stop any running instance before rebuilding; the deck command
        # restarts it automatically afterwards.
        $running = @(Get-Process -Name ruic -ErrorAction SilentlyContinue)
        if ($running.Count -gt 0) {
            Write-Host 'Stopping running RUIC instance to rebuild...'
            $running | Stop-Process -Force
            Start-Sleep -Milliseconds 300
        }
        Write-Host 'Building RUIC Rust binary...'
        $env:CARGO_TARGET_DIR = $TargetDir
        & $Cargo build --manifest-path (Join-Path $Root 'ruic\Cargo.toml')
        if ($LASTEXITCODE -ne 0) { throw 'Rust build failed' }
    }
}

function Test-Bridge {
    try {
        $c = New-Object Net.Sockets.TcpClient
        $iar = $c.BeginConnect($BridgeHost, $BridgePort, $null, $null)
        $ok = $iar.AsyncWaitHandle.WaitOne(300, $false)
        $c.Close()
        return $ok
    } catch { return $false }
}

function Show-Help {
    @'
RUIC — merged system (Rust agent + Opus//DECK engine + Electron Control Deck)

Usage: ruic.ps1 <command> [options]

Rust agent (local-first, specification-driven):
  doctor [--json]                  Hardware, VRAM placement, context budgets
  init    --brief <text>           Structured interview -> SPECIFICATION.okf.md
  run     --brief <text> --yes     Full nine-phase pipeline
          [--profile backend|persistence-heavy|full-stack]
          [--output output/generated-service] [--resume]
  contracts --brief <text>         Deterministic OpenAPI/SQL/types/security
  scaffold  --brief <text>         Compiling scaffold before generation
  verify    --project <path>       Five verification tiers
  eval      [--tasks 40]           Phase 0 evaluation gate
  packs                            Validate bundled language packs
  models list|verify               Model roster / SHA-256 verification
  memory events|snapshot|replay|diff|verify-chain   Inspect the OKF memory
  messages                         Signed model-to-model crew conversation
  verify-chain                     Verify the hash-chained event journal
  serve     [--port 11435]         Loopback Ollama-compatible bridge
  status | report | config | crew  Introspection

Merged product:
  deck                             Launch the native Rust Control Deck (egui)
  engine [args]                    Frozen TypeScript orchestration engine CLI
  build                            Build Rust agent + native GUI (+ optional legacy app/engine)
  test                             Run Rust, engine and app test suites
'@
}

$cmd  = if ($CommandArgs.Count -gt 0) { $CommandArgs[0] } else { 'help' }
$rest = if ($CommandArgs.Count -gt 1) { $CommandArgs[1..($CommandArgs.Count-1)] } else { @() }

switch ($cmd) {
    'help' { Show-Help }
    'build' {
        Invoke-RustBuild
        Push-Location $EngineDir
        & npm.cmd run build
        if ($LASTEXITCODE -ne 0) { throw 'Engine build failed' }
        Pop-Location
        Push-Location $AppDir
        & npm.cmd run build
        if ($LASTEXITCODE -ne 0) { throw 'App build failed' }
        Pop-Location
        Write-Host 'All three components built.'
    }
    'test' {
        $env:CARGO_TARGET_DIR = $TargetDir
        $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
        & $Cargo test --manifest-path (Join-Path $Root 'ruic\Cargo.toml')
        if ($LASTEXITCODE -ne 0) { throw 'Rust tests failed' }
        Push-Location $EngineDir; & npm.cmd test; Pop-Location
        Push-Location $AppDir;    & npm.cmd test; Pop-Location
    }
    'deck' {
        Invoke-RustBuild
        # Native Rust frontend: no Electron, no Node, no bridge required.
        # The legacy Electron deck remains available in app/ but is unused.
        Write-Host 'Launching RUIC Control Deck (native Rust / egui)...'
        & $DeckExe
        exit $LASTEXITCODE
    }
    'engine' {
        $entry = Join-Path $EngineDir 'dist\cli\index.js'
        if (-not (Test-Path $entry)) { throw "Engine CLI not built. Run: ruic.ps1 build" }
        & node $entry @rest
        exit $LASTEXITCODE
    }
    default {
        Invoke-RustBuild
        & $Exe @CommandArgs
        exit $LASTEXITCODE
    }
}
