@echo off
setlocal
rem 直接调 cl.exe，绕开 vcvars（沙箱里跑不通）。路径可用同名环境变量覆盖。
if not defined VS set VS=D:\Software\Microsoft Visual Studio\18\Community
if not defined MSVC set MSVC=%VS%\VC\Tools\MSVC\14.51.36231
if not defined SDK set SDK=C:\Program Files (x86)\Windows Kits\10
if not defined SDKV set SDKV=10.0.26100.0
if not defined VTF set VTF=%TEMP%\vtflib-src
set TP=%VTF%\thirdparty
set CLPATH=%MSVC%\bin\Hostx64\x64\cl.exe
set INCLUDE=%MSVC%\include;%SDK%\Include\%SDKV%\ucrt;%SDK%\Include\%SDKV%\um;%SDK%\Include\%SDKV%\shared;%TP%\include
set LIB=%MSVC%\lib\x64;%SDK%\Lib\%SDKV%\ucrt\x64;%SDK%\Lib\%SDKV%\um\x64

"%CLPATH%" /nologo /O2 /EHsc /MT /utf-8 /I "%TP%\include" %* "%TP%\lib\Compressonator_MT.lib"
