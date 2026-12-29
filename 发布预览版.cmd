@echo off
setlocal
powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File "%~dp0scripts\release.ps1" -Channel Preview %*
set "result=%errorlevel%"
if "%~1"=="" pause
exit /b %result%
