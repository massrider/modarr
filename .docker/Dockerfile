# Pinned, so that a release is always built with a compiler that someone chose.
FROM rust:1.100.1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d
RUN apt-get update && apt-get install -y --no-install-recommends mingw-w64 fonts-noto-color-emoji fonts-noto-cjk fonts-hosny-amiri && rm -rf /var/lib/apt/lists/*
# Rust's own LLD. The Windows compiler looks for it under this name, and quietly uses GNU ld without it.
RUN ln -s "$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld/ld.lld" /usr/bin/x86_64-w64-mingw32-ld.lld && x86_64-w64-mingw32-ld.lld --version
RUN rustup target add x86_64-pc-windows-gnu
