$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$work = Join-Path $repo 'src-tauri/target'
$source = Join-Path $work 'cpython-prime'
$ffi = Join-Path $source 'externals/libffi-3.4.4'
if ((& git -C $source rev-parse HEAD) -ne '64e080d38154391ff2d2caa1161c298bb7cd8f30') { throw 'Unexpected CPython source' }
if ((& git -C $ffi rev-parse HEAD) -ne '94cb9a1c7feb608adf2b9f8fe2dbd6925ffbf90d') { throw 'Unexpected libffi build input' }
$patch = Join-Path $PSScriptRoot 'cpython-ctypes-headless.patch'
& git -C $source apply --reverse --check $patch 2>$null
if ($LASTEXITCODE -ne 0) {
    & git -C $source apply --check $patch
    if ($LASTEXITCODE -ne 0) { throw 'CPython ctypes source is neither pristine nor the recorded patch' }
    & git -C $source apply $patch
    if ($LASTEXITCODE -ne 0) { throw 'Could not apply recorded ctypes patch' }
}
$compiler = 'C:/Program Files/Microsoft Visual Studio/18/Community/VC/Tools/MSVC/14.51.36231/bin/Hostx64/x64'
$msbuild = 'C:/Program Files/Microsoft Visual Studio/18/Community/MSBuild/Current/Bin/amd64/MSBuild.exe'
$core = Join-Path $work 'prime-compatibility/runtime'
$output = Join-Path $work 'prime-python-delayed/amd64'
New-Item -ItemType Directory -Force $output | Out-Null
$exports = @(& (Join-Path $compiler 'dumpbin.exe') /nologo /exports (Join-Path $core 'python313.dll') | ForEach-Object {
    if ($_ -match '^\s+\d+\s+[0-9A-F]+\s+[0-9A-F]+\s+(\w+)') { $Matches[1] }
})
if ($exports.Count -lt 1000) { throw 'CPython exports could not be verified' }
[IO.File]::WriteAllLines((Join-Path $output 'python313.def'), @('LIBRARY python313.dll', 'EXPORTS') + $exports, [Text.Encoding]::ASCII)
& (Join-Path $compiler 'lib.exe') /nologo "/def:$output/python313.def" /machine:X64 "/out:$output/python313.lib"
if ($LASTEXITCODE -ne 0) { throw 'Could not generate official CPython import library' }
$properties = @('/nologo', '/m:2', '/v:minimal', '/p:Configuration=Release', '/p:Platform=x64', '/p:PlatformToolset=v143', '/p:BuildProjectReferences=false', '/p:KillPython=false', "/p:Py_OutDir=$work/prime-python-delayed", '/p:SupportSigning=false', '/p:EnableControlFlowGuard=Guard')
# Generate the upstream release header explicitly on a clean source checkout;
# building only _ctypes without project references must not depend on old output.
& $msbuild (Join-Path $source 'PCbuild/pythoncore.vcxproj') @properties /t:_UpdatePyconfig
if ($LASTEXITCODE -ne 0) { throw 'Could not generate upstream CPython release configuration' }
& $msbuild (Join-Path $source 'PCbuild/_ctypes.vcxproj') @properties
if ($LASTEXITCODE -ne 0) { throw 'CPython ctypes source build failed' }
Write-Output "Prepared source ctypes in $output"
