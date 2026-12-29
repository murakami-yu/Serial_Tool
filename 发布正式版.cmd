@echo off
setlocal
powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File "%~dp0scripts\release.ps1" -Channel Stable %*
set "result=%errorlevel%"
if "%~1"=="" pause
exit /b %result%
