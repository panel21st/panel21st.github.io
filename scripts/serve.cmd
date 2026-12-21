@echo off
rem Servidor de desarrollo (recompila solo al guardar). Toolchain en D:\rust.
set RUSTUP_HOME=D:\rust\rustup
set CARGO_HOME=D:\rust\cargo
set CARGO_TARGET_DIR=D:\rust\target
set PATH=D:\rust\cargo\bin;D:\rust\mingw64\bin;%PATH%
cd /d "%~dp0.."
trunk serve --port 8080
