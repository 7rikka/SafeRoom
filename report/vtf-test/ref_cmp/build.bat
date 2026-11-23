@echo off
call "D://Software//Microsoft Visual Studio//18//Community//VC//Auxiliary//Build//vcvars64.bat"
set INC=%LOCALAPPDATA%\Temp\vtflib-src\thirdparty\include
set LIB=%LOCALAPPDATA%\Temp\vtflib-src\thirdparty\lib
cl /O2 /EHsc /MT /utf-8 /I "%INC%" harness.cpp "%LIB%\Compressonator_MT.lib" /Fe:harness.exe
