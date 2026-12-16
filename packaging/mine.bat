@echo off
rem Starts the Nostra GPU miner. Your node must be running (nostra node).
rem Put your address after ADDRESS= below to skip the question, or leave it empty and paste it when asked.
set ADDRESS=
if "%ADDRESS%"=="" set /p ADDRESS=Your Nostra address (0x...):
"%~dp0nostra-gpu-miner.exe" %ADDRESS%
echo.
pause
