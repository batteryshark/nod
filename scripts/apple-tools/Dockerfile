# The programs that build-apple-apps and send-apple-apps need, in one folder: /tools. Nothing of Apple's is in here.
# scripts/apple-tools/install makes the folder. Every version is fixed; to move one, change it here and run install again.

# The icon compiler. Its download needs a newer Linux, and it mixes the iPhone's icons into the Mac app without the patch.
FROM rust:1-slim-trixie@sha256:ad7ede69a91f2774ba938f9beeb7971568f056854f269b7be7b27cfb4d72062e AS icons
ADD https://github.com/MiloLug/dine-accord/archive/405ddf992c5837e55b51b41cb742f165e1bfe378.tar.gz /accord.tar.gz
COPY accord-mac-icons.patch /
RUN apt-get update && apt-get install -y --no-install-recommends patch \
 && echo "d22d3b64ee4b4c164c2c7ff72f9e293822fabb0b7aa64cf95d4d2c77fda149ba  /accord.tar.gz" | sha256sum -c \
 && mkdir /src && tar -xzf /accord.tar.gz -C /src --strip-components=1 && cd /src && patch -p1 < /accord-mac-icons.patch \
 && cargo build --release --locked && strip target/release/accord

# Disk images, the way Mozilla makes Firefox's.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS dmg
ADD https://github.com/mozilla/libdmg-hfsplus/archive/fa1f1561cad074f5bd75811d3914a4d6191679e1.tar.gz /dmg.tar.gz
RUN apt-get update && apt-get install -y --no-install-recommends cmake gcc g++ make libc6-dev zlib1g-dev libbz2-dev liblzma-dev libssl-dev \
 && echo "edfd8feffd2a4115405116ab1d96e3f25e00e7be7a334ac1851aff02077844e1  /dmg.tar.gz" | sha256sum -c \
 && mkdir /src && tar -xzf /dmg.tar.gz -C /src --strip-components=1 && cd /src && cmake -DCMAKE_BUILD_TYPE=Release . && make dmg-bin hfsplus

# Apple's open-source compiler, xtool (which reads the Xcode project and builds it), and rcodesign (which signs).
FROM swift:6.4.2-noble@sha256:97b9d09f1e922ee794067ea8eec4874083c97d2d5027a6a409e398d82ebca016 AS tools
ADD https://github.com/xtool-org/xtool/releases/download/2.0.0-beta.5/xtool-x86_64.AppImage /xtool.AppImage
ADD https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign%2F0.29.0/apple-codesign-0.29.0-x86_64-unknown-linux-musl.tar.gz /rcodesign.tar.gz
RUN apt-get update && apt-get install -y --no-install-recommends hfsprogs \
 && printf '%s  %s\n' 40f3e09574912254486c3f27456618409e7cb305b1997e59ddbe09b4f42f14b9 /xtool.AppImage \
      dbe85cedd8ee4217b64e9a0e4c2aef92ab8bcaaa41f20bde99781ff02e600002 /rcodesign.tar.gz | sha256sum -c \
 && mkdir -p /tools/bin /tools/swift/usr/bin /tools/swift/usr/lib/swift && cd /tools \
 && chmod +x /xtool.AppImage && /xtool.AppImage --appimage-extract > /dev/null && mv squashfs-root xtool && chmod -R a+rX xtool \
 && tar -xzf /rcodesign.tar.gz -C bin --strip-components=1 --wildcards '*/rcodesign' \
 && cd /usr/bin && cp -a clang clang-21 llvm-objcopy swift swiftc swift-autolink-extract swift-driver swift-frontend swift-plugin-server /tools/swift/usr/bin/ \
 && cd /usr/lib && cp -a clang /tools/swift/usr/lib/ \
 && cd swift && cp -a clang host linux pm shims /tools/swift/usr/lib/swift/ \
 && cd /lib/x86_64-linux-gnu && cp -L libncurses.so.6 /tools/swift/usr/lib/swift/linux/ && cp -L libgmp.so.10 libcom_err.so.2 /tools/xtool/usr/lib/ \
 && mkdir /tools/lib && cp -L libbsd.so.0 libmd.so.0 /tools/lib/ && cp /sbin/mkfs.hfsplus /tools/bin/
COPY --from=icons /src/target/release/accord /tools/bin/
COPY --from=dmg /src/dmg/dmg /src/hfs/hfsplus /tools/bin/
COPY icon-compiler copypng /tools/bin/

# What the factory has as well. Without a factory, build-apple-apps runs in this.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libbsd0 libcurl4t64 libedit2 libncursesw6 libsqlite3-0 libssl3t64 libstdc++6 libxml2 openssl python3 \
 && rm -rf /var/lib/apt/lists/*
COPY --from=tools /tools /tools
