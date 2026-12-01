@echo off
rem Builds VIREON with build.sh through Git Bash (https://git-scm.com). Options as build.sh: --test, --launcher, --diag.
rem Git Bash first: a bare "bash" may be WSL, which would build Linux programs.
set "GITBASH=%ProgramFiles%\Git\bin\bash.exe"
if not exist "%GITBASH%" set "GITBASH=bash"
"%GITBASH%" "%~dp0build.sh" %*
if errorlevel 1 pause
