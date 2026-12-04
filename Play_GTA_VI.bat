@echo off
setlocal EnableDelayedExpansion
title GTA VI - Versus Easy Launcher
cd /d "%~dp0"

REM ============================================================================
REM GTA VI - Versus 1-Click Easy Launcher (Zero-Config for Everyone)
REM ============================================================================

REM Locate victory.exe automatically (dist -> release -> current folder)
set "VICTORY_EXE="
if exist "%~dp0versus\target\dist\victory.exe" set "VICTORY_EXE=%~dp0versus\target\dist\victory.exe"
if not defined VICTORY_EXE if exist "%~dp0versus\target\release\victory.exe" set "VICTORY_EXE=%~dp0versus\target\release\victory.exe"
if not defined VICTORY_EXE if exist "%~dp0victory.exe" set "VICTORY_EXE=%~dp0victory.exe"

if not defined VICTORY_EXE (
    if exist "%~dp0versus\Cargo.toml" (
        echo [INFO] victory.exe not found yet — building automatically ^(one-time, ~3-5 min^)...
        where cargo >nul 2>&1
        if errorlevel 1 (
            echo [ERROR] Rust ^(cargo^) is not installed. Install it from https://rustup.rs and re-run this file.
            pause
            exit /b 1
        )
        pushd "%~dp0versus"
        set "RUSTFLAGS=-C target-cpu=native"
        cargo build --profile dist -p victory
        if errorlevel 1 (
            popd
            echo [ERROR] Build failed! Check the output above.
            pause
            exit /b 1
        )
        popd
        set "VICTORY_EXE=%~dp0versus\target\dist\victory.exe"
    ) else (
        echo [ERROR] Could not find victory.exe or the "versus" source folder!
        echo Make sure this .bat file is in your GTA VI folder next to "versus".
        pause
        exit /b 1
    )
)

set "GAME_EXE=%~dp0game_scarlett_master.exe"
if not exist "%GAME_EXE%" (
    echo [ERROR] Could not find game_scarlett_master.exe in:
    echo   %~dp0
    pause
    exit /b 1
)

echo.
echo ============================================================================
echo   GTA VI - Versus Easy Launcher (Foxhound v0.8.3.5 + 15 Perf PRs)
echo ============================================================================
echo.
echo   Choose your preset:
echo.
echo     [1] Recommended (8 GB GPU)   - Series S, DLSS Performance, Smooth (Default)
echo     [2] High Quality (12+ GB GPU)- Series X, DLSS Balanced
echo     [3] Frame Gen (RTX 40/50)    - Series S, DLSS Performance + Frame Gen (2x FPS)
echo     [4] Pure Native (No DLSS)    - Series S, No Upscaling, No Frame Gen
echo.
set "CHOICE=1"
set /p "CHOICE=Enter 1, 2, 3, or 4 (or press Enter for 1): "

REM Defaults
set "CONSOLE_PROFILE=series-s"
set "VICTORY_DLSS=1"
set "VICTORY_DLSS_MODE=performance"
set "VICTORY_FRAMEGEN=0"

if "%CHOICE%"=="2" (
    set "CONSOLE_PROFILE=series-x"
    set "VICTORY_DLSS=1"
    set "VICTORY_DLSS_MODE=balanced"
    set "VICTORY_FRAMEGEN=0"
)
if "%CHOICE%"=="3" (
    set "CONSOLE_PROFILE=series-s"
    set "VICTORY_DLSS=1"
    set "VICTORY_DLSS_MODE=performance"
    set "VICTORY_FRAMEGEN=1"
    set "VICTORY_VRAM_BUDGET_MB=6144"
)
if "%CHOICE%"=="4" (
    set "CONSOLE_PROFILE=series-s"
    set "VICTORY_DLSS=0"
    set "VICTORY_FRAMEGEN=0"
)

REM Auto-detect Streamline folder for DLSS / Frame Gen
if exist "%~dp0streamline\bin\x64\sl.interposer.dll" (
    set "VICTORY_STREAMLINE_DIR=%~dp0streamline\bin\x64"
) else (
    if "%VICTORY_DLSS%"=="1" (
        echo [WARN] Streamline DLLs not found at "%~dp0streamline\bin\x64" - disabling DLSS.
        set "VICTORY_DLSS=0"
        set "VICTORY_FRAMEGEN=0"
    )
)

REM Auto-detect title profile if present
if exist "%LOCALAPPDATA%\VIctory\profiles\versus-native-b99f876b\profile.toml" (
    set "VICTORY_TITLE_PROFILE_DIR=%LOCALAPPDATA%\VIctory\profiles\versus-native-b99f876b"
)

REM Display & lightweight FPS overlay
set "VICTORY_DISPLAY=fullscreen"
set "VICTORY_FPS_OVERLAY=1"
set "VICTORY_POOL_PACK=1"
set "VICTORY_RESIDENCY_PRIORITY=1"

REM Submission, relay, copy, and PR performance flags
set "VICTORY_ASYNC_SUBMIT=1"
set "VICTORY_THIN=1"
set "VICTORY_JOIN_PARTS=8"
set "VICTORY_RELAY=2"
set "VICTORY_RELAY_COPY=1"
set "VICTORY_WIDE_BACK=1"
set "VICTORY_CARD_REHASH_RUNS=1"
set "VICTORY_JOIN_COPIES=1"
set "VICTORY_CARD_STEPS=2"
set "VICTORY_CARD_STEPS_ASIDE=1"
set "VICTORY_SHAPE_CACHE=1"
set "VICTORY_MAP_ONCE=1"
set "VICTORY_SMALL_BUFFER_POOL=1"
set "VICTORY_COPY_SCOPED=1"
set "VICTORY_LAND_SAME=1"
set "VICTORY_REPACK=1"
set "VICTORY_REMAP_SPANS=1"
set "VICTORY_INDEX_HEAP_SPANS=1"
set "VICTORY_PLACED_SHARDS=1"
set "VICTORY_PAGE_ASK=1"
set "VICTORY_CARD_AWAKE=1"
set "VICTORY_CARD_BUFFERS_MIN_KB=64"
set "VICTORY_INDIRECT_WINDOW=1"
set "VICTORY_INDIRECT_BATCH=4"
set "VICTORY_UPLOAD_AHEAD=1"
set "VICTORY_SHOW_AFTER=1"
set "VICTORY_MAP_THREADS=1"

REM Memory & texture pool tuning (full texture quality, zero corruption)
set "VICTORY_WC_NO_BACK=1"
set "VICTORY_WC_NO_BACK_MIN_KB=1024"
set "VICTORY_SOFT_VIEWS=copies"
set "VICTORY_WINDOW_KB=1024"
set "VICTORY_WINDOW_TAILS=1"
set "VICTORY_STREAM_BOUND=1"
set "VICTORY_LOOSE_READ=1"
set "VICTORY_PRESSURE_RELATIVE=1"
set "VICTORY_SUBMIT_SPLIT=1"
set "VICTORY_ASK_FIRST=1"
set "VICTORY_OFF_LINE=1"
set "VICTORY_TEXTURE_POOL=1"
set "VICTORY_RIPE_BLOCKS=0"
set "VICTORY_TEXTURE_NO_WAIT=1"
set "VICTORY_TEXTURE_CATCHUP=0"
set "VICTORY_TEXTURE_STAGE_MS=24"
set "VICTORY_LEVELS_ON_DEMAND=0"
set "VICTORY_PRELUDE_UPLOADS=1"
set "VICTORY_SHOW_NEW_LATER=0"
set "VICTORY_POOL_SMALL=0"
set "VICTORY_TABLED_REREAD=1"
set "VICTORY_QUEUE_HOST_TEXTURES=0"
set "VICTORY_TEXSPK_PASS_MS=8"
set "VICTORY_PASSES_HOT=1"
set "VICTORY_KEEP_SHOWN=2"
set "VICTORY_QUEUE_SNAPSHOT=1"
set "VICTORY_TEXTURE_TURN_MAX=64"
set "VICTORY_ASK_PRIORITY=2"
set "VICTORY_AMBIENT_FILTER=2"

REM Fast faults, guards, descriptor heap sync
set "VICTORY_FAULT_UNLOCKED=1"
set "VICTORY_STORE_BESIDE=1"
set "VICTORY_GUARD_HOT=50"
set "VICTORY_HEAP_SYNC_FIRST=1"
set "VICTORY_SYNC_IN_PLACE=1"
set "VICTORY_SPANS_QUICK=1"
set "VICTORY_SYNC_FINE=1"
set "VICTORY_HEAP_SYNC_AT_SUBMIT=1"
set "VICTORY_HELPER_PRIORITY=1"
set "VICTORY_EARLY_DEPTH=1"
set "VICTORY_PIPELINE_BOOK=1"

REM Visuals: clean lighting & underwater visibility
set "VICTORY_LEAVE_OUT_NAMED=CS_MotionBlurDownSample"
set "VICTORY_WATER_LEAVE_OUT=0"
set "VICTORY_FSR_PATH=0"
set "VICTORY_FSR_UPSCALE=0"
set "VICTORY_FSR_FRAMEGEN=0"
set "VICTORY_AMBIENT=0.8"
set "VICTORY_AMBIENT_LEAST=0.16"
set "VICTORY_AMBIENT_ONCE=1"
set "VICTORY_AMBIENT_SPECULAR=0"
set "VICTORY_BVH_BUILDER=0"
set "RUST_LOG=warn"

echo.
echo Launching GTA VI (%CONSOLE_PROFILE%, DLSS=%VICTORY_DLSS%, FG=%VICTORY_FRAMEGEN%)...
echo.
"%VICTORY_EXE%" run "%GAME_EXE%" --console %CONSOLE_PROFILE% --execute
pause
