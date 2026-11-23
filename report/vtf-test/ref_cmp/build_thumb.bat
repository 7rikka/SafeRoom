@echo off
setlocal
rem 本机工具链路径，可被同名环境变量覆盖；VTF 指向 VTFLib 源码目录
if not defined VS set VS=D:\Software\Microsoft Visual Studio\18\Community
if not defined MSVC set MSVC=%VS%\VC\Tools\MSVC\14.51.36231
if not defined SDK set SDK=C:\Program Files (x86)\Windows Kits\10
if not defined SDKV set SDKV=10.0.26100.0
if not defined VTF set VTF=%TEMP%\vtflib-src
set INCLUDE=%MSVC%\include;%SDK%\Include\%SDKV%\ucrt;%SDK%\Include\%SDKV%\um;%SDK%\Include\%SDKV%\shared;%VTF%\VTFLib;%VTF%\thirdparty\include
set LIB=%MSVC%\lib\x64;%SDK%\Lib\%SDKV%\ucrt\x64;%SDK%\Lib\%SDKV%\um\x64
set CLPATH=%MSVC%\bin\Hostx64\x64\cl.exe

"%CLPATH%" /nologo /O2 /EHsc /MT /utf-8 /I "%VTF%\VTFLib" /I "%VTF%\thirdparty\include" /Fe:thumb_probe.exe thumb_probe.cpp vtflib_obj\*.obj "%VTF%\thirdparty\lib\Compressonator_MT.lib"
if errorlevel 1 exit /b 1
echo BUILT
