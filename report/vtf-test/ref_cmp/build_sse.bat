@echo off
setlocal
rem 本机工具链路径，可被同名环境变量覆盖；CMP 指向 Compressonator 源码目录
if not defined VS set VS=D:\Software\Microsoft Visual Studio\18\Community
if not defined MSVC set MSVC=%VS%\VC\Tools\MSVC\14.51.36231
if not defined SDK set SDK=C:\Program Files (x86)\Windows Kits\10
if not defined SDKV set SDKV=10.0.26100.0
if not defined CMP set CMP=%TEMP%\cmp32\Compressonator
if not defined VTF set VTF=%TEMP%\vtflib-src
set LIBDIR=%CMP%\CMP_CompressonatorLib
set INCLUDE=%MSVC%\include;%SDK%\Include\%SDKV%\ucrt;%SDK%\Include\%SDKV%\um;%SDK%\Include\%SDKV%\shared;%LIBDIR%;%LIBDIR%\Common;%LIBDIR%\ATI;%LIBDIR%\DXTC;%LIBDIR%\Buffer;%LIBDIR%\Block;%CMP%\CMP_Framework\Common\half;%CMP%\CMP_Framework\Common;%VTF%\thirdparty\include
set LIB=%MSVC%\lib\x64;%SDK%\Lib\%SDKV%\ucrt\x64;%SDK%\Lib\%SDKV%\um\x64
set CLPATH=%MSVC%\bin\Hostx64\x64\cl.exe
set DEFS=/DBASISU_NO_ITERATOR_DEBUG_LEVEL /DWIN64 /DNDEBUG /D_LIB /DHALF_NO_STD /D_CRT_SECURE_NO_WARNINGS

if not exist obj_dbg mkdir obj_dbg

echo === SSE ===
"%CLPATH%" /nologo /O2 /EHsc /MT /utf-8 %DEFS% /DUSE_SSE /DUSE_SSE2 /c debug_codec.cpp /Fo:obj_dbg\codec_sse.obj
if errorlevel 1 exit /b 1
"%CLPATH%" /nologo /O2 /EHsc /MT /utf-8 %DEFS% /DUSE_SSE /DUSE_SSE2 /c debug_main.cpp /Fo:obj_dbg\main.obj
if errorlevel 1 exit /b 1
"%CLPATH%" /nologo /MT %DEFS% /Fe:dbg_sse.exe obj_dbg\codec_sse.obj obj_dbg\main.obj
if errorlevel 1 exit /b 1

echo === SCALAR ===
"%CLPATH%" /nologo /O2 /EHsc /MT /utf-8 %DEFS% /c debug_codec.cpp /Fo:obj_dbg\codec_sc.obj
if errorlevel 1 exit /b 1
"%CLPATH%" /nologo /MT %DEFS% /Fe:dbg_scalar.exe obj_dbg\codec_sc.obj obj_dbg\main.obj
if errorlevel 1 exit /b 1
echo BUILT
