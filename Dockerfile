# syntax=docker/dockerfile:1.7
FROM --platform=$BUILDPLATFORM rust:1.83-bookworm AS builder
ARG TARGETPLATFORM
WORKDIR /build
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
RUN case "$TARGETPLATFORM" in \
      linux/amd64) target=x86_64-unknown-linux-gnu ;; \
      linux/arm64) target=aarch64-unknown-linux-gnu ;; \
      *) echo "unsupported TARGETPLATFORM=$TARGETPLATFORM" >&2; exit 1 ;; \
    esac \
 && rustup target add "$target" \
 && if [ "$target" = aarch64-unknown-linux-gnu ] && [ "$(uname -m)" != aarch64 ]; then \
      apt-get update && apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross && \
      export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc; \
    fi \
 && cargo build --locked --release --target "$target" \
 && cp "target/$target/release/dev-tiktokenizer" /build/dev-tiktokenizer

FROM debian:bookworm-slim
RUN useradd --system --uid 10001 --no-create-home tokenizer
COPY --from=builder /build/dev-tiktokenizer /app/dev-tiktokenizer
USER 10001:10001
ENV API_HOST=0.0.0.0 API_PORT=7105 DEFAULT_ENCODING=cl100k_base RUST_LOG=info
EXPOSE 7105
ENTRYPOINT ["/app/dev-tiktokenizer"]
