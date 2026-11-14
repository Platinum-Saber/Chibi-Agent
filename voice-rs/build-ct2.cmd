@echo off
rem Builds raphael-voice.exe with the `ct2` feature: CTranslate2 (ct2rs) compiled with CUDA and cuDNN.
rem Needs Visual Studio Build Tools 18 with the MSVC v143 14.44 toolset (nvcc 12.8 accepts MSVC up to
rem 14.4x; its front end crashes on 14.5x / VS 2026 headers), VS's own CMake and Ninja, and a CUDA 12.8
rem tree with cuDNN 9 and cuRAND (NVIDIA's component zips merged into one folder; default below, or pass
rem it as the first argument).
setlocal
set "CUDA_PATH=%~1"
if "%CUDA_PATH%"=="" set "CUDA_PATH=D:\Projects\Chibi-Agent-Project\ChibiAgent\cuda-12.8"
rem CMake reads backslashes in CUDA_TOOLKIT_ROOT_DIR as escapes: forward slashes
set "CUDA_PATH=%CUDA_PATH:\=/%"
rem VsDevCmd finds the installation with vswhere, which lives in the installer's folder
set "PATH=C:\Program Files (x86)\Microsoft Visual Studio\Installer;%PATH%"
call "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\Common7\Tools\VsDevCmd.bat" -arch=x64 -host_arch=x64 -vcvars_ver=14.44 -no_logo
where cl >nul 2>nul || (echo cl.exe 14.44 not found: add "MSVC v143 - VS 2022 C++ x64/x86 build tools (v14.44)" & exit /b 1)
set "PATH=%VSINSTALLDIR%Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja;%VSINSTALLDIR%Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin;%CUDA_PATH%\bin;%PATH%"
set CMAKE_GENERATOR=Ninja
rem RTX 4060 (Ada, sm_89) only: a shorter build and a smaller binary
set CUDA_ARCH_LIST=8.9
set CMAKE_PARALLEL=8
cd /d "%~dp0"
rem set CT2_CLEAN=1 for a clean CMake configure (after a compiler change: a reset cache keeps the old
rem compiler, and sentencepiece-sys then loses cargo's install prefix and tries C:\Program Files)
if "%CT2_CLEAN%"=="1" if exist target\release\build (for /d %%d in (target\release\build\ct2rs-sys-* target\release\build\sentencepiece-sys-*) do rd /s /q "%%d")
cargo build --release --features ct2
