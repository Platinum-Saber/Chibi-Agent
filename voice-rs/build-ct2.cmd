@echo off
rem Builds raphael-voice.exe with the `ct2` feature: CTranslate2 (ct2rs) compiled with CUDA and cuDNN.
rem Needs Visual Studio Build Tools 18 (its CMake and Ninja are used) and a CUDA 12.8 tree with cuDNN 9
rem (NVIDIA's component zips merged into one folder; default below, or pass it as the first argument).
setlocal
set "CUDA_PATH=%~1"
if "%CUDA_PATH%"=="" set "CUDA_PATH=D:\Projects\Chibi-Agent-Project\ChibiAgent\cuda-12.8"
rem CMake reads backslashes in CUDA_TOOLKIT_ROOT_DIR as escapes: forward slashes
set "CUDA_PATH=%CUDA_PATH:\=/%"
rem vcvars64 finds the installation with vswhere, which lives in the installer's folder
set "PATH=C:\Program Files (x86)\Microsoft Visual Studio\Installer;%PATH%"
call "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
where cl >nul 2>nul || (echo cl.exe not found after vcvars64 & exit /b 1)
set "PATH=%VSINSTALLDIR%Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja;%VSINSTALLDIR%Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin;%CUDA_PATH%\bin;%PATH%"
set CMAKE_GENERATOR=Ninja
rem nvcc 12.8 predates MSVC 14.5x (VS 2026); it works with this override
set NVCC_APPEND_FLAGS=-allow-unsupported-compiler
set CUDAFLAGS=-allow-unsupported-compiler
rem RTX 4060 (Ada, sm_89) only: a shorter build and a smaller binary
set CUDA_ARCH_LIST=8.9
set CMAKE_PARALLEL=8
cd /d "%~dp0"
cargo build --release --features ct2
