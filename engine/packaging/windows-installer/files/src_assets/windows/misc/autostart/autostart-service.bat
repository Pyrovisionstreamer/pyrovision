@echo off

rem Set the service to auto-start
rem Pyrovision: our service, never a user's ApolloService
sc config PyrovisionEngine start= auto
