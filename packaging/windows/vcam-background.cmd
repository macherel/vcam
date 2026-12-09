@echo off
rem Copyright (C) 2026 Bruno Macherel
rem SPDX-License-Identifier: GPL-3.0-or-later
rem
rem Runs vcam with no window (started at login and by the Start menu shortcut through
rem "conhost --headless"), its log appended to %LOCALAPPDATA%\vcam\vcam.log.
if not exist "%LOCALAPPDATA%\vcam" mkdir "%LOCALAPPDATA%\vcam"
"%~dp0vcam.exe" %* 2>> "%LOCALAPPDATA%\vcam\vcam.log"
