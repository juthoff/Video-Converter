# Third-party notices

## FFmpeg

Video Converter runs the `ffmpeg` and `ffprobe` programs from the [FFmpeg project](https://ffmpeg.org)
as separate processes. It does not link against FFmpeg's libraries.

Release builds of Video Converter contain these two programs, unchanged, as published by the
builders named below. They are **FFmpeg 9.1**, built with `--enable-gpl --enable-version3` and
therefore licensed under the **GNU General Public License, version 3 or later**. The license
text is in [`LICENSE`](LICENSE), which ships with the app. No build contains non-free components
(`--enable-nonfree` is not set).

A development build contains no FFmpeg. It uses the copy installed on your system, under that
copy's own license.

### What is bundled

| Platform | Build | Archive (SHA-256) |
|---|---|---|
| macOS, Apple Silicon | 9.1 by Martin Riedl, build `1795207104_9.1` | `ffmpeg.zip` `1f66e9a690a7f1c9e60b012379f8869c11818d1797f45b21dbb2f2564ba61ae1`, `ffprobe.zip` `6ef2df5f575042923a28537ab37adf936f28bf3e7b85de23a1447ed447ec1dbd` |
| macOS, Intel | 9.1 by Martin Riedl, build `1795212433_9.1` | `ffmpeg.zip` `35b3d82cccc2c1d644d49d15f5e57eb913a08ef68f798042c90eecec62c51f1e`, `ffprobe.zip` `41ca7b7cba7992e33f1da3f1bf54db8ec103a4d387b1bfac3162062e8b1074ad` |
| Windows, x64 | `n9.1-7-gb19b76de55` by BtbN, `autobuild-2026-11-30-12-45`, variant `win64-gpl-9.1` | `9eed0a1d7afe36f2ecb44c03104a545c62ef87cc017f7d862ea18bffe0204a14` |
| Linux, x64 | `n9.1-7-gb19b76de55` by BtbN, `autobuild-2026-11-30-12-45`, variant `linux64-gpl-9.1` | `1baa4ab43583a6c9882e7c7e61ed3bf16f8f09254c9a4265d616c30fe1fdf173` |

The download addresses are in
<https://github.com/juthoff/Video-Converter/blob/main/scripts/ffmpeg-builds.json>.

These builds link further libraries statically (x264, x265 and the others named in the build
configuration below), each under its own license. Their versions and sources are named by the
build scripts listed in the next section. A full list of their license notices will be added
before the first public release.

### Where the source is

- **FFmpeg itself:** <https://git.ffmpeg.org/ffmpeg.git>, also mirrored at
  <https://github.com/FFmpeg/FFmpeg>. The macOS builds are the release tag `n9.1`. The Windows
  and Linux builds are commit `b19b76de55`, seven commits after `n9.1` on the `release/9.1`
  branch.
- **Windows and Linux build scripts,** which also name and fetch the source of every library
  that is linked in: <https://github.com/BtbN/FFmpeg-Builds>, as of the tag
  `autobuild-2026-11-30-12-45`.
- **macOS build script,** likewise: <https://git.martin-riedl.de/ffmpeg/build-script>. The
  versions of the linked libraries are listed in `versions.txt` next to each download, for
  example
  <https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_9.1/versions.txt>.

If any of these has gone offline, open an issue at
<https://github.com/juthoff/Video-Converter/issues> and the source will be provided.

### Build configuration

As printed by `ffmpeg -version`. `ffprobe` is built with the same configuration.

macOS (Apple Silicon; the Intel build differs only in `--prefix=/Volumes/ffmpeg_amd64/out`):

```
--prefix=/Volumes/ffmpeg_arm64/out --pkg-config-flags=--static --extra-version='https://www.martin-riedl.de' --enable-gray --enable-libxml2 --enable-version3 --enable-gpl --enable-openssl --enable-libfreetype --enable-fontconfig --enable-libharfbuzz --enable-libbluray --enable-libsnappy --enable-libsrt --enable-libvmaf --enable-libass --enable-libklvanc --enable-libzimg --enable-libzvbi --enable-libaom --enable-libdav1d --enable-libopenh264 --enable-libopenjpeg --enable-librav1e --enable-libsvtav1 --enable-libvpx --enable-libvvenc --enable-libwebp --enable-libx264 --enable-libx265 --enable-libmp3lame --enable-libopus --enable-libvorbis --enable-libtheora
```

Linux:

```
--prefix=/ffbuild/prefix --pkg-config-flags=--static --pkg-config=pkg-config --cross-prefix=x86_64-ffbuild-linux-gnu- --arch=x86_64 --target-os=linux --enable-gpl --enable-version3 --disable-debug --enable-iconv --enable-zlib --enable-libxml2 --enable-libsoxr --enable-openssl --enable-libvmaf --enable-libxcb --enable-xlib --enable-fontconfig --enable-libharfbuzz --enable-libfreetype --enable-libfribidi --enable-lcms2 --enable-vulkan --enable-libdav1d --enable-libvorbis --enable-librav1e --enable-librsvg --enable-libpulse --enable-gmp --enable-lzma --enable-liblcevc-dec --enable-opencl --enable-amf --enable-libaom --enable-avisynth --enable-chromaprint --enable-libdavs2 --enable-libdvdread --enable-libdvdnav --disable-libfdk-aac --enable-ffnvcodec --enable-cuda-llvm --enable-frei0r --enable-libgme --enable-libkvazaar --enable-libaribb24 --enable-libaribcaption --enable-libass --enable-libbluray --enable-libcurl --enable-libjxl --enable-libmp3lame --enable-libopus --enable-libplacebo --enable-librist --enable-libssh --enable-libtheora --enable-libvpx --enable-libwebp --enable-libzmq --enable-lv2 --enable-libvpl --enable-openal --enable-liboapv --enable-libopencore-amrnb --enable-libopencore-amrwb --enable-libopenh264 --enable-libopenjpeg --enable-libopenmpt --enable-librubberband --disable-schannel --enable-sdl2 --enable-libsnappy --enable-libsrt --enable-libsvtav1 --enable-libtwolame --enable-libuavs3d --enable-libdrm --enable-vaapi --enable-vapoursynth --enable-libvidstab --enable-libvvenc --disable-whisper --enable-libx264 --enable-libx265 --enable-libxavs2 --enable-libxvid --enable-libzimg --disable-libzvbi --extra-cflags=-DLIBTWOLAME_STATIC --extra-cxxflags= --extra-libs='-lgomp -ldl' --extra-ldflags=-pthread --extra-ldexeflags= --cc=x86_64-ffbuild-linux-gnu-gcc --cxx=x86_64-ffbuild-linux-gnu-g++ --ar=x86_64-ffbuild-linux-gnu-gcc-ar --ranlib=x86_64-ffbuild-linux-gnu-gcc-ranlib --nm=x86_64-ffbuild-linux-gnu-gcc-nm --extra-version=20261130
```

Windows:

```
--prefix=/ffbuild/prefix --pkg-config-flags=--static --pkg-config=pkg-config --cross-prefix=x86_64-w64-mingw32- --arch=x86_64 --target-os=mingw32 --enable-gpl --enable-version3 --disable-debug --disable-w32threads --enable-pthreads --enable-iconv --enable-zlib --enable-libxml2 --enable-libvmaf --disable-libxcb --disable-xlib --enable-fontconfig --enable-libharfbuzz --enable-libfreetype --enable-libfribidi --enable-lcms2 --enable-vulkan --enable-libdav1d --enable-libvorbis --enable-librav1e --enable-librsvg --disable-libpulse --enable-gmp --enable-lzma --enable-liblcevc-dec --enable-opencl --enable-amf --enable-libaom --enable-avisynth --enable-chromaprint --enable-libdavs2 --enable-libdvdread --enable-libdvdnav --disable-libfdk-aac --enable-ffnvcodec --enable-cuda-llvm --enable-frei0r --enable-libgme --enable-libkvazaar --enable-libaribb24 --enable-libaribcaption --enable-libass --enable-libbluray --enable-libcurl --enable-libjxl --enable-libmp3lame --enable-libopus --enable-libplacebo --enable-librist --enable-libssh --enable-libtheora --enable-libvpx --enable-libwebp --enable-libzmq --enable-lv2 --enable-libvpl --enable-openal --enable-liboapv --enable-libopencore-amrnb --enable-libopencore-amrwb --enable-libopenh264 --enable-libopenjpeg --enable-libopenmpt --enable-librubberband --enable-schannel --enable-sdl2 --enable-libsnappy --enable-libsoxr --enable-libsrt --enable-libsvtav1 --enable-libtwolame --enable-libuavs3d --disable-libdrm --enable-vaapi --enable-vapoursynth --enable-libvidstab --enable-libvvenc --disable-whisper --enable-libx264 --enable-libx265 --enable-libxavs2 --enable-libxvid --enable-libzimg --disable-libzvbi --extra-cflags=-DLIBTWOLAME_STATIC --extra-cxxflags= --extra-libs=-lgomp --extra-ldflags=-pthread --extra-ldexeflags= --cc=x86_64-w64-mingw32-gcc --cxx=x86_64-w64-mingw32-g++ --ar=x86_64-w64-mingw32-gcc-ar --ranlib=x86_64-w64-mingw32-gcc-ranlib --nm=x86_64-w64-mingw32-gcc-nm --extra-version=20261130
```

## Rust crates and npm packages

The licenses of the Rust crates and npm packages the app is built from are listed in `Cargo.lock`
and `package-lock.json` through their package metadata. A generated license report will be added
with the release workflow (milestone M8).
