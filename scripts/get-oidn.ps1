# Downloads Intel's Open Image Denoise, about 55 MB, into the folder oidn of
# the project. With it, Slime can take the noise out of the pictures of the render
# mode. Its licence, Apache 2.0, is put there too. Run it from PowerShell:
#   powershell -ExecutionPolicy Bypass -File scripts\get-oidn.ps1
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$version = '2.5.1'
$fingerprint = 'F11F91BC072A5E3A564515724CB72AB8FCFBC445C84A84C197FF9B16CC01396F'
$name = "oidn-$version.x64.windows"
$folder = Join-Path (Split-Path $PSScriptRoot) 'oidn'
$work = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
New-Item -ItemType Directory $work | Out-Null
try {
    $zip = Join-Path $work 'oidn.zip'
    [Net.ServicePointManager]::SecurityProtocol = 'Tls12'
    Write-Output "Downloading Open Image Denoise $version"
    Invoke-WebRequest "https://github.com/RenderKit/oidn/releases/download/v$version/$name.zip" -OutFile $zip -UseBasicParsing
    if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $fingerprint) {
        throw 'The download is not the file that was expected, so nothing was installed.'
    }
    Expand-Archive $zip $work
    New-Item -ItemType Directory -Force $folder | Out-Null
    Copy-Item (Join-Path $work "$name\bin\*.dll") $folder
    Copy-Item (Join-Path $work "$name\doc\LICENSE.txt") $folder
    Copy-Item (Join-Path $work "$name\doc\third-party-programs*.txt") $folder
    Write-Output "It is in $folder"
} finally {
    Remove-Item -Recurse -Force $work
}
