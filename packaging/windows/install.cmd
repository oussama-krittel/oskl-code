@echo off
rem Installs OSKL Code for you alone; "install.cmd -Remove" takes it away again.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" %*
if errorlevel 1 pause
