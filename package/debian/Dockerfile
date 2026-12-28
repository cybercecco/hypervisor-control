# Build environment of the Debian package: an old enough glibc (2.35) for the
# program to start on Ubuntu 22.04, Debian 12 and everything newer. The Rust
# toolchain is the one of the host, mounted by build-deb.sh.
FROM ubuntu:22.04
RUN apt-get update \
 && apt-get install -y --no-install-recommends gcc g++ make cmake perl pkg-config libssl-dev zlib1g-dev ca-certificates \
 && rm -rf /var/lib/apt/lists/*
