@echo off
rem Shaula plays training games against itself. Double-click to start, close the
rem window to stop. Starting it again continues where it left off. The games pause
rem by themselves while other programs, such as a video renderer, are busy.
rem The games are saved in the folder data next to this file. To use another one,
rem create a file local.cmd here with a line such as: set "GAMES=X:\folder"
rem Every new generation of the engine should get a folder of its own.
title Shaula training games
cd /d "%~dp0"
set "GAMES=%~dp0data"
if exist "%~dp0local.cmd" call "%~dp0local.cmd"
tasklist /fi "imagename eq training.exe" | find /i "training.exe" >nul
if not errorlevel 1 (
    echo The training games are already running in another window.
    echo Close that window first, then start this file again.
    echo.
    pause
    exit /b 1
)
if not exist "%GAMES%" mkdir "%GAMES%"
if not exist "%GAMES%" (
    echo Cannot create the folder "%GAMES%".
    echo.
    pause
    exit /b 1
)
if not exist target\release\training.exe cargo build --release
echo Saving to "%GAMES%"
start "" /b /wait /belownormal powershell -NoProfile -ExecutionPolicy Bypass -File run-when-idle.ps1 target\release\training.exe generate hours=10 millions=50 threads=6 "dir=%GAMES%" %*
echo.
pause
