@echo off

rem Get sunshine root directory
for %%I in ("%~dp0\..") do set "ROOT_DIR=%%~fI"

rem Pyrovision: our own rule name (a user's Apollo has a rule named Apollo), the stream ports only,
rem from the local subnet, on every profile
set RULE_NAME=PyrovisionEngine
set PROGRAM_BIN="%ROOT_DIR%\sunshine.exe"

rem Add the rule
netsh advfirewall firewall add rule name=%RULE_NAME% dir=in action=allow protocol=tcp localport=47984,47989,48010 remoteip=localsubnet program=%PROGRAM_BIN% profile=any enable=yes
netsh advfirewall firewall add rule name=%RULE_NAME% dir=in action=allow protocol=udp localport=47998-48000 remoteip=localsubnet program=%PROGRAM_BIN% profile=any enable=yes
