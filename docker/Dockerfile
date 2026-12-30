# 多阶段构建：web/dist 已随仓库入库，无需 Node/npm 即可直接编译内嵌前端的单二进制
# 在仓库根目录构建：docker build -f docker/Dockerfile -t hummingbird:local .
FROM rust:1-alpine AS builder

RUN apk add --no-cache build-base

WORKDIR /src

# 先拷贝清单文件利用依赖层缓存（占位 main.rs / lib.rs 预编译第三方 crate）
COPY Cargo.toml Cargo.lock ./
COPY crates/server/Cargo.toml crates/server/Cargo.toml
RUN mkdir -p crates/server/src \
    && echo "fn main() {}" > crates/server/src/main.rs \
    && echo "" > crates/server/src/lib.rs \
    && cargo build --release --locked --bin hummingbird \
    && rm -rf crates/server/src target/release/hummingbird* target/release/deps/hummingbird* target/release/deps/libhummingbird*

# 拷贝真实源码与已构建的 web/dist 前端产物，编译最终二进制
COPY crates/server/src crates/server/src
COPY web/dist web/dist
RUN touch crates/server/src/main.rs crates/server/src/lib.rs \
    && cargo build --release --locked --bin hummingbird

# 运行阶段：极简 Alpine + 单文件二进制（总镜像 ~12 MB，运行态 RSS 与裸机相当）
FROM alpine:3.21

# ureq / lettre 已静态内嵌 webpki-roots，无需系统 ca-certificates；WORKDIR /data 会自动建目录
COPY --from=builder /src/target/release/hummingbird /usr/local/bin/hummingbird

WORKDIR /data

ENV HB_PORT=8080 \
    HB_DB_PATH=/data/hummingbird.db

EXPOSE 8080

VOLUME ["/data"]

HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD wget -qO- "http://127.0.0.1:${HB_PORT:-8080}/api/health" >/dev/null 2>&1 || exit 1

ENTRYPOINT ["/usr/local/bin/hummingbird"]
