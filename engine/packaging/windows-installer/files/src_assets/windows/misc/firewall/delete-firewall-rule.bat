@echo off

rem Pyrovision: our own rule only, never a user's Apollo rule
set RULE_NAME=PyrovisionEngine

rem Delete the rule
netsh advfirewall firewall delete rule name=%RULE_NAME%
