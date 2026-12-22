FROM rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends mingw-w64 fonts-noto-color-emoji fonts-noto-cjk fonts-hosny-amiri && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-pc-windows-gnu
