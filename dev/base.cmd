@echo off
rem Arranca el PostgreSQL local (D:\pgsql, puerto 54329) y, si no existe, crea la base "panel"
rem con supabase/test/stubs.sql + supabase/schema.sql + dev/datos_demo.sql.  Uso: dev\base.cmd [reiniciar]
set PATH=D:\pgsql\bin;%PATH%
cd /d "%~dp0.."
if not exist D:\pgsql\data initdb -D D:\pgsql\data -U postgres --auth=trust -E UTF8 --locale=C
pg_ctl -D D:\pgsql\data status >nul 2>&1 || start "" /b pg_ctl -D D:\pgsql\data -o "-p 54329 -c listen_addresses=127.0.0.1" -l D:\pgsql\logs\pg.log start
timeout /t 3 >nul
set P=psql -h 127.0.0.1 -p 54329 -U postgres -v ON_ERROR_STOP=1 -q
if "%1"=="reiniciar" %P% -c "drop database if exists panel"
%P% -tAc "select 1 from pg_database where datname='panel'" | findstr 1 >nul && goto listo
%P% -c "create database panel"
%P% -d panel -f supabase\test\stubs.sql
%P% -d panel -f supabase\schema.sql
%P% -d panel -f dev\datos_demo.sql
%P% -d panel -f dev\solo_local.sql
:listo
echo Base local lista en 127.0.0.1:54329 (base "panel").
