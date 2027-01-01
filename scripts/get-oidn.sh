#!/bin/sh
# Downloads Intel's Open Image Denoise for Linux, about 64 MB, into the folder oidn of
# the project, or into the one that is given. It has to be beside the program, or up to
# two folders above. Only what the CPU and NVIDIA GPUs need is kept. Its licence,
# Apache 2.0, is put there too.
#   sh scripts/get-oidn.sh [folder]
set -eu
version=2.5.1
fingerprint=743c3e2aff8c220d5d70fe6cb970fb3d36f2702d2693c61d1d148e404cf37cd6
name=oidn-$version.x86_64.linux
folder=${1:-$(dirname "$0")/../oidn}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
echo "Downloading Open Image Denoise $version"
curl -fsSL -o "$work/oidn.tar.gz" "https://github.com/RenderKit/oidn/releases/download/v$version/$name.tar.gz"
if ! echo "$fingerprint  $work/oidn.tar.gz" | sha256sum -c - >/dev/null 2>&1; then
    echo "The download is not the file that was expected, so nothing was installed." >&2
    exit 1
fi
# Without its symbolic links, so that the folder can also be made on Windows.
tar xzf "$work/oidn.tar.gz" -C "$work" --wildcards "$name/lib/libOpenImageDenoise*.so.$version" \
    "$name/lib/libtbb.so.12.*" "$name/doc/LICENSE.txt" "$name/doc/third-party-programs*.txt"
# The libraries find each other only in a folder with the name lib.
mkdir -p "$folder/lib"
lib=$work/$name/lib
cp "$lib/libOpenImageDenoise.so.$version" "$folder/lib/libOpenImageDenoise.so"
cp "$lib/libOpenImageDenoise_core.so.$version" "$lib/libOpenImageDenoise_device_cpu.so.$version" \
    "$lib/libOpenImageDenoise_device_cuda.so.$version" "$folder/lib"
cp "$lib"/libtbb.so.12.* "$folder/lib/libtbb.so.12"
cp "$work/$name"/doc/*.txt "$folder"
echo "It is in $folder"
