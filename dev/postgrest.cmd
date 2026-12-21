@echo off
rem PostgREST local (usa libpq.dll de D:\pgsql\bin)
set PATH=D:\pgsql\bin;%PATH%
cd /d "%~dp0.."
D:\postgrest\postgrest.exe dev\postgrest.conf
